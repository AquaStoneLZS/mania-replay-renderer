import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { APPLAUSE_AT_MS, setResultsMs } from '../../src/js/core/segments.js';
import { resetResults, scheduleCues, stopApplause } from '../../src/js/core/preview-cues.js';

// Hold the real sound cache's IPC reads until the test picks a completion order.
const reads = new Map();
const starts = [];
const flush = () => new Promise(resolve => setImmediate(resolve));
globalThis.window = { __TAURI__: { core: { invoke(cmd, { skinNames }) {
  assert.equal(cmd, 'skin_sound_read');
  const pending = Promise.withResolvers();
  reads.set(skinNames[0], pending);
  return pending.promise;
} } } };
globalThis.AudioContext = class {
  async decodeAudioData(bytes) {
    return { name: new TextDecoder().decode(bytes), duration: 2, numberOfChannels: 1, length: 96000 };
  }
  createBufferSource() {
    return { playbackRate: {}, connect() {}, stop() {},
      start(_, offset) { starts.push([this.buffer.name, offset]); } };
  }
  createGain() { return { gain: {}, connect() {} }; }
};

const onset = 6000 + APPLAUSE_AT_MS;
function tick(offset = 0) {
  store.set({ nowMs: onset + offset });
  scheduleCues(store.get().nowMs, store.get(), null);
}

async function enter(name) {
  resetResults();
  store.set({ skinStack: [name], playing: true, loop: false, playStartMs: 0, durationMs: 6000, rate: 1 });
  tick();
  await flush();
  assert.ok(reads.has(name));
}

async function finish(name, result = 'sound') {
  const pending = reads.get(name);
  if (result === 'error') pending.reject(new Error('read failed'));
  else pending.resolve({ success: true, data: { b64: result === 'sound' ? btoa(name) : null } });
  await flush();
}

test.beforeEach(() => {
  starts.length = 0;
  reads.clear();
  setResultsMs(6500, false);
});

for (const result of ['missing', 'error', 'sound']) {
  test(`an old ${result} response cannot suppress or play over a new skin's applause`, async () => {
    const old = 'old-' + result;
    const current = 'new-' + result;
    await enter(old);
    await enter(current);
    await finish(old, result);
    assert.deepEqual(starts, []);
    tick(125);
    await finish(current);
    tick(300);
    await flush();
    assert.deepEqual(starts, [[current, 0.125]]);
  });
}

test('the new skin may finish before the old read without a second start', async () => {
  await enter('slow');
  await enter('fast');
  await finish('fast');
  await finish('slow');
  tick(200);
  await flush();
  assert.deepEqual(starts, [['fast', 0]]);
});

test('after pause, a late read waits for the resumed playhead before starting', async () => {
  await enter('resume');
  stopApplause();
  store.set({ playing: false });
  resetResults();
  store.set({ playing: true, rate: 1.5 });
  await finish('resume');
  assert.deepEqual(starts, []);
  tick(375);
  tick(375);
  await flush();
  assert.deepEqual(starts, [['resume', 0.25]]);
});

test('a pending stable applause cannot start after switching to lazer results', async () => {
  await enter('mode-switch');
  setResultsMs(6500, true);
  await finish('mode-switch');
  assert.deepEqual(starts, []);
});

test('session replacement retires pending applause before any new cue is scheduled', async () => {
  globalThis.document = { getElementById: () => ({ hidden: true }) };
  const { setSession } = await import('../../src/js/core/loop.js');
  await enter('retired');
  setSession({ setBgBrightness() {} });
  await finish('retired');
  assert.deepEqual(starts, []);
});
