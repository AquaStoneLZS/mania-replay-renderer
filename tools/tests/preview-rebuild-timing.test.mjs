import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { ensureWasm, getSession, wasmMod } from '../../src/js/core/preview-session.js';
import { loadAudio, srcClock, syncSong } from '../../src/js/core/preview-audio.js';

// Run the skin reload, transport and decoded-song reuse paths. The renderer
// records the timing it sees before its first repaint.
class Preview {
  duration = 40000;
  static newAuto() { return new Preview(); }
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
  __TAURI__: { core: { convertFileSrc: path => path, invoke: () => ({ data: { osr: '', images: {} } }) } },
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
  port = { postMessage: ({ type }) => {
    if (type === 'load') this.port.onmessage({ data: { type: 'ready', sourceRate: 1000, frames: 39300 } });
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

test('a paused skin reload restores the decoded song end and audition before repaint', async () => {
  await openReplay();
  await app.skins.reload('defaults');
  assert.equal(store.get().status, '');
  assert.deepEqual(getSession().first, [39325, 8000]);
  assert.equal(store.get().durationMs, getSession().duration);
  assert.equal(store.get().nowMs, 12000);
  assert.equal(store.get().playing, false);
});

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
