import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { CpuLights } from '../../src/js/core/cpu-lights.js';

// Drive the real playback loop with a deterministic rAF and a timed GPU sink.
const hud = { hidden: true };
let tick;
let frameId = 0;
let wall = 0;
let clock;
let visibilityChanged;
globalThis.performance = { now: () => clock };
globalThis.requestAnimationFrame = fn => { tick = fn; return ++frameId; };
globalThis.cancelAnimationFrame = () => { tick = null; };
globalThis.document = {
  addEventListener(type, fn) { if (type === 'visibilitychange') visibilityChanged = fn; },
  getElementById: id => id === 'perf-hud' ? hud : id === 'buffer-overlay' ? null
    : { addEventListener() {}, setAttribute() {} },
};
globalThis.window = { __TAURI__: { core: {} } };
await import('../../src/js/locales.js');
await import('../../src/js/i18n.js');
const { default: loop, setSession } = await import('../../src/js/core/loop.js');
const app = {};
loop.init(app);
store.subscribe(s => loop.onState(s));
const { transport, perf } = app;

function open() {
  setSession({
    setBgBrightness() {},
    openingCues: () => '[]', gameplayAudio: () => '{}', lazerEffectGain: () => 1,
    framePrepareGpu() { clock += 2; }, gpuDraw() { clock += 1; },
    gpuSpriteCount: () => 42, gpuTransferTo() {}, free() {},
  });
}

async function play() {
  transport.toggle();
  await new Promise(resolve => setImmediate(resolve));
  assert.ok(store.get().playing);
}

function frame(dt) {
  wall += dt;
  clock = wall;
  tick(wall);
}

test.beforeEach(async () => {
  transport.stop();
  window.I18N.locale = 'zh-CN';
  store.set({
    open: true, pipeline: 'gpu', gpuTier: 3, gpuBackend: 'WebGPU', locale: 'zh-CN',
    renderMode: 'stable', scoreMode: 'v1',
    selectReady: true, resultsReady: true, nowMs: 2000, playStartMs: 0, durationMs: 100000,
  });
  open();
  await play();
});

test('average FPS and frame time use the same intervals, including genuine stalls', () => {
  frame(0);
  frame(10);
  frame(30);
  const sample = perf.stats();
  assert.equal(sample.fps, 50);
  assert.equal(sample.frameMs, 20);
  assert.equal(sample.wasmMs, 2);
  assert.equal(sample.blitMs, 1);
  assert.equal(sample.lowFps, null);
  frame(1100);
  assert.equal(perf.stats().frameMs, 380);
  assert.equal(perf.stats().slowFrames, 2);
});

test('percentiles, worst 1% and strict slow-frame threshold roll off together', () => {
  frame(0);
  frame(2000);
  for (let i = 0; i < 227; i++) frame(10);
  frame(16.7);
  for (let i = 0; i < 9; i++) frame(20);
  for (const dt of [30, 40, 50]) frame(dt);
  const sample = perf.stats();
  assert.equal(sample.count, 240);
  assert.equal(sample.p95Ms, 16.7);
  assert.equal(sample.lowFps, 25);
  assert.equal(sample.slowFrames, 12);
  assert.equal(sample.fps, 1000 / sample.frameMs);
});

test('paused redraws, scrubbing, reloads and pipeline changes cannot bridge samples', async () => {
  frame(0);
  frame(20);
  transport.stop();
  transport.render(3000);
  transport.scrubStart();
  transport.scrubMove(1000);
  transport.scrubEnd(1200, false);
  assert.equal(perf.stats().fps, null);
  await play();
  frame(500);
  assert.equal(perf.stats().fps, null);
  frame(10);
  assert.equal(perf.stats().fps, 100);
  open();
  assert.equal(perf.stats().fps, null);
  frame(250);
  frame(8);
  assert.equal(perf.stats().fps, 125);
  store.set({ pipeline: 'cpu' });
  assert.equal(perf.stats().fps, null);
});

test('pending CPU frames cannot present after reload or restart a second playback loop', async t => {
  let complete;
  t.mock.method(CpuLights.prototype, 'prepare', () => new Promise(resolve => { complete = resolve; }));
  store.set({ pipeline: 'cpu' });
  const initial = frameId;
  frame(0);
  assert.equal(frameId, initial);
  open();
  complete(true);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(frameId, initial + 1);
  assert.equal(perf.stats().wasmMs, null);

  frame(10);
  transport.stop();
  await play();
  assert.equal(frameId, initial + 2);
  complete(true);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(frameId, initial + 2);
  assert.equal(perf.stats().wasmMs, null);

  frame(10);
  store.set({ pipeline: 'gpu' });
  complete(true);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(frameId, initial + 3);
  frame(10);
  assert.equal(perf.stats().count, 0);
  frame(10);
  assert.equal(perf.stats().wasmMs, 2);
});

test('lazer scene, scroll and dim changes cancel the CPU destination before mutating WASM', async t => {
  const { applyLazerScene, applyScrollSetting, applyBgBrightness, getSession } =
    await import('../../src/js/core/loop.js');
  const calls = [];
  let complete;
  t.mock.method(CpuLights.prototype, 'prepareLazer', () => new Promise(resolve => { complete = resolve; }));
  t.mock.method(CpuLights.prototype, 'cancel', () => calls.push('cancel'));
  window.__TAURI__.core.invoke = async () => ({ success: true, data: {} });
  t.after(() => {
    delete window.__TAURI__.core.invoke;
    store.set({ chartPath: null, scrollOverride: null });
  });
  Object.assign(getSession(), {
    setLazerScene() { calls.push('scene'); },
    hasLazerSelect: () => false, meta: () => ({ play_start_ms: 0, duration_ms: 100000, scroll_setting: 8 }),
    uiAudio: () => '[]',
    setScrollSetting() { calls.push('scroll'); },
    setBgBrightness() { calls.push('dim'); },
  });
  store.set({ pipeline: 'cpu', renderMode: 'lazer', chartPath: 'chart.osu' });
  for (const [label, change] of [
    ['scene', applyLazerScene], ['scroll', () => applyScrollSetting(24)], ['dim', applyBgBrightness],
  ]) {
    frame(10);
    calls.length = 0;
    await change();
    assert.deepEqual(calls.slice(0, 2), ['cancel', label]);
    complete(true);
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(perf.stats().wasmMs, null);
  }
});

test('mode changes, hidden windows and buffering start fresh intervals', () => {
  frame(0);
  frame(10);
  for (const mode of [{ scoreMode: 'v2' }, { renderMode: 'lazer' }]) {
    store.set(mode);
    assert.equal(perf.stats().count, 0);
    frame(200);
    frame(10);
    assert.equal(perf.stats().count, 1);
  }
  document.hidden = true;
  visibilityChanged();
  frame(1000);
  frame(1000);
  assert.equal(perf.stats().count, 0);
  document.hidden = false;
  visibilityChanged();
  store.set({ nowMs: -2000 });
  frame(10);
  frame(10);
  assert.equal(perf.stats().wasmMs, 2);
  assert.equal(perf.stats().blitMs, 1);
  store.set({ selectReady: false });
  frame(10);
  store.set({ selectReady: true });
  frame(250);
  assert.equal(perf.stats().count, 0);
  frame(10);
  assert.equal(perf.stats().fps, 100);
});

test('the bilingual HUD shows missing data, timing breakdown and the window size', () => {
  perf.toggleHud();
  assert.match(hud.textContent, /平均 FPS —/);
  frame(0);
  for (let i = 0; i < 99; i++) frame(10);
  assert.equal(perf.stats().lowFps, null);
  frame(10);
  window.I18N.locale = 'en';
  store.set({ locale: 'en' });
  assert.match(hud.textContent, /Avg FPS 100\.0/);
  assert.match(hud.textContent, /P95 10\.0ms/);
  assert.match(hud.textContent, /1% Low 100\.0 FPS/);
  assert.match(hud.textContent, /Slow frames.*16\.7ms.*0 \/ 100/);
  assert.match(hud.textContent, /collect 2\.0ms.*submit 1\.0ms/);
  assert.match(hud.textContent, /tier 3.*sprites 42/);
  store.set({ pipeline: 'cpu' });
  assert.match(hud.textContent, /wasm —.*blit —/);
  assert.doesNotMatch(hud.textContent, /tier|sprites|NaN/);
  perf.toggleHud();
});

async function setupDrawer(t, stats = perf.stats) {
  // The drawer caches its last rendered values at module scope.
  const { default: drawer } = await import(`../../src/js/features/drawer/index.js?${encodeURIComponent(t.name)}`);
  let poll;
  const nodes = new Map();
  t.mock.method(globalThis, 'setInterval', (fn, ms) => {
    assert.equal(ms, 500);
    poll = fn;
  });
  t.mock.method(document, 'getElementById', id => {
    if (!nodes.has(id)) {
      const attributes = new Map();
      nodes.set(id, Object.assign(new EventTarget(), {
        id, value: '', children: [], classList: { toggle() {} }, blur() {},
        setAttribute: (key, value) => attributes.set(key, String(value)),
        getAttribute: key => attributes.get(key) ?? null,
        removeAttribute: key => attributes.delete(key),
        querySelectorAll: () => [], querySelector: () => ({ dataset: { tab: 'play' } }), closest: () => ({}),
      }));
    }
    return nodes.get(id);
  });
  const ui = { store, perf: { stats } };
  drawer.init(ui);
  t.after(store.subscribe(s => drawer.onState(s)));
  return { ui, poll };
}

test('advanced stats refresh on entry, language changes and 2 Hz polls only', async t => {
  let reads = 0;
  const { ui, poll } = await setupDrawer(t, () => { reads++; return perf.stats(); });
  const debug = document.getElementById('debug-stats');
  ui.drawer.toggle();
  ui.drawer.openTab('advanced');
  assert.equal(reads, 1);
  for (let i = 0; i < 50; i++) frame(10);
  assert.equal(reads, 1);
  poll();
  assert.equal(reads, 2);
  assert.match(debug.textContent, /平均 FPS 100\.0/);
  window.I18N.locale = 'en';
  store.set({ locale: 'en' });
  assert.match(debug.textContent, /Avg FPS 100\.0/);
  ui.drawer.close();
  poll();
  assert.equal(reads, 3);
  ui.drawer.toggle();
  assert.equal(reads, 4);
  ui.drawer.close();
});

test('lazer HUD controls follow the render mode and preserve stable settings', async t => {
  await setupDrawer(t);
  const meter = document.getElementById('score-meter');
  const progress = document.getElementById('progress-bar');
  const size = document.getElementById('score-meter-size');
  const hint = document.getElementById('lazer-hud-hint');
  const sizeHint = document.getElementById('lazer-meter-size-hint');
  const controls = [meter, progress, size];
  store.set({ scoreMode: 'lazer', scoreMeter: 'colour', progressBar: 'bottomright', scoreMeterSize: 1.7 });
  assert.deepEqual(controls.map(c => c.disabled), [false, false, false]);
  store.set({ renderMode: 'lazer', scoreMode: 'v1' });
  assert.deepEqual(controls.map(c => c.disabled), [true, true, true]);
  assert.deepEqual(controls.map(c => c.getAttribute('aria-describedby')), [hint.id, hint.id, sizeHint.id]);
  assert.equal(hint.hidden, false);
  assert.equal(sizeHint.hidden, false);
  assert.match(sizeHint.textContent, /跟随 lazer/);
  window.I18N.locale = 'en';
  store.set({ locale: 'en' });
  assert.match(sizeHint.textContent, /follows your lazer HUD/);
  store.set({ renderMode: 'stable' });
  assert.deepEqual(controls.map(c => c.disabled), [false, false, false]);
  assert.deepEqual(controls.map(c => c.value), ['colour', 'bottomright', '1.7']);
  assert.deepEqual(controls.map(c => c.getAttribute('aria-describedby')), [null, null, null]);
  assert.equal(hint.hidden, true);
  assert.equal(sizeHint.hidden, true);
  assert.equal(sizeHint.textContent, '');
  store.set({ scoreMeter: 'off' });
  assert.equal(size.disabled, true);
  store.set({ renderMode: 'lazer' });
  store.set({ renderMode: 'stable' });
  assert.deepEqual(controls.map(c => c.disabled), [false, false, true]);
  store.set({ scoreMeter: 'error' });
  assert.equal(size.disabled, false);
});

test('dim overrides persist separately and can return to the current lazer setting', async t => {
  const patches = [];
  window.__TAURI__.core.invoke = async (cmd, { patch }) => {
    assert.equal(cmd, 'config_save');
    patches.push(patch);
    return { success: true };
  };
  t.after(() => { delete window.__TAURI__.core.invoke; });
  await setupDrawer(t);
  const slider = document.getElementById('bg-dim-slider');
  const reset = document.getElementById('bg-dim-reset');
  store.set({ renderMode: 'stable', bgBrightness: 0.25, lazerDimLevel: 0.4, lazerBgBrightness: null });
  assert.equal(slider.value, '75');
  assert.equal(reset.hidden, true);
  slider.value = '50';
  slider.dispatchEvent(new Event('change'));
  store.set({ renderMode: 'lazer' });
  assert.equal(slider.value, '40');
  assert.equal(reset.disabled, true);
  for (const dim of [100, 0]) {
    slider.value = String(dim);
    slider.dispatchEvent(new Event('input'));
    assert.equal(store.get().lazerBgBrightness, 1 - dim / 100);
    slider.dispatchEvent(new Event('change'));
  }
  store.set({ renderMode: 'stable' });
  assert.equal(slider.value, '50');
  store.set({ renderMode: 'lazer' });
  assert.equal(slider.value, '0');
  assert.equal(reset.hidden, false);
  assert.equal(reset.disabled, false);
  reset.dispatchEvent(new Event('click'));
  assert.equal(slider.value, '40');
  assert.equal(reset.disabled, true);
  assert.deepEqual(patches, [
    { bg_brightness: 0.5 }, { lazer_bg_brightness: 0 },
    { lazer_bg_brightness: 1 }, { lazer_bg_brightness: null },
  ]);
});
