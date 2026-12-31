import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { chartAtPlayed, playedMs, skipLandingMs } from '../../src/js/core/segments.js';

// Run the actual timeline and transport. The three segments are 42, 100
// and 65 pixels wide, with one pixel representing 100 ms of video.
const listeners = {};
const frames = new Map();
const draws = [];
let labelWrites = 0;
const label = {
  get textContent() { return this.text; },
  set textContent(text) { this.text = text; labelWrites++; },
};
let nextId = 0;
let captured = null;
let starts = 0;
function pointer(type, clientX, pointerId = 1) {
  listeners[type]?.({ type, clientX, pointerId, button: 0 });
}
const segment = (left, width) => ({
  style: {}, getBoundingClientRect: () => ({ left, width, right: left + width }),
});
const segments = { select: segment(0, 42), chart: segment(42, 100), results: segment(142, 65) };
const bar = {
  classList: { toggle() {} },
  querySelector: selector => segments[selector.split('"')[1]],
  addEventListener(type, fn) { listeners[type] = fn; },
  setPointerCapture(id) { captured = id; },
  releasePointerCapture(id) {
    if (id !== captured) return;
    captured = null;
    pointer('lostpointercapture', 0, id);
  },
};
globalThis.document = {
  getElementById: id => id === 'stagebar' ? bar : id === 'time-label' ? label : id === 'buffer-overlay' ? null
    : { style: {}, hidden: true, addEventListener() {} },
};
globalThis.requestAnimationFrame = fn => { frames.set(nextId, fn); return nextId++; };
globalThis.cancelAnimationFrame = id => frames.delete(id);
const { default: loop, setSession } = await import('../../src/js/core/loop.js');
const { default: timeline } = await import('../../src/js/features/timeline/index.js');
const app = { store };
loop.init(app);
timeline.init(app);
store.subscribe(s => timeline.onState(s));

function replaceSession() {
  setSession({
    setBgBrightness() {},
    framePrepareGpu(ms) { draws.push(ms); }, gpuDraw() {}, gpuSpriteCount: () => 1,
    gpuTransferTo() {}, free() {}, openingCues() { starts++; return '[]'; },
    gameplayAudio: () => '{}', lazerEffectGain: () => 1,
  });
  store.set({ selectReady: true, resultsReady: true });
}

test.beforeEach(() => {
  store.set({
    pipeline: 'gpu', open: true, playing: false,
    nowMs: 0, playStartMs: 0, durationMs: 10000, skipPlan: null, rate: 1,
  });
  replaceSession();
  starts = 0;
  draws.length = 0;
});

test.afterEach(() => {
  pointer('pointercancel', 0);
  app.transport.stop();
  frames.clear();
});

test('clock-only updates leave unchanged labels alone and mixed patches still reach controls', t => {
  const notifications = [];
  t.after(store.subscribe((s, clockOnly) => notifications.push([s.nowMs, clockOnly])));
  labelWrites = 0;
  store.set({ nowMs: 100 });
  store.set({ nowMs: 799 });
  assert.equal(labelWrites, 0);
  store.set({ nowMs: 800 });
  assert.equal(labelWrites, 1);
  assert.equal(label.textContent, '0:05 / 0:20');
  store.set({ nowMs: 801, rate: 2 });
  assert.equal(label.textContent, '0:02 / 0:10');
  store.set({ rate: 1 });
  assert.deepEqual(notifications, [[100, true], [799, true], [800, true], [801, false], [801, false]]);
});

test('press is immediate, each frame uses only the latest move and release wins', async () => {
  store.set({ playing: true });
  pointer('pointerdown', 92);
  assert.equal(store.get().playing, false);
  for (let x = 91; x >= 52; x--) pointer('pointermove', x);
  assert.equal(draws.length, 1);
  assert.equal(frames.size, 1);
  const [[id, callback]] = frames;
  frames.delete(id);
  callback();
  assert.deepEqual(draws, [5000, 1000]);
  pointer('pointermove', 80);
  pointer('pointerup', 117);
  assert.deepEqual(draws, [5000, 1000, 7500]);
  assert.equal(frames.size, 0);
  assert.equal(captured, null);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(store.get().playing, true);
  assert.equal(starts, 1);
});

test('another pointer cannot move, cancel or release the active drag', () => {
  pointer('pointerdown', 67);
  for (const type of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'lostpointercapture']) {
    pointer(type, 42, 2);
  }
  assert.deepEqual(draws, [2500]);
  assert.equal(captured, 1);
  assert.equal(store.get().scrubbing, true);
  pointer('pointerup', 92);
  assert.equal(store.get().nowMs, 5000);
  assert.equal(store.get().playing, false);
});

for (const type of ['pointercancel', 'lostpointercapture']) {
  test(type + ' discards pending moves and never resumes', async () => {
    store.set({ playing: true });
    pointer('pointerdown', 117);
    pointer('pointermove', 92);
    pointer(type, 0);
    pointer('pointerup', 52);
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(store.get().nowMs, 7500);
    assert.equal(store.get().scrubbing, false);
    assert.equal(frames.size, 0);
    assert.equal(starts, 0);
  });
}

test('closing or loading a new session on the same chart invalidates the drag', () => {
  for (const change of [replaceSession, () => store.set({ open: false })]) {
    pointer('pointerdown', 67);
    pointer('pointermove', 92);
    const [stale] = frames.values();
    change();
    assert.equal(store.get().scrubbing, false);
    assert.equal(captured, null);
    assert.equal(frames.size, 0);
    pointer('pointerup', 117);
    assert.equal(store.get().nowMs, 2500);
    store.set({ open: true });
    pointer('pointerdown', 52);
    stale();
    assert.equal(store.get().nowMs, 1000);
    pointer('pointerup', 52);
  }
});

test('select, results and the exact skip boundary keep the existing seek mapping', () => {
  store.set({ durationMs: 11000, skipPlan: { clickMs: 2000, landMs: 3000 } });
  pointer('pointerdown', 21);
  pointer('pointermove', 92);
  pointer('pointerup', 152);
  pointer('pointerdown', 92);
  pointer('pointerup', 62);
  assert.deepEqual(draws, [-2100, 12000, 6000, 3000]);
  assert.equal(store.get().nowMs, 3000);
});

test('the first drag frame and release show the same landing including a zero-second click', () => {
  for (const clickMs of [0, 2000]) {
    store.set({ durationMs: 11000, skipPlan: { clickMs, landMs: clickMs + 1000 } });
    pointer('pointerdown', 42 + clickMs / 100);
    pointer('pointerup', 42 + clickMs / 100);
    assert.deepEqual(draws.splice(0), [clickMs + 1000, clickMs + 1000]);
  }
});

test('chart and played coordinates agree across the cut, including negative times', () => {
  const plan = { clickMs: -500, landMs: 2500 };
  for (const t of [-1001, -500.5, -500, -499.5, 0, 2500, 3000, 40431.333]) {
    const shown = t < -500 || t >= 2500 ? t : 2500;
    assert.equal(chartAtPlayed(playedMs(t, plan), plan), shown);
  }
  assert.equal(skipLandingMs(-501, -500, plan), 2500);
  assert.equal(skipLandingMs(-501, 3010, plan), 6010);
  assert.equal(skipLandingMs(2500, 3010, plan), null);
});

test('relative seeks and both clock labels use elapsed video seconds at the replay rate', () => {
  store.set({ durationMs: 11000, skipPlan: { clickMs: 2000, landMs: 3000 } });
  for (const rate of [1.5, 0.75, 1.25]) {
    store.set({ rate });
    const start = Math.floor(4.2 / rate);
    const end = Math.floor(20.7 / rate);
    assert.equal(label.textContent, `0:0${start} / 0:${end}`);
    app.transport.nudge(5000);
    assert.equal(store.get().nowMs, 5000 * rate + 1000);
    app.transport.nudge(-5000);
    assert.equal(store.get().nowMs, 0);
  }
});
