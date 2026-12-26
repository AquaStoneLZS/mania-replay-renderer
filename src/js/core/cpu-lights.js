// Stable lighting and lazer gameplay share a pool of up to three workers.
// A worker loads only the kernel for the current render mode.
const LIMIT = 2 * 1024 * 1024;
const TIMEOUT_MS = 50;
const RETRY_MS = 5000;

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

// Size every packet before dispatch. A band query can grow WASM memory,
// so pixel views must wait until the last query has returned.
function planWorkerBands(session, rect, height, workers) {
  const jobs = [];
  for (let i = 0; i < workers; i++) {
    const top = rect.top + i * height;
    const job = planBand(session, { left: rect.left, top, width: rect.width, height });
    if (job.used > LIMIT) return null;
    if (job.lights.length) jobs.push(job);
  }
  return jobs;
}

function sendBand(job, slot, frame, stride) {
  const { tile, lights, textures, used } = job;
  const buffer = slot.buffer?.byteLength >= used ? slot.buffer : new ArrayBuffer(Math.ceil(used / 65536) * 65536);
  const bytes = new Uint8Array(buffer);
  copyBand(frame, bytes, stride, tile, false);
  for (const [source, { offset, first, end, row }] of textures) {
    bytes.set(new Uint8Array(frame.buffer, source + first * row, (end - first) * row), offset);
  }
  job.slot = slot;
  job.result = exchange(slot, { buffer, used, tile, lights });
}

function validBand(result, job) {
  return result instanceof ArrayBuffer && result.byteLength >= job.used;
}

function validTile(result, { tile }) {
  return result instanceof Uint8Array && result.byteOffset === 0 &&
    result.byteLength === tile.width * tile.height * 4 &&
    result.buffer instanceof ArrayBuffer && result.buffer.byteLength === LIMIT;
}

export class CpuLights {
  #retryAt = 0;
  slots = [];
  lastThreads = 1;
  ready = false;
  active = null;

  constructor(maxThreads = 4, minArea = 150000, fourArea = 260000) {
    const n = Math.min(maxThreads, globalThis.navigator?.hardwareConcurrency ?? 1);
    this.limit = typeof Worker === 'undefined' || n < 2 ? 1 : n >= 4 ? 4 : 2;
    this.maxThreads = this.limit;
    this.minArea = minArea;
    this.fourArea = fourArea;
  }

  #selectKernel(module) {
    if (this.module === module) return;
    this.dispose();
    this.module = module;
    this.limit = this.maxThreads;
    this.#retryAt = 0;
  }

  #coolingDown() {
    return this.#retryAt !== 0 && performance.now() < this.#retryAt;
  }

  async warmup(workers = this.maxThreads - 1, module) {
    this.#selectKernel(module);
    if (this.limit === 1 || this.#coolingDown()) return 1;
    if (this.starting) return this.starting;
    const slots = this.slots;
    const needed = Math.min(workers, this.limit - 1) - slots.length;
    if (needed <= 0) return slots.length + 1;
    this.ready = false;
    for (const slot of slots) clearTimeout(slot.idle);
    this.starting = Promise.all(Array.from({ length: needed }, async () => {
      const url = module ? './cpu-lazer-worker.js' : './cpu-light-worker.js';
      const worker = new Worker(new URL(url, import.meta.url), { type: 'module' });
      const slot = { worker };
      slots.push(slot);
      const ready = exchange(slot);
      if (module) worker.postMessage(module);
      return ready;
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
        slot.buffer = null;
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
      slot.buffer = null;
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
    this.#selectKernel();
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
    if (rect.area < this.minArea || rect.height < count) return session.blendCpuRows(0, rows);

    const height = Math.floor(rect.height / count);
    const jobs = planWorkerBands(session, rect, height, count - 1);
    if (!jobs?.length) return session.blendCpuRows(0, rows);
    if (!this.ready || this.slots.length < jobs.length) {
      if (!this.starting) void this.warmup(jobs.length);
      return session.blendCpuRows(0, rows);
    }
    this.releaseWhenIdle(jobs.length);
    const ptr = session.framePtr();
    const frame = new Uint8Array(memory.buffer, ptr, stride * rows * 4);
    try {
      for (let i = 0; i < jobs.length; i++) sendBand(jobs[i], this.slots[i], frame, stride);
    } catch {
      this.disable();
      return session.blendCpuRows(0, rows);
    }
    this.lastThreads = jobs.length + 1;
    const token = this.active = { cancelled: false, session, memory, ptr, stride, rows };
    // Empty worker bands do not move the start of the main thread's rows.
    session.blendCpuRows(rect.top + height * (count - 1), rect.top + rect.height);
    return Promise.all(jobs.map(j => j.result)).then(results => this.#finish(token, jobs, results));
  }

  prepareLazer(session, memory, ms, module) {
    this.#selectKernel(module);
    this.lastThreads = 1;
    if (!module || this.limit === 1 || this.active || this.#coolingDown()) {
      this.cancel();
      session.framePrepare(ms);
      return;
    }
    const rects = session.framePrepareLazer(ms, this.limit);
    if (!rects.length) return;
    const count = rects.length / 4;
    if (!this.ready || this.slots.length < count) {
      if (!this.starting) void this.warmup(count, module);
      for (let i = 0; i <= count; i++) session.drawLazerTile(i);
      session.finishLazerFrame();
      return;
    }

    const jobs = [], local = [];
    for (let i = 0; i < count; i++) {
      const pos = i * 4;
      const tile = { left: rects[pos], top: rects[pos + 1], width: rects[pos + 2], height: rects[pos + 3] };
      // Transfer one reusable allocation per slot, exposing only the
      // current packet's prefix to the worker's WASM instance.
      const slot = this.slots[jobs.length];
      let target, used;
      try {
        target = new Uint8Array(slot.buffer ??= new ArrayBuffer(LIMIT));
        used = session.lazerTile(i, target);
      } catch { /* Draw this tile locally. */ }
      if (!Number.isInteger(used) || used <= 0 || used < tile.width * tile.height * 4 || used > LIMIT) {
        local.push(i);
        continue;
      }
      const result = exchange(slot, target.subarray(0, used));
      slot.buffer = null;
      jobs.push({ index: i, tile, result, slot });
    }
    // Start every worker before drawing the main tile and any local fallbacks.
    session.drawLazerTile(count);
    for (const i of local) session.drawLazerTile(i);
    if (!jobs.length) {
      session.finishLazerFrame();
      return;
    }
    this.releaseWhenIdle(jobs.length);
    this.lastThreads = jobs.length + 1;
    const token = this.active = { cancelled: false };
    return Promise.all(jobs.map(j => j.result)).then(results => {
      if (!this.#accept(token, jobs, results, validTile)) return false;
      for (let i = 0; i < jobs.length; i++) {
        const job = jobs[i];
        if (!validTile(results[i], job)) {
          session.drawLazerTile(job.index);
          continue;
        }
        // A failed neighbour can grow the heap, invalidating prior views.
        const ptr = session.framePtr(), stride = session.frameWidth(), rows = session.frameHeight();
        const frame = new Uint8Array(memory.buffer, ptr, stride * rows * 4);
        copyBand(frame, results[i], stride, job.tile, true);
      }
      // Rust also drops the plan on scene or judgement resets.
      return session.finishLazerFrame();
    });
  }

  #accept(token, jobs, results, valid) {
    if (this.active !== token) return false;
    this.active = null;
    // Retire timed-out workers even on cancellation: late replies must
    // never satisfy a different frame's request.
    if (results.every((r, i) => valid(r, jobs[i]))) {
      this.#retryAt = 0;
      // A cancelled frame can still return its buffers for the next
      // request, without touching the old session or its pixels.
      if (this.module) {
        for (let i = 0; i < jobs.length; i++) jobs[i].slot.buffer = results[i].buffer;
      }
    } else if (this.module && !this.#retryAt) {
      // A busy or backgrounded WebView can miss one lazer deadline.
      // Keep the expired timestamp until a real worker frame succeeds.
      this.dispose();
      this.#retryAt = performance.now() + RETRY_MS;
    } else {
      this.disable();
    }
    return !token.cancelled;
  }

  #finish(token, jobs, results) {
    if (!this.#accept(token, jobs, results, validBand)) return false;
    const { session, memory, ptr, stride, rows } = token;
    for (let i = 0; i < jobs.length; i++) {
      const { slot, tile } = jobs[i];
      const result = results[i];
      if (!validBand(result, jobs[i])) {
        session.blendCpuRows(tile.top, tile.top + tile.height);
        continue;
      }
      // The wait or a fallback blend may have grown WASM memory.
      const dst = new Uint8Array(memory.buffer, ptr, stride * rows * 4);
      slot.buffer = result;
      copyBand(dst, new Uint8Array(result), stride, tile, true);
    }
    return true;
  }
}
