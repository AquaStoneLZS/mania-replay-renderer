import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { createAutoPreview, ensureWasm, getSession, wasmMod } from '../../src/js/core/preview-session.js';
import { audioCtx, clockChartMs, loadAudio, srcClock, syncSong } from '../../src/js/core/preview-audio.js';
import { installPlaybackCues, scheduleCues } from '../../src/js/core/preview-cues.js';
import { exportRequest } from '../../src/js/features/export/request.js';

// Run the skin reload, transport and decoded-song reuse paths. The renderer
// records the timing it sees before its first repaint.
class Preview {
  duration = 40000;
  static newAuto(chart, names, bytes, deferred, rate, dateText) {
    const preview = new Preview();
    preview.dateText = dateText;
    return preview;
  }
  setSongselect() {}
  applySettings() {}
  setBgBrightness() {}
  setSongMs(end) {
    this.duration = Math.min(end, this.duration);
    return this.duration;
  }
  setAuditionMs(start) { this.audition = start; }
  setRenderMode() { this.lazer = false; this.duration = 40000; }
  setLazerScene() { this.lazer = true; this.duration = 42500; }
  hasLazerSelect() { return this.lazer; }
  uiAudio() { return '[]'; }
  restoreIntro() {}
  openingCues() { return '[]'; }
  gameplayAudio() { return '{}'; }
  lazerEffectGain() { return 1; }
  musicFrequency() { return 1; }
  setScrollPlaybackRate(rate) { this.scrollRate = rate; }
  meta() {
    return {
      duration_ms: this.duration, play_start_ms: -200, scroll_setting: 28,
      intro_ms: this.lazer ? 5700 : 4200, outro_ms: this.lazer ? 9750 : 6500, lazer_results: !!this.lazer,
    };
  }
  framePrepare() { this.first ??= [this.duration, this.audition]; }
  frameWidth() { return 1; }
  frameHeight() { return 1; }
  framePtr() { return 4; }
  frameLen() { return 4; }
  free() {}
}
globalThis.Preview = Preview;
const hooks = registerHooks({
  resolve(name, context, next) {
    if (name !== '/wasm/preview.js') return next(name, context);
    return { shortCircuit: true, url: 'data:text/javascript,' + encodeURIComponent(`
      export default () => ({ memory: { buffer: new ArrayBuffer(8) } });
      export const WasmPreview = globalThis.Preview;
      export const cachedContentKeys = () => [];
      export const musicStartMs = (global, local, rate) => global * rate - local;
      export const auditionPlan = (ms, song, intro, rate) => JSON.stringify({
        sourceMs: ms, rate: rate ?? 1, lazer: !!rate, fadeInMs: 500, fadeOutAtMs: intro - 500, endMs: intro,
      });
    `) };
  },
});
globalThis.fetch = async () => ({ ok: true, arrayBuffer: () => Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0) });
await ensureWasm();
hooks.deregister();
delete globalThis.Preview;

function element() {
  return {
    hidden: true, value: '', style: {}, classList: { add() {}, remove() {} },
    addEventListener() {}, setAttribute() {}, replaceChildren() {}, append() {},
    getContext() { return { canvas: this, putImageData() {} }; },
  };
}
globalThis.document = {
  getElementById: id => id === 'buffer-overlay' ? null : element(),
  createElement: element, addEventListener() {},
};
globalThis.ImageData = class {};
globalThis.requestAnimationFrame = () => 1;
globalThis.cancelAnimationFrame = () => {};
globalThis.window = {
  I18N: { t: key => key }, matchMedia: () => ({ matches: true }), clearTimeout, setTimeout: () => 1,
  __TAURI__: { core: { convertFileSrc: path => path, invoke: () => ({ data: { osr: '', images: {}, songselect: {} } }) } },
};
globalThis.AudioContext = class {
  currentTime = 0;
  sampleRate = 48000;
  audioWorklet = { addModule: async () => {} };
  createGain() {
    const gain = { cancelScheduledValues() {}, setValueAtTime() {}, linearRampToValueAtTime() {} };
    return { gain, connect() {} };
  }
  createBiquadFilter() { return { Q: {}, frequency: { cancelScheduledValues() {}, setValueAtTime() {} }, connect() {} }; }
};
globalThis.AudioWorkletNode = class {
  connect() {}
  disconnect() {}
  port = { postMessage: (data) => {
    const { type } = data;
    if (type === 'load') this.port.onmessage({ data: { type: 'ready', sourceRate: 1000, frames: 39300 } });
    if (type === 'start') starts.push(data);
  } };
};

const { default: loop, setSession, applyRenderMode } = await import('../../src/js/core/loop.js');
const { default: skins } = await import('../../src/js/features/skins/index.js');
const app = { store };
loop.init(app);
skins.init(app);

async function openReplay() {
  store.set({
    open: true, playing: false, osrPath: 'r.osr', chartPath: null, audioPath: 'track', nowMs: 12000,
    renderMode: 'stable', sessionKind: 'replay', status: '',
    rate: 1.5, globalOffsetOverride: 20, localOffsetOverride: 5, previewTimeMs: 8000,
  });
  setSession(new wasmMod.WasmPreview());
  await loadAudio(() => true);
  assert.equal(store.get().durationMs, 39325);
}

test('worklet registration can fail before the song read finishes and retry cleanly', async t => {
  // Isolate the one-time registration from the other playback tests.
  const audio = await import('../../src/js/core/preview-audio.js?registration');
  const worklet = audio.ensureAudioContext().audioWorklet;
  const register = t.mock.method(worklet, 'addModule');
  register.mock.mockImplementationOnce(async () => {
    throw new Error('registration failed');
  });
  t.mock.method(globalThis, 'fetch', async () => ({
    ok: true, arrayBuffer: () => new Promise(resolve => setImmediate(() => resolve(new ArrayBuffer(8)))),
  }));
  const connect = t.mock.method(AudioWorkletNode.prototype, 'connect');
  store.set({ audioPath: 'slow', audioReady: false, status: '' });
  setSession(new Preview());
  await audio.loadAudio(() => true);
  assert.equal(store.get().audioReady, false);
  assert.equal(store.get().status, 'error.songAudio');
  assert.equal(connect.mock.callCount(), 0);
  await audio.loadAudio(() => true);
  assert.equal(store.get().audioReady, true);
  assert.equal(register.mock.callCount(), 2);
  assert.equal(connect.mock.callCount(), 1);
});

test('a failed audition setup cannot reuse or dispose the retired song twice', async t => {
  syncSong(null);
  store.set({ audioPath: 'retry', audioReady: false, status: '' });
  const session = new Preview();
  setSession(session);
  const connected = [], disconnected = [];
  t.mock.method(AudioWorkletNode.prototype, 'connect', function () { connected.push(this); });
  t.mock.method(AudioWorkletNode.prototype, 'disconnect', function () { disconnected.push(this); });
  t.mock.method(session, 'setAuditionMs', () => { throw new Error('bad audition'); }, { times: 1 });
  await loadAudio(() => true);
  assert.equal(store.get().audioReady, false);
  assert.equal(connected.length, 1);
  assert.deepEqual(disconnected, [connected[0]]);
  await loadAudio(() => true);
  assert.equal(store.get().audioReady, true);
  assert.equal(connected.length, 2);
  assert.notEqual(connected[1], connected[0]);
  syncSong(null);
  assert.deepEqual(disconnected, connected);
});

test('a paused skin reload restores the decoded song end and audition before repaint', async () => {
  await openReplay();
  await app.skins.reload('defaults');
  assert.equal(store.get().status, '');
  assert.deepEqual(getSession().first, [39325, 8000]);
  assert.equal(store.get().durationMs, getSession().duration);
  assert.equal(store.get().nowMs, 12000);
  assert.equal(store.get().playing, false);
});

for (const duringRead of [false, true]) {
  const stage = duringRead ? 'skin read' : 'config save';
  test('a newer quick pick during ' + stage + ' constructs only the final session', async t => {
    await openReplay();
    const original = window.__TAURI__.core.invoke;
    const loaded = [], saved = [];
    const configure = t.mock.method(Preview.prototype, 'setSongselect');
    const first = 'first-' + stage, last = 'last-' + stage;
    t.mock.method(window.__TAURI__.core, 'invoke', (cmd, args) => {
      if (cmd === 'config_save') saved.push(args.patch.skin_stack);
      if (cmd === 'preview_load_bytes') {
        loaded.push(args.skinNames);
        if (duringRead && loaded.length === 1) app.skins.useStableSkin(last);
      }
      return original(cmd, args);
    });
    app.skins.useStableSkin(first);
    if (!duringRead) app.skins.useStableSkin(last);
    await app.skins.settled();
    assert.deepEqual(saved, [[first], [last]]);
    assert.deepEqual(loaded, duringRead ? [[first], [last]] : [[last]]);
    assert.equal(configure.mock.callCount(), 1);
    assert.deepEqual(store.get().skinStack, [last]);
    assert.equal(store.get().nowMs, 12000);
    assert.equal(store.get().status, '');
  });
}

test('a failed rebuild releases the candidate and keeps the old session usable', async t => {
  await openReplay();
  const old = getSession();
  const freed = [];
  t.mock.method(Preview.prototype, 'free', function () { freed.push(this); });
  const meta = Preview.prototype.meta;
  t.mock.method(Preview.prototype, 'meta', function () {
    if (this !== old) return { ...meta.call(this), skip_plan: '{' };
    return meta.call(this);
  });
  await app.skins.reload('defaults');
  assert.ok(store.get().status);
  assert.equal(getSession(), old);
  assert.equal(freed.length, 1);
  assert.notEqual(freed[0], old);
  app.transport.render(store.get().nowMs);
  assert.deepEqual(old.first, [39325, 8000]);
});

test('live skin reload keeps the running song clock and scroll rate', async t => {
  await openReplay();
  t.after(() => app.transport.stop());
  app.transport.toggle();
  await new Promise(resolve => setImmediate(resolve));
  const clock = srcClock;
  assert.ok(clock, store.get().status);
  await app.skins.reload('defaults');
  assert.equal(store.get().status, '');
  assert.equal(srcClock, clock);
  assert.equal(store.get().playing, true);
  assert.equal(store.get().nowMs, 12000);
  assert.equal(getSession().scrollRate, 1.5);
  assert.deepEqual(getSession().first, [39325, 8000]);
});

test('new stable folder offsets rebase the live song while preserving a manual override', async t => {
  await openReplay();
  t.after(() => app.transport.stop());
  store.set({ osuLocalOffsetMs: 5, localOffsetOverride: null });
  app.transport.toggle();
  await new Promise(resolve => setImmediate(resolve));
  const original = window.__TAURI__.core.invoke;
  let offset = 70;
  t.mock.method(window.__TAURI__.core, 'invoke', (cmd, args) => {
    const result = original(cmd, args);
    if (cmd === 'preview_load_bytes') result.data.local_offset_ms = offset;
    return result;
  });
  await app.skins.reload('defaults');
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(store.get().osuLocalOffsetMs, 70);
  assert.equal(store.get().durationMs, 39260);
  assert.equal(getSession().first[0], 39260);
  assert.equal(srcClock.musicStartMs, -40);
  assert.equal(store.get().nowMs, 12000);
  const clock = srcClock;
  store.set({ localOffsetOverride: 70 });
  offset = null;
  await app.skins.reload('defaults');
  assert.equal(store.get().osuLocalOffsetMs, null);
  assert.equal(srcClock, clock);
  assert.equal(getSession().duration, 39260);
});

test('a fresh open does not inherit decoded song timing before new metadata is published', async () => {
  await openReplay();
  const next = new wasmMod.WasmPreview();
  setSession(next);
  assert.equal(next.duration, 40000);
  assert.equal(next.audition, undefined);
});

test('silent Auto uses rebuilt timing without inheriting audio from another session', async () => {
  syncSong(null);
  store.set({
    open: true, chartPath: 'map.osu', audioPath: null, audioReady: false, nowMs: 8500, durationMs: 39500,
    sessionKind: 'auto', renderMode: 'stable', status: '',
  });
  await app.skins.reload('defaults');
  assert.equal(store.get().status, '');
  assert.deepEqual(getSession().first, [40000, undefined]);
  assert.equal(store.get().durationMs, 40000);
  assert.equal(store.get().playStartMs, -200);
  assert.equal(store.get().nowMs, 8500);
});

test('Auto rebuild across a minute boundary keeps the play date used by export', async t => {
  syncSong(null);
  const opened = '12:59', later = '13:00';
  const data = { chart: 'map', images: {}, songselect: {}, date_text: opened };
  const first = createAutoPreview(data, 1.25);
  assert.equal(first.dateText, opened);
  setSession(first, {
    open: true, sessionKind: 'auto', chartPath: 'map.osu', rate: 1.25, dateText: opened,
    audioPath: null, audioReady: false, renderMode: 'stable', osuLocalOffsetMs: 17, localOffsetOverride: null,
  });
  t.mock.method(window.__TAURI__.core, 'invoke', () => ({
    data: { ...data, date_text: later, local_offset_ms: 42 },
  }));
  await app.skins.reload('defaults');
  assert.notEqual(getSession(), first);
  const state = store.get();
  const request = exportRequest(state, [], 'out.mp4', state.aspectRatio, {});
  assert.equal(request.source.dateText, opened);
  assert.equal(getSession().dateText, request.source.dateText);
  assert.equal(request.playback.localOffsetMs, 17);
  assert.equal(createAutoPreview({ ...data, chart: 'other', date_text: later }, 1).dateText, later);
});

test('lazer scene timing wins over the stable play window after a reload', async () => {
  await openReplay();
  store.set({ replayChartPath: 'map.osu', renderMode: 'lazer', nowMs: 17000, durationMs: 42500 });
  const durations = new Set();
  const unsubscribe = store.subscribe(s => durations.add(s.durationMs));
  try { await app.skins.reload('defaults'); }
  finally { unsubscribe(); }
  assert.equal(store.get().status, '');
  assert.deepEqual([...durations], [42500]);
  assert.equal(getSession().duration, 42500);
  assert.equal(store.get().durationMs, 42500);
  assert.equal(store.get().nowMs, 17000);
});

test('switching modes during audition starts the new plan and clamps to the shorter intro', async t => {
  await openReplay();
  t.after(() => app.transport.stop());
  store.set({ replayChartPath: 'map.osu', nowMs: -1500, playStartMs: -200 });
  applyRenderMode();
  app.transport.toggle();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(srcClock.intro.plan.lazer, false);
  store.set({ renderMode: 'lazer' });
  applyRenderMode();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(srcClock.intro.plan.lazer, true);
  assert.equal(srcClock.rate, 1.5);
  assert.equal(store.get().nowMs, -1500);
  app.transport.stop();
  app.transport.seekTo(-5700);
  store.set({ renderMode: 'stable' });
  applyRenderMode();
  assert.equal(store.get().nowMs, -4400);
  assert.equal(store.get().playing, false);
});

const starts = [];
test('the song jumps once on the audio clock, preserving the offset and both edge cues', async t => {
  await openReplay();
  const plan = { clickMs: 1600, landMs: 6100 };
  store.set({ playStartMs: 0, nowMs: 1450, skipPlan: plan });
  t.after(() => {
    app.transport.stop();
    audioCtx.currentTime = 0;
    store.set({ skipPlan: null });
  });
  app.transport.toggle();
  await new Promise(resolve => setImmediate(resolve));
  const start = starts.at(-1);
  assert.equal(start.source, 1425);
  assert.equal(start.jump.source, 6075);
  assert.equal(start.jump.afterFrames, 4800);
  const anchor = srcClock.ctxT0;
  const scheduled = [];
  audioCtx.createBufferSource = () => ({
    playbackRate: {}, connect() {}, stop() {},
    start(when, offset) { scheduled.push([this.buffer.time, when, offset]); },
  });
  audioCtx.createChannelMerger = () => ({ connect() {} });
  installPlaybackCues({
    opening: [],
    gameplay: [1600, 1610, 6100, 6175].map(time => ({
      time, gain: [1, 1], buffer: { numberOfChannels: 1, time, duration: 1 },
    })),
  });
  scheduleCues(1450, store.get(), plan);
  assert.deepEqual(scheduled.map(row => row[0]), [1600, 6100, 6175]);
  assert.equal(scheduled[0][1], scheduled[1][1]);
  assert.ok(Math.abs(scheduled[0][1] - anchor - 0.1) < 1e-8);
  audioCtx.currentTime = anchor + 0.12;
  assert.equal(clockChartMs(), 6130);
  app.transport.stop();
  assert.equal(store.get().nowMs, 6130);
  app.transport.toggle();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(starts.at(-1).source, 6105);
  assert.ok(!starts.at(-1).jump);
});

test('a music start inside the cut waits until the click then starts at the landing sample', async t => {
  await openReplay();
  t.after(() => {
    app.transport.stop();
    audioCtx.currentTime = 0;
    store.set({ skipPlan: null });
  });
  store.set({ playStartMs: -200, nowMs: -200, skipPlan: { clickMs: -50, landMs: 200 } });
  app.transport.toggle();
  await new Promise(resolve => setImmediate(resolve));
  const start = starts.at(-1);
  assert.equal(start.source, 175);
  assert.ok(!start.jump);
  assert.equal(clockChartMs(), -200);
  audioCtx.currentTime = srcClock.ctxT0;
  assert.equal(clockChartMs(), 200);
});
