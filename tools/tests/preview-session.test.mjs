import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { loadPreviewData } from '../../src/js/core/preview-session.js';
import { resourceLines } from '../../src/js/core/preview-perf.js';

globalThis.document = {
  getElementById: id => id === 'buffer-overlay' ? null : { hidden: true, addEventListener() {} },
};
const {
  default: loop, setSession, getSession, kickDeferredLoad, resetDeferred,
} = await import('../../src/js/core/loop.js');
const app = {};
loop.init(app);

function session(log) {
  return {
    setScrollSetting(value) { log.push(['scroll', value]); },
    setBgBrightness(value) { log.push(['brightness', value]); },
    setLaneColours(json) { log.push(['colours', JSON.parse(json)]); },
    gpuTransferTo(next) { log.push(['transfer', next]); },
    loadSkinElement(name) { log.push(['skin', name]); return true; },
    free() { log.push(['free']); },
  };
}

test('GPU handover uses the newly detected client and only frees the replaced session', () => {
  const log = [];
  const first = session(log);
  const next = session(log);
  setSession(first);
  const laneColours = { mode: 'uniform', uniform: [10, 20, 30, 120], individual: {} };
  store.set({
    pipeline: 'gpu', renderMode: 'lazer', lazerDimLevel: 0.25, lazerBgBrightness: null,
    laneColours, scrollOverride: 33, scrubbing: true,
  });
  log.length = 0;
  setSession(next, { scrollOverride: 18.5 });
  assert.equal(getSession(), next);
  assert.equal(store.get().scrubbing, false);
  assert.equal(store.get().lazerDimLevel, null);
  assert.deepEqual(log, [
    ['scroll', 18.5], ['brightness', 1 - 0.7], ['colours', laneColours], ['transfer', next], ['free'],
  ]);
  log.length = 0;
  setSession(next);
  assert.deepEqual(log, []);
});

test('a delayed skin upload cannot mutate a replacement session or mark it ready', async t => {
  const uploads = [];
  const timers = [];
  t.mock.method(globalThis, 'setTimeout', callback => timers.push(callback));
  t.mock.method(console, 'warn', () => {});
  store.set({ pipeline: 'cpu', renderMode: 'stable', laneColours: { mode: 'skin' } });
  const first = session(uploads);
  first.loadSkinElement = name => { uploads.push(['skin', name]); return false; };
  setSession(first);
  const seq = store.get().statusSeq;
  const old = kickDeferredLoad({ deferred: {
    select: { first: btoa('1'), stale: btoa('2') },
    results: { stale: btoa('3') },
  } });
  assert.equal(timers.length, 1);
  setSession(session(uploads));
  resetDeferred();
  timers.shift()();
  await old;
  assert.deepEqual(uploads.filter(([key]) => key === 'skin'), [['skin', 'first']]);
  assert.equal(timers.length, 0);
  assert.equal(store.get().selectReady, false);
  assert.equal(store.get().resultsReady, false);
  assert.equal(store.get().statusSeq, seq);
  assert.deepEqual(store.get().deferredFailures, { select: 0, results: 0 });
});

test('failed deferred uploads do not block rendering and stay visible in diagnostics', async t => {
  globalThis.window = { __TAURI__: { core: {} } };
  await import('../../src/js/locales.js');
  await import('../../src/js/i18n.js');
  t.after(() => { delete globalThis.window; store.set({ open: false, pipeline: 'cpu' }); resetDeferred(); });
  const warnings = [];
  t.mock.method(console, 'warn', msg => warnings.push(msg));
  store.set({
    open: true, pipeline: 'gpu', renderMode: 'stable', laneColours: { mode: 'skin' },
    nowMs: 2500, durationMs: 2000, playStartMs: 0,
  });
  const uploads = [];
  let draws = 0;
  setSession({
    ...session([]),
    loadSkinElement(name) {
      uploads.push(name);
      if (name === 'throws') throw new Error('upload');
      return !name.endsWith('ranking-panel.png');
    },
    framePrepareGpu() {}, gpuSpriteCount: () => 1, gpuDraw() { draws++; },
  });
  const seq = store.get().statusSeq;
  await kickDeferredLoad({ deferred: {
    select: { invalid: '%', throws: btoa('2'), good: btoa('3') },
    results: { 'skin0/subfolder/ranking-panel.png': btoa('broken'), valid: btoa('5') },
  } });
  assert.deepEqual(uploads, ['throws', 'good', 'skin0/subfolder/ranking-panel.png', 'valid']);
  assert.equal(store.get().selectReady, true);
  assert.equal(store.get().resultsReady, true);
  assert.equal(draws, 1);
  assert.equal(store.get().statusSeq, seq + 1);
  assert.match(store.get().status, /选曲 2.*结算 1/);
  assert.deepEqual(store.get().deferredFailures, { select: 2, results: 1 });
  assert.equal(warnings.length, 3);
  assert.match(warnings[2], /ranking-panel\.png/);
  assert.doesNotMatch(warnings[2], /subfolder/);
  store.setStatus('GPU active');
  const summary = () => resourceLines(store.get(), { wasm: 0, pixels: 0, cached: 0 }).join('\n');
  assert.match(summary(), /结算 1/);
  window.I18N.locale = 'en';
  assert.match(summary(), /results 1/i);
  assert.doesNotMatch(summary(), /subfolder|ranking-panel/);
  await kickDeferredLoad({ deferred: { results: { valid: btoa('1') } } });
  assert.equal(store.get().status, 'GPU active');
  assert.doesNotMatch(summary(), /results 1/i);
});

test('a late grade decode failure joins the batch summary once and survives seeks', async t => {
  globalThis.window = { I18N: { t: (key, args) => key + JSON.stringify(args) } };
  t.after(() => { delete globalThis.window; store.set({ open: false, pipeline: 'cpu' }); resetDeferred(); });
  const warnings = [];
  t.mock.method(console, 'warn', msg => warnings.push(msg));
  const { renderNow } = await import('../../src/js/core/preview-pipeline.js');
  store.set({
    open: true, pipeline: 'gpu', renderMode: 'stable', nowMs: 2500, durationMs: 2000, playStartMs: 0,
  });
  let badge = 'skin0/ranking-x.png';
  let results = false;
  setSession({
    ...session([]),
    loadSkinElement: name => name !== 'panel',
    framePrepareGpu(ms) { results = ms >= 2000; },
    gpuSpriteCount: () => 1,
    gpuDraw() {
      if (!results) return;
      const failed = badge;
      badge = undefined;
      return failed;
    },
  });
  const seq = store.get().statusSeq;
  await kickDeferredLoad({ deferred: { results: { panel: btoa('broken'), grade: btoa('bad') } } });
  renderNow(1000);
  renderNow(2500);
  assert.equal(store.get().statusSeq, seq + 1);
  assert.deepEqual(store.get().deferredFailures, { select: 0, results: 2 });
  assert.match(store.get().status, /"results":2/);
  assert.equal(warnings.length, 2);
  assert.match(warnings[1], /ranking-x\.png/);
  assert.doesNotMatch(warnings[1], /skin0/);
  badge = 'skin0/ranking-s.png';
  renderNow(2500);
  assert.equal(store.get().deferredFailures.results, 3);
  assert.equal(store.get().resultsReady, true);
});

test('switching textures during a load replaces stale bytes for both replay and Auto', async t => {
  const calls = [];
  const invoke = async (cmd, { textureMode }) => {
    calls.push([cmd, textureMode]);
    if (textureMode === 'sd') await new Promise(resolve => setImmediate(resolve));
    return { success: true, data: { images: { note: textureMode } } };
  };
  globalThis.window = { __TAURI__: { core: { invoke } } };
  t.after(() => {
    delete globalThis.window;
    store.set({ textureChoice: 'auto' });
  });
  for (const [cmd, source] of [['preview_load_bytes', { osrPath: 'sample.osr' }], ['preview_load_chart', { chartPath: 'sample.osu' }]]) {
    store.set({ textureChoice: 'sd' });
    const loaded = loadPreviewData({}, source, []);
    await Promise.resolve();
    assert.deepEqual(calls.shift(), [cmd, 'sd']);
    store.set({ textureChoice: 'hd' });
    const { data, loadedSkin } = await loaded;
    assert.deepEqual(data.images, { note: 'hd' });
    assert.equal(loadedSkin.textureMode, 'hd');
    assert.deepEqual(calls.shift(), [cmd, 'hd']);
  }
});

test('replay and Auto discard thumbnails generated for an obsolete preview height', async t => {
  const calls = [];
  const invoke = async (cmd, { previewHeight }) => {
    calls.push(previewHeight);
    return { success: true, data: { height: previewHeight } };
  };
  globalThis.window = { __TAURI__: { core: { invoke } } };
  t.after(() => {
    delete globalThis.window;
    store.set({ previewHeight: 1080 });
  });
  for (const source of [{ osrPath: 'sample.osr' }, { chartPath: 'sample.osu' }]) {
    store.set({ previewHeight: 540 });
    const pending = loadPreviewData({}, source, []);
    await Promise.resolve();
    store.set({ previewHeight: 720 });
    const { data, loadedSkin } = await pending;
    assert.deepEqual(calls.splice(0), [540, 720]);
    assert.equal(data.height, 720);
    assert.equal(loadedSkin.activePreviewHeight, 720);
    assert.equal(store.get().activePreviewHeight, 1080);
  }
});

test('default skin changes discard stale assets and keep the live preview until replacement', async t => {
  const calls = [];
  const invoke = async (cmd, { stableSkinSource }) => {
    calls.push(stableSkinSource);
    return { success: true, data: { stable_defaults: stableSkinSource === 'auto' } };
  };
  globalThis.window = { __TAURI__: { core: { invoke } } };
  t.after(() => {
    delete globalThis.window;
    store.set({ stableSkinSource: 'auto', stableDefaults: null });
  });
  for (const source of [{ osrPath: 'sample.osr' }, { chartPath: 'sample.osu' }]) {
    store.set({ stableSkinSource: 'auto', stableDefaults: true });
    const pending = loadPreviewData({}, source, []);
    await Promise.resolve();
    store.set({ stableSkinSource: 'builtin' });
    const { loadedSkin } = await pending;
    assert.deepEqual(calls.splice(0), ['auto', 'builtin']);
    assert.equal(loadedSkin.activeStableSkinSource, 'builtin');
    assert.equal(loadedSkin.stableDefaults, false);
    assert.equal(store.get().stableDefaults, true);
  }
});
