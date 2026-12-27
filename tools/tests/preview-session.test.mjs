import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { loadPreviewData } from '../../src/js/core/preview-session.js';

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
  setSession(next, 18.5);
  assert.equal(getSession(), next);
  assert.equal(store.get().scrubbing, false);
  assert.equal(store.get().lazerDimLevel, null);
  assert.deepEqual(log, [
    ['scroll', 18.5], ['transfer', next], ['brightness', 1 - 0.7], ['colours', laneColours], ['free'],
  ]);
  log.length = 0;
  setSession(next);
  assert.deepEqual(log, []);
});

test('a delayed skin upload cannot mutate a replacement session or mark it ready', async t => {
  const uploads = [];
  const timers = [];
  t.mock.method(globalThis, 'setTimeout', callback => timers.push(callback));
  store.set({ pipeline: 'cpu', renderMode: 'stable', laneColours: { mode: 'skin' } });
  setSession(session(uploads));
  kickDeferredLoad({ deferred: {
    select: { first: btoa('1'), stale: btoa('2') },
    results: { stale: btoa('3') },
  } });
  assert.equal(timers.length, 1);
  setSession(session(uploads));
  resetDeferred();
  timers.shift()();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(uploads.filter(([key]) => key === 'skin'), [['skin', 'first']]);
  assert.equal(timers.length, 0);
  assert.equal(store.get().selectReady, false);
  assert.equal(store.get().resultsReady, false);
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
