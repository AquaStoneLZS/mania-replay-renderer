import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { exportRequest } from '../../src/js/features/export/request.js';

// Exercise the production transport. The stand-ins record WASM table reads
// and Web Audio starts, including the original sample index across a hole.
let tick, scene, decode;
const played = [];
const flush = () => new Promise(resolve => setImmediate(resolve));
globalThis.document = {
  getElementById: id => id === 'buffer-overlay' ? null : { hidden: true, addEventListener() {} },
};
let sceneHeight;
globalThis.window = { __TAURI__: { core: { invoke: async (cmd, args) => {
  assert.equal(cmd, 'lazer_play_scene');
  sceneHeight = args.previewHeight;
  return { success: true, data: await scene };
} } } };
globalThis.requestAnimationFrame = fn => {
  if (fn.name === 'tick') tick = fn;
  else queueMicrotask(fn);
  return 1;
};
globalThis.cancelAnimationFrame = () => { tick = null; };
globalThis.AudioContext = class {
  async decodeAudioData(bytes) {
    const name = new TextDecoder().decode(bytes);
    if (decode) await decode(name);
    return { name, numberOfChannels: 1, length: 4800, duration: 0.1 };
  }
  createBufferSource() {
    return { playbackRate: {}, connect() {}, stop() {}, start() { played.push(this.buffer.name); } };
  }
  createGain() { return { gain: {}, connect() {} }; }
  createChannelMerger() { return { connect() {} }; }
};

const { default: loop, setSession, applyLazerScene, lazerSceneReady, applyRenderMode, applyBgBrightness, applySkip, setScoreMode } =
  await import('../../src/js/core/loop.js');
const app = {};
loop.init(app);
const { transport } = app;
const sounds = ['missing', 'tone'];
const cues = [0, 1].map(sound => ({ sound, time: 1500, gain: [1, 1] }));
const skin = name => ({ sounds: { files: sounds }, files: { tone: btoa(name) } });
let brightness;

async function open(name = 'first', gameplay = cues, files = sounds) {
  transport.stop();
  played.length = 0;
  scene = skin(name);
  store.set({
    pipeline: 'gpu', open: true, selectReady: true, resultsReady: true, sessionKind: 'replay',
    playStartMs: 0, durationMs: 6000, nowMs: 1500, rate: 1, skipPlan: null,
    replayChartPath: 'chart', renderMode: 'lazer', scoreMode: 'v1', lazerIntroActions: [],
  });
  const reads = { gameplay: 0, ui: 0, scenes: 0 };
  setSession({
    setBgBrightness(value) { brightness = value; },
    gameplayAudio() { reads.gameplay++; return JSON.stringify({ sounds: files, cues: gameplay }); },
    uiAudio() { reads.ui++; return JSON.stringify(cues); },
    openingCues: () => '[]',
    setLazerScene() { reads.scenes++; }, restoreIntro() {}, hasLazerSelect: () => true,
    editIntro: () => '[{"row":1}]', setScoreMode() {}, setRenderMode() {}, setSkipMode() {},
    skipPlan: () => '{"clickMs":2000,"landMs":3000}',
    meta: () => ({ play_start_ms: 0, duration_ms: 6000, intro_ms: 4000 }),
    framePrepareGpu() {}, gpuSpriteCount: () => 0, gpuDraw() {}, gpuTransferTo() {}, free() {},
  });
  await flush();
  return reads;
}

async function play() {
  transport.toggle();
  await flush();
  assert.equal(store.get().playing, true, store.get().status);
  tick(1);
}

test('lazer scene assets follow the live session while a height change is pending', async t => {
  t.after(() => store.set({ activePreviewHeight: 1080, previewHeight: 1080 }));
  store.set({ activePreviewHeight: 720, previewHeight: 1440 });
  await open();
  assert.equal(sceneHeight, 720);
});

test('one gameplay and UI read across pause, seek and scrub, with fresh position filtering', async () => {
  const reads = await open();
  await play();
  assert.deepEqual(played, ['first']);
  transport.stop();
  transport.seekTo(1800);
  await play();
  assert.deepEqual(played, ['first']);
  transport.scrubStart();
  transport.scrubEnd(1500);
  await flush();
  tick(1);
  assert.deepEqual(played, ['first', 'first']);
  assert.deepEqual(reads, { gameplay: 1, ui: 1, scenes: 1 });
});

test('an intro edit changes UI cues only, a skip or new duration changes gameplay beats only', async () => {
  const reads = await open();
  await play();
  transport.stop();
  transport.seekTo(-100);
  assert.ok(transport.editIntro('next'));
  transport.seekTo(1500);
  await play();
  assert.deepEqual(reads, { gameplay: 1, ui: 2, scenes: 1 });
  transport.stop();
  applySkip();
  await play();
  transport.stop();
  store.set({ durationMs: 6200 });
  await play();
  assert.deepEqual(reads, { gameplay: 3, ui: 2, scenes: 1 });
  transport.stop();
  store.set({ rate: 1.5 });
  await play();
  assert.deepEqual(reads, { gameplay: 4, ui: 3, scenes: 1 });
});

test('score, scene and session changes invalidate tables even for identical file names', async () => {
  const reads = await open();
  await play();
  transport.stop();
  setScoreMode('v2');
  await play();
  transport.stop();
  scene = skin('other');
  await applyLazerScene();
  await play();
  assert.deepEqual(reads, { gameplay: 3, ui: 3, scenes: 2 });
  assert.deepEqual(played, ['first', 'first', 'other']);
  const next = await open('next');
  await play();
  assert.deepEqual(played, ['next']);
  assert.deepEqual(next, { gameplay: 1, ui: 1, scenes: 1 });
});

test('scene dim follows the current skin unless overridden and resets between sessions', async () => {
  await open();
  assert.equal(brightness, 1 - 0.7);
  scene = { ...skin('another'), settings: { dim_level: 0.25 } };
  await applyLazerScene();
  assert.equal(brightness, 0.75);
  const delayed = Promise.withResolvers();
  scene = delayed.promise;
  const loading = applyLazerScene();
  store.set({ lazerBgBrightness: 0 });
  applyBgBrightness();
  assert.equal(brightness, 0);
  delayed.resolve({ ...skin('late'), settings: { dim_level: 0 } });
  await loading;
  assert.equal(brightness, 0);
  store.set({ lazerBgBrightness: null });
  applyBgBrightness();
  assert.equal(brightness, 1);
  await open();
  assert.equal(brightness, 1 - 0.7);
});

test('a late scene cannot install after switching back to stable', async () => {
  const reads = await open();
  await play();
  transport.stop();
  played.length = 0;
  const delayed = Promise.withResolvers();
  scene = delayed.promise;
  const loading = applyLazerScene();
  store.set({ renderMode: 'stable', bgBrightness: 0.125 });
  applyRenderMode();
  delayed.resolve(skin('late'));
  await loading;
  assert.equal(brightness, 0.125);
  assert.equal(reads.scenes, 1);
  await play();
  transport.stop();
  await play();
  assert.deepEqual(reads, { gameplay: 2, ui: 1, scenes: 1 });
  assert.deepEqual(played, []);
});

test('mode exit drops the scene, ignores an obsolete reply and only plays the reloaded sounds', async () => {
  const reads = await open('first');
  const delayed = Promise.withResolvers();
  scene = delayed.promise;
  const stale = applyLazerScene();
  store.set({ renderMode: 'stable', scoreMode: 'v2' });
  applyRenderMode();
  assert.equal(store.get().lazerSceneRevision, 0);
  assert.equal(store.get().lazerDimLevel, null);
  scene = skin('current');
  store.set({ renderMode: 'lazer' });
  applyRenderMode();
  await flush();
  delayed.resolve(skin('late'));
  await stale;
  assert.ok(store.get().lazerSceneRevision > 0);
  assert.equal(store.get().scoreMode, 'v2');
  assert.equal(reads.scenes, 2);
  await play();
  assert.deepEqual(played, ['current']);
});

test('a failed refresh keeps its scene but a failed re-entry falls back without stale sounds', async t => {
  const reads = await open('valid');
  window.I18N = { t: (key, vars) => vars?.message ?? key };
  t.after(() => { delete window.I18N; });
  scene = Promise.reject(new Error('refresh failed'));
  await applyLazerScene();
  assert.equal(store.get().renderMode, 'lazer');
  assert.match(store.get().status, /refresh failed/);
  await play();
  transport.stop();
  store.set({ renderMode: 'stable' });
  applyRenderMode();
  scene = Promise.reject(new Error('reload failed'));
  store.set({ renderMode: 'lazer' });
  applyRenderMode();
  await flush();
  assert.equal(store.get().renderMode, 'stable');
  assert.match(store.get().status, /reload failed/);
  assert.equal(reads.scenes, 1);
  await play();
  assert.deepEqual(played, ['valid']);
});

test('UI-only samples still use the full file list when gameplay has no cues', async () => {
  const reads = await open('result', []);
  await play();
  transport.stop();
  await play();
  assert.deepEqual(played, ['result', 'result']);
  assert.deepEqual(reads, { gameplay: 1, ui: 1, scenes: 1 });
});

test('a skin change during decode replaces both queues before the first frame', async () => {
  const delayed = Promise.withResolvers();
  decode = name => name === 'old' && delayed.promise;
  const reads = await open('old');
  transport.toggle();
  await flush();
  assert.equal(store.get().playing, false);
  scene = skin('new');
  await applyLazerScene();
  await flush();
  assert.equal(store.get().playing, true, 'obsolete audio must not hold playback');
  delayed.resolve();
  decode = null;
  await flush();
  assert.equal(store.get().playing, true);
  tick(1);
  assert.deepEqual(played, ['new']);
  assert.deepEqual(reads, { gameplay: 2, ui: 2, scenes: 2 });
});

test('the latest scene releases open and playback even when an old IPC read is pending', async () => {
  const reads = await open();
  const slow = Promise.withResolvers();
  scene = slow.promise;
  const stale = applyLazerScene();
  let ready = false;
  const opening = lazerSceneReady().then(() => { ready = true; });
  transport.toggle();
  await flush();
  assert.equal(ready, false);
  assert.equal(store.get().playing, false);
  scene = skin('replacement');
  await applyLazerScene();
  await flush();
  assert.equal(ready, true);
  assert.equal(store.get().playing, true);
  slow.reject(new Error('obsolete'));
  await Promise.all([opening, stale]);
  tick(1);
  assert.equal(reads.scenes, 2);
  assert.deepEqual(played, ['replacement']);
});

test('export uses the displayed lazer stack after a failed refresh, including the client default', async t => {
  window.I18N = { t: key => key };
  t.after(() => { delete window.I18N; store.set({ lazerSkinStack: null }); });
  const stack = () => exportRequest(store.get(), [], 'out.mp4', '16:9', {}).lazerStack;
  for (const active of [null, ['first']]) {
    store.set({ lazerSkinStack: active });
    await open();
    store.set({ lazerSkinStack: ['other'] });
    scene = Promise.reject(new Error('unavailable'));
    await applyLazerScene();
    assert.deepEqual(stack(), active);
    scene = skin('recovered');
    await applyLazerScene();
    assert.deepEqual(stack(), ['other']);
  }
});

test('cancelled startup cannot read or start a replacement session after decode', async () => {
  const delayed = Promise.withResolvers();
  decode = () => delayed.promise;
  await open('old');
  transport.toggle();
  await flush();
  decode = null;
  const next = await open('new');
  delayed.resolve();
  await flush();
  assert.deepEqual(next, { gameplay: 0, ui: 0, scenes: 1 });
  assert.equal(store.get().playing, false);
  await play();
  assert.deepEqual(played, ['new']);
});

test('a cancelled live refresh cannot replace the resumed queue when its decode finishes late', async () => {
  await open();
  await play();
  const delayed = Promise.withResolvers();
  decode = () => delayed.promise;
  scene = skin('late');
  await applyLazerScene();
  transport.stop();
  decode = null;
  scene = skin('current');
  await applyLazerScene();
  await play();
  delayed.resolve();
  await flush();
  tick(2);
  assert.deepEqual(played, ['first', 'current']);
});

test('stable playback without a client asks the renderer library for skin sounds', async () => {
  const { loadPlaybackCues } = await import('../../src/js/core/preview-cues.js');
  await open();
  const previous = window.__TAURI__.core.invoke;
  const calls = [];
  window.__TAURI__.core.invoke = async (cmd, args) => {
    calls.push({ cmd, args });
    return { data: { b64: args.names.includes('tone.wav') ? btoa('library') : null } };
  };
  try {
    store.set({ osuPath: null, renderMode: 'stable', skinStack: ['local:Blue'] });
    const queue = await loadPlaybackCues(store.get());
    assert.deepEqual(calls.at(-1), { cmd: 'skin_sound_read', args: {
      osuPath: '', skinNames: ['local:Blue'], names: ['tone.wav', 'tone.mp3', 'tone.ogg'],
    } });
    assert.deepEqual(queue.gameplay.map(cue => cue.buffer.name), ['library']);
  } finally {
    window.__TAURI__.core.invoke = previous;
  }
});

test('resume at the landing retains the click tail and omits only cues inside the cut', async () => {
  const { loadPlaybackCues } = await import('../../src/js/core/preview-cues.js');
  const times = [1399, 1499, 1500, 1501, 9999, 10000, 10001];
  await open('clip', times.map(time => ({ sound: 1, time, gain: [1, 1] })));
  store.set({ nowMs: 10040, skipPlan: { clickMs: 1500, landMs: 10000 } });
  const queue = await loadPlaybackCues(store.get());
  assert.deepEqual(queue.gameplay.map(cue => cue.time), [1499, 1500, 10000, 10001]);
  assert.deepEqual(queue.opening.map(cue => cue.timeMs), [1500]);
});

test('stable hit lookup shares decoded slots, respects the live pack and keeps NC separate from map hits', async t => {
  const { loadPlaybackCues } = await import('../../src/js/core/preview-cues.js');
  const previous = window.__TAURI__.core.invoke;
  t.after(() => {
    window.__TAURI__.core.invoke = previous;
    store.set({ tempId: null, stableBeatmapHitsounds: true });
  });
  const requests = [];
  const names = ['nightcore-hat', 'hit:missing', 'hit:first', 'hit:second', 'hit:broken'];
  await open();
  store.set({ renderMode: 'stable', tempId: 'temporary', chartPath: null, replayChartPath: 'song.osu',
    skinStack: ['local:blue'], activeStableSkinSource: 'builtin', stableBeatmapHitsounds: true });
  setSession({
    gameplayAudio: () => JSON.stringify({ sounds: names, cues: names.map((_, sound) => ({ sound, time: 1500, gain: [1, 1] })) }),
    openingCues: () => '[]', gpuTransferTo() {}, setBgBrightness() {}, free() {},
  });
  window.__TAURI__.core.invoke = async (cmd, args) => {
    if (cmd === 'skin_sound_read') return { data: { b64: btoa('NC') } };
    assert.equal(cmd, 'stable_hits_read');
    requests.push(args);
    return { data: { slots: [null, null, 0, 0, 1], files: [btoa(args.beatmapHitsounds ? 'map' : 'skin'), '!!'] } };
  };
  const load = async () => (await loadPlaybackCues(store.get())).gameplay;
  const first = await load();
  assert.deepEqual(first.map(c => c.buffer.name), ['NC', 'map', 'map']);
  assert.ok(!first[0].stableHit && first[1].stableHit);
  assert.equal(first[1].buffer, first[2].buffer);
  assert.equal((await load())[1].buffer, first[1].buffer);
  assert.equal(requests.length, 1);
  assert.deepEqual(requests[0], { names, chartPath: 'song.osu', tempId: 'temporary',
    skinNames: ['local:blue'], stableSkinSource: 'builtin', beatmapHitsounds: true });
  store.set({ stableBeatmapHitsounds: false });
  assert.deepEqual((await load()).map(c => c.buffer.name), ['NC', 'skin', 'skin']);
  assert.equal(requests.length, 2);
});

test('both modes keep overlapping storyboard sounds when beatmap hits are off and skip only the cut', async t => {
  const { loadPlaybackCues } = await import('../../src/js/core/preview-cues.js');
  const previous = window.__TAURI__.core.invoke;
  t.after(() => {
    window.__TAURI__.core.invoke = previous;
    store.set({ stableBeatmapHitsounds: true });
  });
  const names = ['sample:miss.wav', 'sample:bell.wav', 'sample:layer.ogg'];
  const rows = [[0, 1400], [1, 1500], [1, 1600], [1, 3000], [2, 3000], [1, 3100]];
  for (const renderMode of ['stable', 'lazer']) {
    await open('chart', rows.map(([sound, time]) => ({ sound, time, gain: [0.7, 0.7] })), names);
    store.set({ renderMode, stableBeatmapHitsounds: false, nowMs: 3020, skipPlan: { clickMs: 1500, landMs: 3000 } });
    window.__TAURI__.core.invoke = async (cmd, args) => {
      assert.equal(cmd, 'stable_hits_read');
      assert.equal(args.beatmapHitsounds, false);
      return { data: { slots: [null, 0, 1], files: [btoa('bell'), btoa('layer')] } };
    };
    const queue = (await loadPlaybackCues(store.get())).gameplay;
    assert.deepEqual(queue.map(c => [c.time, c.buffer.name]), [[1500, 'bell'], [3000, 'bell'], [3000, 'layer'], [3100, 'bell']]);
    assert.ok(queue.every(c => c.mapSample && !c.stableHit));
    assert.equal(queue[0].buffer, queue[1].buffer);
    window.__TAURI__.core.invoke = previous;
  }
});
