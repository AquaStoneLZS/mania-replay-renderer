import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { sessionRebuildActive } from '../../src/js/core/session-gate.js';
import { localizeError } from '../../src/js/core/ipc.js';
import { setResultsMs, setSelectMs, SELECT_MS, RESULTS_MS, LAZER_RESULTS } from '../../src/js/core/segments.js';
import { ensureWasm, getSession, warmSceneFonts } from '../../src/js/core/preview-session.js';

// Keep the production constructors, handover, drop gate and temporary-pack
// ownership. The WASM stand-in can fail at any stage before GPU transfer.
const allocated = [];
class Preview {
  freed = 0;
  transfers = 0;
  constructor() { allocated.push(this); }
  static newAuto() { return new Preview(); }
  setSongselect(json) {
    const scene = JSON.parse(json);
    if (!scene || !Array.isArray(scene.scores)) throw 'songselect: invalid scene payload';
  }
  applySettings() {}
  setRenderMode() {}
  setLaneColours() {}
  setBgBrightness(value) { this.brightness = value; }
  gpuTransferTo() { this.transfers++; }
  meta() { return { play_start_ms: 0, duration_ms: 20000, intro_ms: 4200, outro_ms: 6500, lazer_results: false }; }
  free() { this.freed++; }
  framePrepare() {}
  frameWidth() { return 1; }
  frameHeight() { return 1; }
  framePtr() { return 4; }
  frameLen() { return 4; }
}
globalThis.Preview = Preview;
const hooks = registerHooks({
  resolve(name, context, next) {
    if (name !== '/wasm/preview.js') return next(name, context);
    return { shortCircuit: true, url: 'data:text/javascript,' + encodeURIComponent(`
      export default () => ({ memory: { buffer: new ArrayBuffer(8) } });
      export const WasmPreview = globalThis.Preview;
      export const cachedContentKeys = () => [];
      export const warmSceneFonts = () => true;
    `) };
  },
});
globalThis.fetch = async () => ({ ok: true, arrayBuffer: () => Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0) });
await ensureWasm();
hooks.deregister();
delete globalThis.Preview;

const released = [];
let attempt;
function invoke(cmd, args) {
  if (cmd === 'prepare_replay') return { data: { chartPath: 'map.osu', tempId: 'pack-' + ++attempt } };
  if (cmd === 'release_beatmap') released.push(args.tempId);
  return { data: { images: {}, osr: '', songselect: { scores: [] } } };
}
globalThis.document = { getElementById: id => id === 'buffer-overlay' ? null : {
  hidden: true, style: {}, classList: { add() {}, remove() {} }, setAttribute() {}, addEventListener() {},
  getContext() { return { canvas: this, putImageData() {} }; },
} };
globalThis.ImageData = class {};
globalThis.requestAnimationFrame = () => 1;
globalThis.cancelAnimationFrame = () => {};
globalThis.window = {
  I18N: { t: key => key }, clearTimeout, matchMedia: () => ({}), addEventListener() {},
  __TAURI__: { core: { invoke }, webview: { getCurrentWebview: () => ({ onDragDropEvent() {} }) } },
};
const { setSession } = await import('../../src/js/core/loop.js');
const { default: drop } = await import('../../src/js/features/drop/index.js');
const app = { store, transport: { stop() {}, render() {} }, skins: { currentStack: () => [] }, gpu: { switchToGpu() {} } };
drop.init(app);

test('startup font warm-up retries a transient failure once and shares a successful load', async t => {
  let calls = 0;
  t.mock.method(console, 'warn', () => {});
  t.mock.method(window.__TAURI__.core, 'invoke', (cmd, args) => {
    if (cmd === 'scene_fonts' && ++calls === 1) throw new Error('temporarily unavailable');
    return invoke(cmd, args);
  });
  await warmSceneFonts();
  await Promise.all([warmSceneFonts(), warmSceneFonts()]);
  await warmSceneFonts();
  assert.equal(calls, 2);
});

function previousReplay() {
  attempt = 0;
  released.length = 0;
  store.set({ pipeline: 'cpu', renderMode: 'stable', laneColours: { mode: 'skin' } });
  const old = new Preview();
  setSession(old);
  store.set({
    open: true, nowMs: 1234, osrPath: 'old.osr', tempId: 'old-pack', replayChartPath: null, chartPath: null,
    pipeline: 'gpu', renderMode: 'lazer', lazerDimLevel: 0.5, lazerSceneRevision: 8,
    laneColours: { mode: 'uniform', uniform: [1, 2, 3, 255] },
  });
  setSelectMs(5700);
  setResultsMs(9750, true);
  return old;
}

for (const [method, auto] of [['applySettings', true], ['setRenderMode'], ['meta'], ['setLaneColours']]) {
  test(method + ' failure releases only the candidate and permits a replay retry', async t => {
    const old = previousReplay();
    const failure = t.mock.method(Preview.prototype, method, () => { throw new Error(method); });
    if (auto) await app.sessions.openAutoSession('map.osu', false, 1, true);
    else await app.sessions.openReplay('new.osr');
    const candidate = allocated.at(-1);
    assert.ok(store.get().status.includes(method), store.get().status);
    assert.equal(sessionRebuildActive(), false);
    assert.equal(getSession(), old);
    assert.deepEqual([old.freed, old.transfers, candidate.freed], [0, 0, 1]);
    const s = store.get();
    assert.deepEqual([s.osrPath, s.tempId, s.nowMs, s.lazerDimLevel, s.lazerSceneRevision], ['old.osr', 'old-pack', 1234, 0.5, 8]);
    assert.deepEqual([SELECT_MS, RESULTS_MS, LAZER_RESULTS], [5700, 9750, true]);
    assert.deepEqual(released, auto ? [] : ['pack-1']);
    failure.mock.restore();
    assert.equal(await app.sessions.openReplay('new.osr'), 'opened', s.status);
    assert.equal(getSession(), allocated.at(-1));
    assert.equal(getSession().freed, 0);
    assert.deepEqual([old.freed, old.transfers, candidate.freed], [1, 1, 1]);
    assert.equal(s.tempId, auto ? 'pack-1' : 'pack-2');
    assert.deepEqual(released, auto ? ['old-pack'] : ['pack-1', 'old-pack']);
  });
}

test('replay and Auto report unreadable charts separately from invalid charts', () => {
  assert.equal(localizeError('cannot read chart: access denied'), 'error.cannotReadChart');
  assert.equal(localizeError('cannot read chart file'), 'error.cannotReadChart');
  assert.equal(localizeError('chart parse failed: bad field'), 'error.invalidChart');
});

for (const auto of [false, true]) {
  const kind = auto ? 'Auto' : 'replay';
  const open = () => auto ? app.sessions.openAutoSession('map.osu', false) : app.sessions.openReplay('new.osr');
  test(kind + ' rejects missing or invalid scene data before GPU transfer and can retry', async t => {
    const old = previousReplay();
    for (const songselect of [undefined, { scores: 42 }]) {
      const fail = t.mock.method(window.__TAURI__.core, 'invoke', (cmd, args) => {
        const result = invoke(cmd, args);
        if (cmd.startsWith('preview_load_')) result.data.songselect = songselect;
        return result;
      });
      await open();
      fail.mock.restore();
      assert.match(store.get().status, /error.invalidSongselect/);
      assert.equal(getSession(), old);
      assert.equal(allocated.at(-1).freed, 1);
      assert.equal(old.transfers, 0);
      assert.equal(sessionRebuildActive(), false);
    }
    assert.ok(await open());
    assert.equal(old.freed, 1);
  });

  test(kind + ' starts both deferred batches even if the first CPU frame fails', async t => {
    const old = previousReplay();
    store.set({ renderMode: 'stable', selectReady: true, resultsReady: true, deferredFailures: { select: 1, results: 2 } });
    const failure = t.mock.method(app.transport, 'render', () => { throw new RangeError('Invalid CPU frame'); });
    let first;
    const unsubscribe = store.subscribe(s => {
      if (getSession() !== old) first ??= [s.selectReady, s.resultsReady, s.deferredFailures];
    });
    try { await open(); } finally { unsubscribe(); }
    await new Promise(resolve => setImmediate(resolve));
    assert.deepEqual(first, [false, false, { select: 0, results: 0 }]);
    assert.match(store.get().status, /Invalid CPU frame/);
    assert.equal(store.get().selectReady, true);
    assert.equal(store.get().resultsReady, true);
    assert.equal(sessionRebuildActive(), false);
    failure.mock.restore();
    assert.ok(await open());
  });
}

test('opening stable after lazer resets the intro, results duration and music ducking mode', async () => {
  const old = previousReplay();
  const seen = [];
  const unsubscribe = store.subscribe(s => {
    if (getSession() !== old) seen.push([s.osrPath, s.tempId, s.renderMode, s.lazerSceneRevision, LAZER_RESULTS]);
  });
  try {
    assert.equal(await app.sessions.openReplay('new.osr'), 'opened', store.get().status);
  } finally {
    unsubscribe();
  }
  assert.deepEqual(seen[0], ['new.osr', 'pack-1', 'stable', 0, false]);
  assert.deepEqual([SELECT_MS, RESULTS_MS, LAZER_RESULTS], [4200, 6500, false]);
  assert.equal(getSession().brightness, store.get().bgBrightness);
});
