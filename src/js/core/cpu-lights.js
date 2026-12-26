// CPU lighting uses at most three background workers. Only row bands and
// the sampled rows of their textures cross the worker boundary.
const LIMIT = 2 * 1024 * 1024;
const TIMEOUT_MS = 50;

function exchange(slot, packet) {
  return new Promise(resolve => {
    const { worker } = slot;
    const finish = result => {
      clearTimeout(timer);
      slot.cancel = worker.onmessage = worker.onerror = worker.onmessageerror = null;
      resolve(result);
    };
    const timer = setTimeout(() => finish(null), packet ? TIMEOUT_MS : 3000);
    slot.cancel = worker.onerror = worker.onmessageerror = () => finish(null);
    worker.onmessage = e => finish(e.data);
    if (packet) {
      try {
        worker.postMessage(packet, [packet.buffer]);
      } catch {
        finish(null);
      }
    }
  });
}

// Input is already clipped for visibility by Rust. Keep f32 addition at
// the right/bottom edge, exactly like render/light.rs.
function bounds(lights, width, height) {
  let left = width, top = height, right = 0, bottom = 0, area = 0;
  for (let i = 0; i < lights.length; i += 8) {
    const x = lights[i + 3], y = lights[i + 4];
    const x0 = Math.max(0, Math.floor(x)), y0 = Math.max(0, Math.floor(y));
    const x1 = Math.min(width, Math.ceil(Math.fround(x + lights[i + 5])));
    const y1 = Math.min(height, Math.ceil(Math.fround(y + lights[i + 6])));
    left = Math.min(left, x0);
    right = Math.max(right, x1);
    top = Math.min(top, y0);
    bottom = Math.max(bottom, y1);
    area += (x1 - x0) * (y1 - y0);
  }
  return { left, top, width: right - left, height: bottom - top, area };
}

function copyBand(frame, band, stride, { left, top, width, height }, restore) {
  let pos = (top * stride + left) * 4;
  const row = width * 4;
  for (let i = 0; i < row * height; i += row, pos += stride * 4) {
    if (restore) frame.set(band.subarray(i, i + row), pos);
    else band.set(frame.subarray(pos, pos + row), i);
  }
}

// Preserve draw order while packing shared textures once per band. Rust
// includes both bilinear neighbours in the half-open source row ranges.
function planBand(session, tile) {
  const lights = session.cpuLightBand(tile.top, tile.top + tile.height);
  const textures = new Map();
  for (let i = 0; i < lights.length; i += 10) {
    const ptr = lights[i], first = lights[i + 8], end = lights[i + 9];
    const entry = textures.get(ptr);
    if (entry) {
      entry.first = Math.min(entry.first, first);
      entry.end = Math.max(entry.end, end);
    } else {
      textures.set(ptr, { first, end, row: lights[i + 1] * 4 });
    }
  }
  let used = tile.width * tile.height * 4;
  for (const entry of textures.values()) {
    entry.offset = used;
    used += (entry.end - entry.first) * entry.row;
  }
  for (let i = 0; i < lights.length; i += 10) {
    const { offset, first, end } = textures.get(lights[i]);
    lights[i] = offset;
    lights[i + 8] = first;
    lights[i + 9] = end;
  }
  return { tile, lights, textures, used };
}

export class CpuLights {
  slots = [];
  lastThreads = 1;
  ready = false;
  active = null;

  constructor(maxThreads = 4, minArea = 150000, fourArea = 260000) {
    const n = Math.min(maxThreads, globalThis.navigator?.hardwareConcurrency ?? 1);
    this.limit = typeof Worker === 'undefined' || n < 2 ? 1 : n >= 4 ? 4 : 2;
    this.minArea = minArea;
    this.fourArea = fourArea;
  }

  async warmup(workers = this.limit - 1) {
    if (this.limit === 1) return 1;
    if (this.starting) return this.starting;
    const slots = this.slots;
    const needed = Math.min(workers, this.limit - 1) - slots.length;
    if (needed <= 0) return slots.length + 1;
    this.ready = false;
    for (const slot of slots) clearTimeout(slot.idle);
    this.starting = Promise.all(Array.from({ length: needed }, async () => {
      const worker = new Worker(new URL('./cpu-light-worker.js', import.meta.url), { type: 'module' });
      const slot = { worker };
      slots.push(slot);
      return exchange(slot);
    })).then(results => results.every(r => r === 'ready'), () => false).then(ok => {
      if (this.slots !== slots) return 1;
      this.starting = null;
      if (!ok) this.disable();
      else {
        this.ready = true;
        this.releaseWhenIdle();
      }
      return this.slots.length + 1;
    });
    return this.starting;
  }

  cancel() {
    if (this.active) this.active.cancelled = true;
  }

  releaseWhenIdle(count = this.slots.length) {
    // A long stretch of two-lane frames should retain only one worker.
    for (let i = 0; i < count; i++) {
      const slot = this.slots[i];
      clearTimeout(slot.idle);
      slot.idle = setTimeout(() => {
        slot.worker.terminate();
        this.slots.splice(this.slots.indexOf(slot), 1);
        this.ready = this.slots.length > 0;
      }, 5000);
    }
  }

  dispose() {
    this.cancel();
    this.active = null;
    for (const slot of this.slots) {
      clearTimeout(slot.idle);
      slot.cancel?.();
      slot.worker.terminate();
    }
    this.slots = [];
    this.ready = false;
    this.starting = null;
  }

  disable() {
    this.limit = 1;
    this.dispose();
  }

  // Synchronous frames are ready on return. Asynchronous frames resolve to
  // false if their destination was invalidated by a seek or session change.
  prepare(session, memory, ms) {
    this.lastThreads = 1;
    if (this.limit === 1 || this.active) {
      this.cancel();
      session.framePrepare(ms);
      return;
    }
    const lights = session.framePrepareSplit(ms);
    if (!lights.length) return;
    const stride = session.frameWidth(), rows = session.frameHeight();
    const rect = bounds(lights, stride, rows);
    const count = this.limit >= 4 && rect.area >= this.fourArea ? 4 : 2;
    const single = () => session.blendCpuRows(0, rows);
    if (rect.area < this.minArea || rect.height < count) return single();

    // Check all packet sizes before sending any work. Each band query may
    // grow WASM memory, so only take pixel views after the final query.
    const height = Math.floor(rect.height / count);
    const jobs = [];
    for (let i = 0; i < count - 1; i++) {
      const job = planBand(session, { left: rect.left, top: rect.top + i * height, width: rect.width, height });
      if (job.used > LIMIT) return single();
      if (job.lights.length) jobs.push(job);
    }
    if (!jobs.length) return single();
    if (!this.ready || this.slots.length < jobs.length) {
      if (!this.starting) void this.warmup(jobs.length);
      return single();
    }
    this.releaseWhenIdle(jobs.length);
    const ptr = session.framePtr();
    const frame = new Uint8Array(memory.buffer, ptr, stride * rows * 4);
    try {
      for (let i = 0; i < jobs.length; i++) {
        const { tile, lights, textures, used } = jobs[i];
        const slot = jobs[i].slot = this.slots[i];
        const buffer = slot.buffer?.byteLength >= used ? slot.buffer : new ArrayBuffer(Math.ceil(used / 65536) * 65536);
        const bytes = new Uint8Array(buffer);
        copyBand(frame, bytes, stride, tile, false);
        for (const [source, { offset, first, end, row }] of textures) {
          bytes.set(new Uint8Array(memory.buffer, source + first * row, (end - first) * row), offset);
        }
        jobs[i].result = exchange(slot, { buffer, used, tile, lights });
      }
    } catch {
      this.disable();
      return single();
    }
    this.lastThreads = jobs.length + 1;
    const token = this.active = { cancelled: false };
    session.blendCpuRows(rect.top + height * (count - 1), rect.top + rect.height);
    return Promise.all(jobs.map(j => j.result)).then(results => {
      // A timeout retires its worker even when the frame was cancelled:
      // its late reply must not satisfy another frame's request.
      if (this.active !== token) return false;
      this.active = null;
      const failed = results.some((r, i) => !(r instanceof ArrayBuffer) || r.byteLength < jobs[i].used);
      if (failed) this.disable();
      if (token.cancelled) return false;
      // Other WASM calls may have grown linear memory during the wait.
      jobs.forEach(({ slot, tile, used }, i) => {
        const result = results[i];
        if (result instanceof ArrayBuffer && result.byteLength >= used) {
          const dst = new Uint8Array(memory.buffer, ptr, stride * rows * 4);
          slot.buffer = result;
          copyBand(dst, new Uint8Array(result), stride, tile, true);
        } else {
          session.blendCpuRows(tile.top, tile.top + height);
        }
      });
      return true;
    });
  }
}
