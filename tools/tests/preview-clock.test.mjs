import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';

// Run the production transport with clock samples and a recording GPU sink.
globalThis.document = {
  getElementById: id => id === 'buffer-overlay' ? null : { hidden: true, addEventListener() {} },
};
const { default: loop, setSession } = await import('../../src/js/core/loop.js');
const app = {};
loop.init(app);
const { transport } = app;
let submitted;
function open() {
  store.set({
    pipeline: 'gpu', open: true, playing: true,
    playStartMs: -1000, durationMs: 100000, skipPlan: null,
  });
  setSession({
    setBgBrightness() {},
    framePrepareGpu(ms) { submitted = ms; },
    gpuSpriteCount() { return 1; },
    gpuDraw() {}, gpuTransferTo() {}, free() {},
  });
  store.set({ selectReady: true, resultsReady: true });
}

function frame(nowMs) {
  store.set({ nowMs });
  transport.render(nowMs);
  return submitted;
}

test('repeated clock samples may shrink the lead without rewinding judgement', () => {
  open();
  const first = frame(10000);
  const next = frame(10010);
  assert.ok(first > 10000 && next > first);
  assert.equal(frame(10010), next);
  assert.equal(frame(10010), next);
  assert.ok(frame(10060) > next);
  assert.equal(store.get().nowMs, 10060);
});

test('scrubbing, seeking and restarting can still go backwards', () => {
  open();
  frame(90000);
  transport.scrubStart();
  transport.scrubMove(10000);
  assert.equal(submitted, 10000);
  transport.scrubEnd(5000, false);
  assert.equal(submitted, 5000);
  store.set({ skipPlan: { clickMs: 1000, landMs: 2000 } });
  transport.seekTo(1500);
  assert.equal(submitted, 2000);
  store.set({ playing: true });
  assert.ok(frame(2000) < 5000);
});

test('scene boundaries and new sessions cannot inherit a later gameplay frame', () => {
  open();
  assert.equal(frame(99999.5), 99999.5);
  assert.equal(frame(99999), 99999.5);
  assert.equal(frame(100000), 100000);
  assert.equal(frame(-1500), -1500);
  assert.ok(frame(-1000) < 0);
  frame(90000);
  open();
  assert.ok(frame(0) < 1000);
});

test('a presentation lead crosses the cut without rendering discarded content', () => {
  open();
  store.set({ skipPlan: { clickMs: 1000, landMs: 15000 } });
  const predicted = frame(999.9);
  assert.ok(predicted >= 15000 && predicted < 15200);
  assert.equal(frame(999.5), predicted);
  assert.ok(frame(15010) >= predicted);
  transport.scrubStart();
  transport.scrubMove(999.5);
  assert.equal(submitted, 999.5);
  transport.scrubEnd(1000, false);
  assert.equal(submitted, 15000);
});
