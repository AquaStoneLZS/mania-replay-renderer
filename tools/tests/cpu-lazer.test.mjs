import test from 'node:test';
import assert from 'node:assert/strict';
import { CpuLights } from '../../src/js/core/cpu-lights.js';

// Non-contiguous worker rectangles exercise both row stride and tile index.
const tiles = [[1, 1, 2, 2], [4, 1, 3, 1], [1, 4, 6, 2], [4, 2, 1, 2]];
const module = new WebAssembly.Module(Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0));
const limit = 2 * 1024 * 1024;
const pixelBytes = i => tiles[i][2] * tiles[i][3] * 4;

function pack(i, target) {
  target[0] = i;
  return pixelBytes(i) + 16;
}

function fixture(t, threads = 4) {
  const workers = [], calls = [];
  const memory = new WebAssembly.Memory({ initial: 1 });
  const pixels = () => new Uint8Array(memory.buffer, 64, 8 * 6 * 4);
  t.mock.getter(globalThis, 'navigator', () => ({ hardwareConcurrency: threads }));
  globalThis.Worker = class {
    constructor(url) {
      this.lazer = url.pathname.endsWith('/cpu-lazer-worker.js');
      workers.push(this);
      if (!this.lazer) queueMicrotask(() => this.onmessage?.({ data: 'ready' }));
    }
    postMessage(packet, transfer) {
      if (packet === module) {
        this.initialized = true;
        queueMicrotask(() => this.onmessage?.({ data: 'ready' }));
        return;
      }
      this.packet = structuredClone(packet, { transfer });
      this.index = this.packet[0];
      calls.push('send' + this.index);
    }
    reply() {
      const bytes = this.packet.subarray(0, pixelBytes(this.index)).fill(this.index + 1);
      this.returned = structuredClone(bytes, { transfer: [bytes.buffer] });
      this.onmessage?.({ data: this.returned });
    }
    terminate() { this.terminated = true; }
  };
  const pool = new CpuLights();
  t.after(() => { pool.dispose(); delete globalThis.Worker; });
  const session = {
    framePtr: () => 64, frameWidth: () => 8, frameHeight: () => 6,
    framePrepare() { calls.push('sync'); },
    framePrepareLazer(ms, limit) {
      calls.push('prepare' + limit);
      return new Uint32Array(tiles.slice(0, limit - 1).flat());
    },
    lazerTile: pack,
    drawLazerTile(i) {
      calls.push('draw' + i);
      const [x, y, w, h] = tiles[i];
      for (let row = y; row < y + h; row++) {
        const first = (row * 8 + x) * 4;
        pixels().fill(i + 1, first, first + w * 4);
      }
    },
    finishLazerFrame() { calls.push('hud'); pixels()[0]++; return true; },
  };
  const prepare = () => pool.prepareLazer(session, memory, 25, module);
  return { workers, calls, memory, pixels, pool, session, prepare };
}

function checkFrame(pixels) {
  const expected = new Uint8Array(8 * 6 * 4);
  expected[0] = 1;
  tiles.forEach(([x, y, w, h], i) => {
    for (let row = y; row < y + h; row++) {
      for (let col = x; col < x + w; col++) {
        const pos = (row * 8 + col) * 4;
        expected.fill(i + 1, pos, pos + 4);
      }
    }
  });
  assert.deepEqual(pixels(), expected);
}

test('lazer skips workers without a compiled module or for a completed frame', t => {
  const { pool, session, memory, prepare, calls, workers } = fixture(t);
  pool.prepareLazer(session, memory, 25, null);
  session.framePrepareLazer = () => new Uint32Array();
  prepare();
  assert.deepEqual(calls, ['sync']);
  assert.equal(workers.length, 0);
});

test('lazer respects single-core devices even when the preview module is available', t => {
  const { prepare, calls, workers } = fixture(t, 1);
  assert.equal(prepare(), undefined);
  assert.deepEqual(calls, ['sync']);
  assert.equal(workers.length, 0);
});

test('blocked module transfer disables lazer workers without disabling stable lights', async t => {
  const { prepare, pool, workers, calls } = fixture(t, 12);
  t.mock.method(Worker.prototype, 'postMessage', () => { throw new Error('blocked'); });
  prepare();
  assert.equal(await pool.starting, 1);
  assert.equal(workers.length, 3);
  assert.ok(workers.every(w => w.terminated));
  prepare();
  assert.deepEqual(calls, ['prepare4', 'draw0', 'draw1', 'draw2', 'draw3', 'hud', 'sync']);
  assert.equal(await pool.warmup(), 4);
  assert.ok(pool.slots.every(s => !s.worker.lazer));
});

test('cold lazer workers warm once while the prepared tiles finish locally, then expire', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { pool, workers, prepare, calls, pixels } = fixture(t);
  assert.equal(prepare(), undefined);
  assert.deepEqual(calls, ['prepare4', 'draw0', 'draw1', 'draw2', 'draw3', 'hud']);
  checkFrame(pixels);
  assert.equal(await pool.starting, 4);
  assert.equal(workers.length, 3);
  assert.ok(workers.every(w => w.initialized && w.lazer));
  t.mock.timers.tick(5000);
  assert.ok(workers.every(w => w.terminated));
});

test('lazer dispatches all packets before local work and merges compact rows before HUD', async t => {
  const { pool, workers, prepare, session, memory, calls, pixels } = fixture(t);
  await pool.warmup(3, module);
  const packets = [];
  session.lazerTile = (i, target) => {
    packets.push(target);
    return pack(i, target);
  };
  const pending = prepare();
  assert.equal(pool.lastThreads, 4);
  assert.deepEqual(calls, ['prepare4', 'send0', 'send1', 'send2', 'draw3']);
  assert.ok(packets.every(p => p.byteLength === 0));
  assert.ok(workers.every((w, i) => w.packet.byteLength === pixelBytes(i) + 16 && w.packet.buffer.byteLength === limit));
  memory.grow(1);
  for (const i of [2, 0, 1]) workers[i].reply();
  assert.equal(await pending, true);
  assert.equal(calls.at(-1), 'hud');
  checkFrame(pixels);
});

test('each lazer lane reuses the entire returned allocation, even after a cancelled frame', async t => {
  const { pool, workers, prepare, session } = fixture(t);
  await pool.warmup(3, module);
  const targets = [];
  session.lazerTile = (i, target) => {
    targets.push(target.buffer);
    return pack(i, target);
  };
  let prior;
  for (const cancel of [false, true, false]) {
    targets.length = 0;
    const pending = prepare();
    if (prior) targets.forEach((buffer, i) => assert.equal(buffer, prior[i]));
    assert.equal(new Set(targets).size, 3);
    assert.ok(pool.slots.every(s => !s.buffer));
    if (cancel) pool.cancel();
    for (const w of workers) w.reply();
    assert.equal(await pending, !cancel);
    prior = workers.map(w => w.returned.buffer);
    pool.slots.forEach((slot, i) => {
      assert.equal(slot.buffer, prior[i]);
      assert.equal(slot.buffer.byteLength, limit);
    });
  }
  const slots = pool.slots;
  pool.dispose();
  assert.ok(slots.every(s => !s.buffer));
});

test('invalid offset, backing capacity or RGBA length never reach the pixels or the pool', async t => {
  const { pool, workers, prepare, calls, pixels } = fixture(t);
  await pool.warmup(3, module);
  const slots = pool.slots;
  const pending = prepare();
  workers[0].onmessage({ data: new Uint8Array(new ArrayBuffer(limit), 1, pixelBytes(0)) });
  workers[1].onmessage({ data: new Uint8Array(pixelBytes(1)) });
  workers[2].onmessage({ data: new Uint8Array(new ArrayBuffer(limit), 0, pixelBytes(2) + 4) });
  assert.equal(await pending, true);
  assert.deepEqual(calls.slice(4), ['draw3', 'draw0', 'draw1', 'draw2', 'hud']);
  assert.ok(slots.every(s => !s.buffer && s.worker.terminated));
  checkFrame(pixels);
});

test('unpackable lazer tiles retain their original indices without repeating judgement', async t => {
  const { pool, session, workers, prepare, calls, pixels } = fixture(t);
  await pool.warmup(3, module);
  session.lazerTile = (i, target) => {
    if (i === 0) return limit + 1;
    if (i === 2) throw new Error('packet unavailable');
    return pack(i, target);
  };
  const pending = prepare();
  assert.equal(pool.lastThreads, 2);
  workers[0].reply();
  assert.equal(await pending, true);
  assert.deepEqual(calls, ['prepare4', 'send1', 'draw3', 'draw0', 'draw2', 'hud']);
  checkFrame(pixels);
  calls.length = 0;
  session.lazerTile = i => [0, NaN, pixelBytes(i) - 1][i];
  assert.equal(prepare(), undefined);
  assert.deepEqual(calls, ['prepare4', 'draw3', 'draw0', 'draw1', 'draw2', 'hud']);
});

test('failed and malformed replies redraw only their tiles, even if a fallback grows memory', async t => {
  const { pool, session, workers, prepare, memory, calls, pixels } = fixture(t);
  await pool.warmup(3, module);
  const draw = session.drawLazerTile;
  session.drawLazerTile = i => { memory.grow(1); draw(i); };
  const pending = prepare();
  workers[0].onerror();
  workers[1].reply();
  workers[2].onmessage({ data: new Uint8Array(1) });
  assert.equal(await pending, true);
  checkFrame(pixels);
  assert.deepEqual(calls.slice(4), ['draw3', 'draw0', 'draw2', 'hud']);
  assert.ok(workers.every(w => w.terminated));
  prepare();
  assert.equal(calls.at(-1), 'sync');
});

test('a cancelled lazer seek cannot merge, finish HUD or touch the old session', async t => {
  const { pool, session, workers, prepare, calls, pixels } = fixture(t, 2);
  await pool.warmup(1, module);
  const pending = prepare();
  pool.cancel();
  session.framePtr = session.drawLazerTile = session.finishLazerFrame = () => assert.fail('freed');
  pixels().fill(87);
  workers[0].reply();
  assert.equal(await pending, false);
  assert.deepEqual(calls, ['prepare2', 'send0', 'draw1']);
  assert.ok(pixels().every(v => v === 87));
});

test('a plan invalidated inside WASM is never presented', async t => {
  const { pool, session, workers, prepare } = fixture(t, 2);
  await pool.warmup(1, module);
  const pending = prepare();
  session.finishLazerFrame = () => false;
  workers[0].reply();
  assert.equal(await pending, false);
});

test('a timed-out lazer worker is retired before a late reply can corrupt the next frame', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { pool, workers, prepare, calls, pixels } = fixture(t, 2);
  await pool.warmup(1, module);
  const pending = prepare();
  t.mock.timers.tick(100);
  assert.equal(await pending, true);
  assert.deepEqual(calls, ['prepare2', 'send0', 'draw1', 'draw0', 'hud']);
  pixels().fill(56);
  workers[0].reply();
  assert.ok(workers[0].terminated && pixels().every(v => v === 56));
});

test('lazer retries on demand after a cooldown, then stops after a second consecutive failure', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let now = 50;
  t.mock.method(performance, 'now', () => now);
  const { pool, workers, prepare, calls } = fixture(t, 2);
  await pool.warmup(1, module);
  const pending = prepare();
  t.mock.timers.tick(50);
  assert.equal(await pending, true);
  now += 4999;
  prepare();
  assert.equal(calls.at(-1), 'sync');
  assert.equal(await pool.warmup(1, module), 1);
  assert.equal(workers.length, 1);
  now++;
  assert.equal(prepare(), undefined);
  assert.equal(await pool.starting, 2);
  assert.equal(workers.length, 2);
  const retry = prepare();
  workers[0].reply();
  workers[1].onmessage({ data: new Uint8Array() });
  assert.equal(await retry, true);
  assert.equal(pool.limit, 1);
  now += 10000;
  prepare();
  assert.equal(calls.at(-1), 'sync');
  assert.equal(workers.length, 2);
});

test('a successful lazer worker frame resets the retry allowance', async t => {
  let now = 0;
  t.mock.method(performance, 'now', () => now);
  const { pool, workers, prepare } = fixture(t, 2);
  await pool.warmup(1, module);
  for (let attempt = 0; attempt < 2; attempt++) {
    const failed = prepare();
    workers[attempt].onerror();
    assert.equal(await failed, true);
    assert.equal(pool.slots.length, 0);
    now += 5000;
    assert.equal(await pool.warmup(1, module), 2);
    const retry = prepare();
    workers[attempt + 1].reply();
    assert.equal(await retry, true);
  }
});

test('switching kernels retires both warming and in-flight workers before loading the next WASM', async t => {
  const { pool, workers, prepare, calls } = fixture(t);
  const stable = pool.warmup(1);
  assert.equal(await pool.warmup(3, module), 4);
  assert.equal(await stable, 1);
  assert.ok(workers[0].terminated && !workers[0].lazer);
  const pending = prepare();
  assert.equal(await pool.warmup(1), 2);
  assert.equal(await pending, false);
  assert.ok(workers.slice(1, 4).every(w => w.lazer && w.terminated));
  assert.equal(workers[4].lazer, false);
  assert.equal(calls.at(-1), 'draw3');
});
