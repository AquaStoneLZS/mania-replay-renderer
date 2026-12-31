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
  store.set({ selectReady: true, resultsReady: true });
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
    nowMs: 2000, playStartMs: 0, durationMs: 100000,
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
  globalThis.Option = class { constructor(text, value) { this.text = text; this.value = value; } };
  t.after(() => { delete globalThis.Option; });
  globalThis.ResizeObserver = class { observe() {} };
  t.after(() => { delete globalThis.ResizeObserver; });
  t.mock.method(globalThis, 'setInterval', (fn, ms) => {
    assert.equal(ms, 500);
    poll = fn;
  });
  t.mock.method(document, 'getElementById', id => {
    if (!nodes.has(id)) {
      const attributes = new Map();
      const classes = new Set();
      nodes.set(id, Object.assign(new EventTarget(), {
        id, value: '', textContent: '', children: [], dataset: {}, blur() {}, focus() {},
        scrollTop: 0, clientHeight: 400, scrollHeight: 1600,
        scrollTo({ top }) { this.scrollTop = Math.min(top, this.scrollHeight - this.clientHeight); },
        getBoundingClientRect: () => ({ top: 0, bottom: 400 }),
        classList: {
          add: name => classes.add(name), remove: name => classes.delete(name),
          contains: name => classes.has(name),
          toggle: (name, on) => on ? classes.add(name) : classes.delete(name),
        },
        replaceChildren(...items) { this.children = items; },
        setAttribute: (key, value) => attributes.set(key, String(value)),
        getAttribute: key => attributes.get(key) ?? null,
        removeAttribute: key => attributes.delete(key),
        querySelectorAll: selector => selector === '.drawer-panel' ? panels
          : [...nodes.values()].filter(n => n.classList.contains('is-filtered-out')),
        querySelector: selector => document.getElementById(selector), closest: () => ({}),
      }));
    }
    return nodes.get(id);
  });
  const el = document.getElementById;
  const panels = ['general', 'library', 'display', 'skins', 'audio', 'profile', 'advanced', 'about'].map((name, index) => {
    const tab = el('tab-' + name);
    tab.dataset.tab = name;
    el('drawer-tabs').children.push(tab);
    const p = el(name);
    p.dataset.panel = name;
    p.offsetTop = index * 200;
    p.children = [el(name + '-title'), el(name + '-row')];
    return p;
  });
  el('library-row').textContent = '目录';
  el('audio-row').textContent = '全局偏移 单曲偏移';
  const skipLink = el('link-skip');
  skipLink.textContent = '跳过前奏';
  skipLink.dataset.target = 'quick-skip';
  el('quick-links').children.push(skipLink);
  el('display-row').textContent = '跟随皮肤轨道位置';
  const pan = el('stage-pan-block');
  pan.textContent = '轨道平移';
  pan.dataset.reveal = 'display-row';
  el('display').children.push(pan);
  const ui = { store, perf: { stats } };
  drawer.init(ui);
  t.after(store.subscribe(s => drawer.onState(s)));
  return { ui, poll };
}

test('stable default skin preference persists and is hidden in lazer mode', async t => {
  const { ui } = await setupDrawer(t);
  const calls = [];
  let rebuilds = 0;
  ui.skins = { refreshPreferences() { rebuilds++; } };
  window.__TAURI__.core.invoke = async (cmd, args) => {
    calls.push([cmd, args.patch]);
    return { success: true };
  };
  t.after(() => {
    delete window.__TAURI__.core.invoke;
    store.set({ stableSkinSource: 'auto', renderMode: 'stable' });
  });
  store.set({ stableSkinSource: 'auto', renderMode: 'stable' });
  const row = document.getElementById('stable-skin-source-row');
  const select = document.getElementById('stable-skin-source');
  assert.equal(row.hidden, false);
  assert.equal(select.value, 'auto');
  select.value = 'builtin';
  select.dispatchEvent(new Event('change'));
  assert.equal(store.get().stableSkinSource, 'builtin');
  assert.equal(rebuilds, 1);
  assert.deepEqual(calls, [['config_save', { stable_skin_source: 'builtin' }]]);
  store.set({ renderMode: 'lazer' });
  assert.equal(row.hidden, true);
  store.set({ renderMode: 'stable' });
  assert.equal(select.value, 'builtin');
});

test('settings navigation follows scrolling and search restores the previous location', async t => {
  const { ui } = await setupDrawer(t);
  const el = document.getElementById;
  const body = el('.drawer-body');
  const search = el('settings-search');
  ui.drawer.openTab('advanced');
  assert.equal(body.scrollTop, 1200);
  assert.equal(el('tab-advanced').getAttribute('aria-current'), 'location');
  body.scrollTop = 226;
  body.dispatchEvent(new Event('scroll'));
  assert.equal(el('tab-library').getAttribute('aria-current'), 'location');
  search.value = '偏移';
  search.dispatchEvent(new Event('input'));
  assert.equal(body.scrollTop, 0);
  assert.equal(el('library').hidden, true);
  assert.equal(el('audio').hidden, false);
  assert.equal(el('advanced').hidden, true);
  search.value = '轨道平移';
  search.dispatchEvent(new Event('input'));
  assert.equal(el('display-row').classList.contains('is-filtered-out'), false);
  assert.equal(el('display').hidden, false);
  search.value = 'no matching setting';
  search.dispatchEvent(new Event('input'));
  assert.equal(el('settings-empty').hidden, false);
  ui.drawer.escape();
  assert.equal(store.get().drawerOpen, true);
  assert.equal(body.scrollTop, 226);
  assert.equal(search.value, '');
  assert.equal(el('audio-row').classList.contains('is-filtered-out'), false);
  ui.drawer.escape();
  assert.equal(store.get().drawerOpen, false);
});

test('only expanded, visible diagnostics read timing data on entry, language changes and 2 Hz polls', async t => {
  let reads = 0;
  const { ui, poll } = await setupDrawer(t, () => { reads++; return perf.stats(); });
  const debug = document.getElementById('debug-stats');
  const details = document.getElementById('performance');
  ui.drawer.toggle();
  ui.drawer.openTab('advanced');
  poll();
  assert.equal(reads, 0);
  details.open = true;
  details.dispatchEvent(new Event('toggle'));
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
  details.getBoundingClientRect = () => ({ top: 420, bottom: 600 });
  poll();
  assert.equal(reads, 4);
  ui.drawer.close();
});

test('resource estimates poll only while visible and include retained GPU allocations on CPU', async t => {
  const { ui, poll } = await setupDrawer(t);
  let reads = 0;
  const report = {
    wasm: 10485760, pixels: 1048576, cached: 0,
    gpu: { backend: 'WebGL2', width: 1280, height: 720, limit: 8192, total: 2097152,
      peak: 3145728, released: 1048576, unused: 2097152, count: 1, groups: { fonts: 2097152 },
      top: [[2097152, 9, 'fonts', 2048, 1024, 1, false, 'R8']] },
  };
  ui.perf.resources = () => { reads++; return report; };
  const details = document.getElementById('resources');
  const stats = document.getElementById('resource-stats');
  ui.drawer.toggle();
  ui.drawer.openTab('advanced');
  poll();
  assert.equal(reads, 0);
  details.open = true;
  details.dispatchEvent(new Event('toggle'));
  assert.match(stats.textContent, /lazer 字体 +2\.00 MiB/);
  assert.match(stats.textContent, /2048×1024 · R8 .*未绘制/);
  assert.doesNotMatch(stats.textContent, /RGBA8/);
  assert.equal(reads, 1);
  window.I18N.locale = 'en';
  store.set({ locale: 'en', pipeline: 'cpu' });
  poll();
  assert.match(stats.textContent, /CPU[\s\S]*WebGL2[\s\S]*Not drawn/);
  report.gpu = null;
  poll();
  assert.doesNotMatch(stats.textContent, /WebGL2/);
  details.getBoundingClientRect = () => ({ top: 420, bottom: 600 });
  const before = reads;
  poll();
  assert.equal(reads, before);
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
  assert.equal(sizeHint.hidden, false);
  assert.match(sizeHint.textContent, /Turn on the score meter/);
  assert.equal(size.getAttribute('aria-describedby'), sizeHint.id);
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
  assert.equal(reset.disabled, false);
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
  assert.equal(reset.disabled, false);
  reset.dispatchEvent(new Event('click'));
  assert.equal(slider.value, '40');
  assert.equal(reset.disabled, true);
  assert.deepEqual(patches, [
    { bg_brightness: 0.5 }, { lazer_bg_brightness: 0 },
    { lazer_bg_brightness: 1 }, { lazer_bg_brightness: null },
  ]);
});

test('quick adjustments restore original scoring and keep the replay when switching to Auto', async t => {
  const { ui } = await setupDrawer(t);
  const el = document.getElementById;
  const calls = [];
  ui.sessions = {
    openAutoSession: (...args) => calls.push(args),
    openReplay: (...args) => calls.push(args),
    setScoreMode: scoreMode => store.set({ scoreMode }),
  };
  store.set({ sessionKind: 'replay', replayChartPath: 'chart', osrPath: 'replay', rate: 1.5,
    originalScoreMode: 'v2', scoreMode: 'lazer', renderMode: 'stable' });
  assert.equal(el('score-mode-reset').disabled, false);
  el('score-mode-reset').dispatchEvent(new Event('click'));
  assert.equal(store.get().scoreMode, 'v2');
  assert.equal(store.get().renderMode, 'stable');
  assert.equal(el('score-mode-reset').disabled, true);
  el('source-auto').dispatchEvent(new Event('click'));
  store.set({ sessionKind: 'auto' });
  assert.equal(el('source-replay').hidden, false);
  el('source-replay').dispatchEvent(new Event('click'));
  store.set({ osrPath: null, replayChartPath: null });
  assert.equal(el('source-replay').hidden, true);
  assert.equal(el('source-auto').getAttribute('aria-pressed'), 'true');
  el('source-replay').dispatchEvent(new Event('click'));
  assert.deepEqual(calls, [['chart', false, 1.5, true], ['replay', true]]);
});

test('search follows skippable intros and only custom skips expose the time slider', async t => {
  const { ui } = await setupDrawer(t);
  const el = document.getElementById;
  store.set({ skipPlan: null, skipMode: 'follow', rate: 1.5 });
  ui.drawer.openTab('display');
  el('settings-search').value = '跳过前奏';
  el('settings-search').dispatchEvent(new Event('input'));
  assert.equal(el('quick-skip').hidden, true);
  assert.equal(el('quick-results').hidden, true);
  store.set({ skipPlan: { targetMs: 15000, clickMs: null } });
  assert.equal(el('quick-results').hidden, false);
  assert.equal(el('settings-empty').hidden, true);
  assert.equal(el('quick-skip').hidden, false);
  assert.equal(el('skip-time').hidden, true);
  store.set({ skipMode: 'at', skipAtSec: 5 });
  assert.equal(el('skip-time').hidden, false);
  assert.equal(el('skip-at').max, '9.9');
  assert.equal(el('skip-at-value').value, '5.0 s');
  store.set({ skipMode: 'off' });
  assert.equal(el('skip-time').hidden, true);
  ui.drawer.escape();
  assert.equal(el('quick-results').hidden, true);
  ui.drawer.close();
});
