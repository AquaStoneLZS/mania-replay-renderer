import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { cueToken } from '../../src/js/core/preview-cues.js';
import { ensureAudioContext, playGameplayCue } from '../../src/js/core/preview-audio.js';
import { initStableHitsounds } from '../../src/js/features/settings/stable-hitsounds.js';

function setup(t, saved = null) {
  const elements = new Map();
  globalThis.document = { getElementById(id) {
    if (!elements.has(id)) elements.set(id, {
      addEventListener(name, fn) { this[name] = fn; },
      setAttribute(name, value) { this[name] = value; },
    });
    return elements.get(id);
  } };
  const storage = new Map([['osr-renderer:stable-hitsounds', saved]]);
  const original = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: { getItem: key => storage.get(key), setItem: (key, value) => storage.set(key, value) },
  });
  let unsubscribe;
  t.after(() => {
    unsubscribe?.();
    if (original) Object.defineProperty(globalThis, 'localStorage', original);
    else delete globalThis.localStorage;
    delete globalThis.document;
  });
  function open() {
    unsubscribe?.();
    store.set({ renderMode: 'stable', stableHitVolume: 0.35, stableBeatmapHitsounds: true });
    const sync = initStableHitsounds(store);
    sync(store.get());
    unsubscribe = store.subscribe(sync);
  }
  open();
  return { open, slider: elements.get('stable-hit-volume'), toggle: elements.get('stable-beatmap-hitsounds'),
    label: elements.get('stable-hit-volume-value'), block: elements.get('stable-hitsounds') };
}

test('stable hits start at 35 percent and prefer saved volume including full scale', t => {
  const { open, slider, label } = setup(t);
  assert.equal(store.get().stableHitVolume, 0.35);
  assert.equal(slider.value, '35');
  assert.equal(label.textContent, '35%');
  slider.value = '100';
  slider.input();
  open();
  assert.equal(store.get().stableHitVolume, 1);
  assert.equal(slider.value, '100');
  assert.equal(label.textContent, '100%');
});

test('stable hit volume is live, mute and the sample source survive reopening', t => {
  const { open, slider, toggle, label } = setup(t);
  assert.equal(label.textContent, '35%');
  assert.equal(toggle.checked, true);
  const generation = cueToken;
  slider.value = '60';
  slider.input();
  assert.equal(label.textContent, '60%');
  slider.value = '0';
  slider.input();
  assert.equal(cueToken, generation);
  toggle.checked = false;
  toggle.change();
  assert.notEqual(cueToken, generation);
  open();
  assert.equal(store.get().stableHitVolume, 0);
  assert.equal(store.get().stableBeatmapHitsounds, false);
  assert.equal(label.textContent, '0%');
  assert.equal(toggle.checked, false);
});

test('the live hit slider changes the hit bus without muting the Nightcore beat', t => {
  const { slider } = setup(t, '{"volume":0.65}');
  const buses = [];
  globalThis.AudioContext = class {
    createGain() { return { gain: {}, connect() {} }; }
    createChannelMerger() { return { connect(output) { buses.push(output.gain); } }; }
    createBufferSource() { return { playbackRate: {}, connect() {}, start() {} }; }
  };
  t.after(() => { delete globalThis.AudioContext; });
  ensureAudioContext();
  const cue = { gain: [1, 1], buffer: { numberOfChannels: 1 } };
  playGameplayCue({ ...cue, stableHit: true }, 0, 0);
  playGameplayCue(cue, 0, 0);
  assert.deepEqual(buses.map(g => g.value), [0.65, 1]);
  slider.value = '0';
  slider.input();
  assert.deepEqual(buses.map(g => g.value), [0, 1]);
});

test('lazer hides the stable controls and ignores delayed events', t => {
  const { block, slider, toggle } = setup(t);
  const generation = cueToken;
  store.set({ renderMode: 'lazer' });
  assert.equal(block.hidden, true);
  slider.value = '0';
  slider.input();
  toggle.checked = false;
  toggle.change();
  store.set({ renderMode: 'stable' });
  assert.equal(block.hidden, false);
  assert.equal(slider.value, '35');
  assert.equal(toggle.checked, true);
  assert.equal(cueToken, generation);
});

test('unreadable or invalid storage falls back to defaults and a blocked write still applies', t => {
  const { slider, toggle } = setup(t, '{');
  assert.equal(slider.value, '35');
  assert.equal(toggle.checked, true);
  localStorage.setItem = () => { throw new Error('blocked'); };
  slider.value = '40';
  slider.input();
  assert.equal(store.get().stableHitVolume, 0.4);
});
