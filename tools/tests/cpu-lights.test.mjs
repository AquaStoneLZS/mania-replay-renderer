import test from 'node:test';
import assert from 'node:assert/strict';
import { CpuLights } from '../../src/js/core/cpu-lights.js';

// Real transfers detach the sender's buffer. Hold each reply until its test
// releases it, so cancellation, out-of-order completion and timeouts are deterministic.
function fixture(t, threads = 4, hardware = 4, minArea = 0, fourArea = 0) {
  const workers = [];
  t.mock.getter(globalThis, 'navigator', () => ({ hardwareConcurrency: hardware }));
  globalThis.Worker = class {
    constructor() {
      workers.push(this);
      queueMicrotask(() => this.onmessage?.({ data: 'ready' }));
    }
    postMessage(data, transfer) {
      this.packet = structuredClone(data, { transfer });
    }
    reply() {
      const { buffer, tile } = this.packet;
      const rgba = new Uint8Array(buffer);
      for (let i = 0; i < tile.width * tile.height; i++) rgba[i * 4]++;
      this.onmessage?.({ data: structuredClone(buffer, { transfer: [buffer] }) });
    }
    terminate() { this.terminated = true; }
  };
  const pool = new CpuLights(threads, minArea, fourArea);
  t.after(() => { pool.dispose(); delete globalThis.Worker; });
  const memory = new WebAssembly.Memory({ initial: 1 });
  const pixels = () => new Uint8Array(memory.buffer, 64, 400);
  const calls = [];
  const session = {
    framePtr: () => 64, frameWidth: () => 10, frameHeight: () => 10,
    framePrepare() { calls.push('sync'); },
    framePrepareSplit() {
      calls.push('split');
      // Two lights share one 2x2 texture. Bounds [2,8) x [1,9).
      return new Float64Array([512, 2, 2, 2.5, 1.5, 5, 7, 1, 512, 2, 2, 3, 2, 3, 4, 0.5]);
    },
    cpuLightBand() {
      return new Float64Array([512, 2, 2, 2.5, 1.5, 5, 7, 1, 0, 2, 512, 2, 2, 3, 2, 3, 4, 0.5, 0, 2]);
    },
    blendCpuRows(start, end) {
      calls.push([start, end]);
      for (let y = start; y < end; y++) {
        for (let x = 2; x < 8; x++) pixels()[(y * 10 + x) * 4]++;
      }
    },
  };
  return { memory, session, workers, pool, calls, pixels };
}

function checkRows(pixels) {
  const expected = new Uint8Array(400);
  for (let y = 1; y < 9; y++) {
    for (let x = 2; x < 8; x++) expected[(y * 10 + x) * 4] = 1;
  }
  assert.deepEqual(pixels(), expected);
}

test('one lane and low hardware concurrency never start workers', async t => {
  const { session, memory, workers, pool, calls } = fixture(t, 4, 1);
  assert.equal(await pool.warmup(), 1);
  pool.prepare(session, memory, 50);
  assert.equal(workers.length, 0);
  assert.deepEqual(calls, ['sync']);
});

test('small, empty and over-budget frames never start workers or repeat judgement', t => {
  const { session, memory, workers, pool, calls } = fixture(t, 4, 4, 61);
  pool.prepare(session, memory, 50);
  session.framePrepareSplit = () => new Float64Array();
  pool.prepare(session, memory, 60);
  session.framePrepareSplit = () => new Float64Array([512, 1024, 1024, 0, 0, 10, 10, 1]);
  session.cpuLightBand = () => new Float64Array([512, 1024, 1024, 0, 0, 10, 10, 1, 0, 512]);
  pool.prepare(session, memory, 70);
  assert.equal(workers.length, 0);
  assert.deepEqual(calls, ['split', [0, 10], [0, 10]]);
});

test('three hardware threads select two lanes and warmup alone expires', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { pool, session, memory, workers, calls } = fixture(t, 4, 3);
  assert.equal(pool.prepare(session, memory, 50), undefined);
  assert.deepEqual(calls, ['split', [0, 10]]);
  assert.equal(await pool.warmup(), 2);
  assert.equal(workers.length, 1);
  t.mock.timers.tick(5000);
  assert.ok(workers[0].terminated);
  assert.equal(pool.ready, false);
});

test('workers scale on demand and shrink during sustained two-lane playback', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { pool, session, memory, workers } = fixture(t, 4, 4, 0, 61);
  pool.prepare(session, memory, 0);
  assert.equal(await pool.starting, 2);
  assert.equal(workers.length, 1);
  pool.fourArea = 0;
  pool.prepare(session, memory, 10);
  assert.equal(await pool.starting, 4);
  assert.equal(workers.length, 3);
  pool.fourArea = 61;
  t.mock.timers.tick(3000);
  const pending = pool.prepare(session, memory, 3010);
  workers[0].reply();
  assert.equal(await pending, true);
  t.mock.timers.tick(2000);
  assert.ok(workers[1].terminated && workers[2].terminated);
  assert.deepEqual(pool.slots.map(s => s.worker), [workers[0]]);
  pool.fourArea = 0;
  pool.prepare(session, memory, 5010);
  assert.equal(await pool.starting, 4);
  assert.equal(workers.length, 5);
});

test('disposing during a frame cancels all outstanding jobs without waiting for timeouts', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { pool, session, memory, workers, calls } = fixture(t);
  await pool.warmup();
  const pending = pool.prepare(session, memory, 50);
  pool.dispose();
  assert.equal(await pending, false);
  assert.ok(workers.every(w => w.terminated));
  assert.equal(pool.slots.length, 0);
  assert.deepEqual(calls, ['split', [7, 9]]);
});

test('a four-lane frame restores only its bands after memory growth, in any completion order', async t => {
  const { pool, memory, session, workers, calls, pixels } = fixture(t);
  assert.equal(await pool.warmup(), 4);
  const result = pool.prepare(session, memory, 50);
  assert.equal(pool.lastThreads, 4);
  assert.deepEqual(calls, ['split', [7, 9]]);
  for (const { packet } of workers) {
    assert.equal(packet.used, 6 * 2 * 4 + 16);
    assert.equal(packet.lights[0], packet.lights[10]);
  }
  memory.grow(1);
  for (const i of [2, 0, 1]) workers[i].reply();
  assert.equal(await result, true);
  checkRows(pixels);
});

test('only merged sampled rows of a large texture are copied after all band queries', async t => {
  const { pool, memory, session, workers, calls } = fixture(t);
  await pool.warmup();
  const light = [512, 1024, 1024, 0, 0, 10, 10, 1];
  session.framePrepareSplit = () => new Float64Array(light);
  const bands = [];
  session.cpuLightBand = (start, end) => {
    bands.push([start, end]);
    memory.grow(1);
    return new Float64Array([...light, start + 1, end + 1, ...light, start, end]);
  };
  for (let y = 0; y < 10; y++) new Uint8Array(memory.buffer, 512 + y * 4096, 4096).fill(y);
  const pending = pool.prepare(session, memory, 50);
  assert.deepEqual(bands, [[0, 2], [2, 4], [4, 6]]);
  assert.deepEqual(calls, [[6, 10]]);
  for (const worker of workers) {
    const { buffer, tile, used, lights } = worker.packet;
    const start = tile.top;
    assert.equal(used, 80 + 3 * 4096);
    for (const i of [0, 10]) {
      assert.equal(lights[i], 80);
      assert.equal(lights[i + 8], start);
      assert.equal(lights[i + 9], start + 3);
    }
    for (let y = 0; y < 3; y++) {
      assert.ok(new Uint8Array(buffer, 80 + y * 4096, 4096).every(v => v === start + y));
    }
    worker.reply();
  }
  assert.equal(await pending, true);
});

test('an oversized last band falls back before dispatching any earlier bands', async t => {
  const { pool, memory, session, workers, calls } = fixture(t);
  await pool.warmup();
  const band = session.cpuLightBand;
  session.cpuLightBand = start => start < 5 ? band() :
    new Float64Array([512, 1024, 1024, 0, 0, 10, 10, 1, 0, 512]);
  assert.equal(pool.prepare(session, memory, 50), undefined);
  assert.deepEqual(calls, ['split', [0, 10]]);
  assert.ok(workers.every(w => !w.packet));
});

test('skipping an empty band leaves later workers and the main thread on their original rows', async t => {
  const { pool, memory, session, workers, calls, pixels } = fixture(t);
  await pool.warmup();
  const band = session.cpuLightBand;
  session.cpuLightBand = start => start === 3 ? new Float64Array() : band();
  const pending = pool.prepare(session, memory, 50);
  assert.equal(workers[0].packet.tile.top, 1);
  assert.equal(workers[1].packet.tile.top, 5);
  assert.equal(workers[2].packet, undefined);
  assert.deepEqual(calls, ['split', [7, 9]]);
  workers[0].reply();
  workers[1].reply();
  assert.equal(await pending, true);
  assert.ok(pixels().subarray(3 * 40, 5 * 40).every(v => v === 0));
});

test('a failure after dispatch blends only failed rows and disables further dispatch', async t => {
  const { pool, memory, session, workers, calls, pixels } = fixture(t);
  await pool.warmup();
  const result = pool.prepare(session, memory, 50);
  workers[0].reply();
  workers[1].onerror();
  workers[2].onmessage({ data: new ArrayBuffer(1) });
  assert.equal(await result, true);
  checkRows(pixels);
  pool.prepare(session, memory, 60);
  assert.deepEqual(calls, ['split', [7, 9], [3, 5], [5, 7], 'sync']);
  assert.ok(workers.every(w => w.terminated));
});

test('cancelled bands cannot overwrite a newer frame or call a freed session', async t => {
  const { pool, memory, session, workers, pixels } = fixture(t, 2);
  await pool.warmup();
  const result = pool.prepare(session, memory, 50);
  pool.cancel();
  session.blendCpuRows = () => assert.fail('freed session');
  pixels().fill(63);
  workers[0].reply();
  assert.equal(await result, false);
  assert.ok(pixels().every(v => v === 63));
});

test('late replies after a cancelled timeout cannot satisfy a later frame', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { pool, memory, session, workers, pixels, calls } = fixture(t, 2);
  await pool.warmup();
  const pending = pool.prepare(session, memory, 50);
  pool.cancel();
  t.mock.timers.tick(100);
  assert.equal(await pending, false);
  assert.ok(workers[0].terminated);
  pool.prepare(session, memory, 60);
  pixels().fill(63);
  workers[0].reply();
  assert.ok(pixels().every(v => v === 63));
  assert.deepEqual(calls, ['split', [5, 9], 'sync']);
});

test('timeout without cancellation restores a complete frame exactly once', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { pool, memory, session, pixels, calls } = fixture(t, 2);
  await pool.warmup();
  const pending = pool.prepare(session, memory, 50);
  t.mock.timers.tick(100);
  assert.equal(await pending, true);
  checkRows(pixels);
  assert.deepEqual(calls, ['split', [5, 9], [1, 5]]);
});
