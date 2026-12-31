import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { cueToken } from '../../src/js/core/preview-cues.js';
import player from '../../src/js/features/player/index.js';
import { initStableHitsounds } from '../../src/js/features/settings/stable-hitsounds.js';
import { initGameVolumes } from '../../src/js/features/settings/game-volumes.js';

const levels = () => {
  const { volume, musicVolume, effectVolume } = store.get();
  return [volume, musicVolume, effectVolume];
};
const defaults = {
  stable: { master: 0.75, music: 0.92, effect: 0.31 },
  lazer: { master: 0.18, music: 0.43, effect: 0.64 },
};

function setup(t, read = async () => defaults) {
  const nodes = new Map();
  const get = id => {
    if (!nodes.has(id)) nodes.set(id, {
      addEventListener(event, fn) { this[event] = fn; },
      setAttribute(key, value) { this[key] = value; },
      getAttribute(key) { return this[key]; },
      classList: { toggle() {} },
      blur() {},
    });
    return nodes.get(id);
  };
  globalThis.document = { getElementById: get };
  globalThis.window = { I18N: { t: key => key }, __TAURI__: { core: {
    invoke: async cmd => {
      assert.equal(cmd, 'game_volumes');
      return { data: await read() };
    },
  } } };
  const storage = new Map([
    ['osr-renderer:volume', '1'], ['osr-renderer:muted', '1'],
    ['osr-renderer:stable-hitsounds', '{"volume":0.99,"beatmap":false}'],
  ]);
  const original = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: { getItem: key => storage.get(key) ?? null, setItem: (key, value) => storage.set(key, value) },
  });
  let unsubscribe;
  const changes = [];
  t.after(() => {
    unsubscribe?.();
    if (original) Object.defineProperty(globalThis, 'localStorage', original);
    else delete globalThis.localStorage;
    delete globalThis.document;
    delete globalThis.window;
  });
  function open() {
    unsubscribe?.();
    nodes.clear();
    store.set({ renderMode: 'stable', gameVolumes: {}, volumeOverrides: {}, muted: false });
    player.init({ store, audio: { applyVolume: () => changes.push(levels()) } });
    const hitsounds = initStableHitsounds(store);
    const volumes = initGameVolumes(store, task => task);
    const sync = state => {
      player.onState(state);
      hitsounds(state);
      volumes.sync(state);
    };
    sync(store.get());
    unsubscribe = store.subscribe(sync);
    return volumes;
  }
  function slide(id, percent) {
    const slider = get(id);
    slider.value = String(percent);
    slider.input();
  }
  return { open, get, slide, changes, storage };
}

test('legacy dock, mute and hitsound values do not override the first client mix', async t => {
  const { open, get } = setup(t);
  const volumes = open();
  assert.deepEqual(levels(), [0.5, 1, 0.25]);
  assert.equal(store.get().muted, false);
  await volumes.refresh();
  assert.deepEqual(levels(), [0.75, 0.92, 0.31]);
  assert.equal(get('master-volume-value').textContent, '75%');
  assert.equal(get('stable-beatmap-hitsounds').checked, false);
  store.set({ renderMode: 'lazer' });
  assert.deepEqual(levels(), [0.18, 0.43, 0.64]);
  assert.equal(get('stable-hitsounds').hidden, true);
  const token = cueToken;
  get('stable-beatmap-hitsounds').checked = true;
  get('stable-beatmap-hitsounds').change();
  assert.equal(cueToken, token);
  store.set({ renderMode: 'stable' });
  assert.equal(get('stable-beatmap-hitsounds').checked, false);
  get('stable-beatmap-hitsounds').checked = true;
  get('stable-beatmap-hitsounds').change();
  assert.notEqual(cueToken, token);
  open();
  assert.equal(get('stable-beatmap-hitsounds').checked, true);
});

test('dock and settings share master, overrides persist per client and each reset follows its channel', async t => {
  const { open, get, slide, changes } = setup(t);
  await open().refresh();
  const token = cueToken;
  slide('volume', 0);
  assert.equal(get('master-volume-value').textContent, '0%');
  slide('master-volume', 100);
  assert.equal(Number(get('volume').value), 100);
  slide('music-volume', 34);
  slide('effect-volume', 0);
  assert.deepEqual(changes.at(-1), [1, 0.34, 0]);
  assert.equal(cueToken, token);
  assert.equal(get('effect-volume-reset')['aria-pressed'], 'false');
  get('mute-btn').click();
  assert.equal(store.get().muted, true);
  store.set({ renderMode: 'lazer' });
  assert.deepEqual(levels(), [0.18, 0.43, 0.64]);
  slide('effect-volume', 79);
  await open().refresh();
  assert.equal(store.get().muted, false);
  assert.deepEqual(levels(), [1, 0.34, 0]);
  await get('music-volume-reset').click();
  assert.deepEqual(levels(), [1, 0.92, 0]);
  assert.equal(get('music-volume-reset')['aria-pressed'], 'true');
  await open().refresh();
  assert.deepEqual(levels(), [1, 0.92, 0]);
  store.set({ renderMode: 'lazer' });
  assert.deepEqual(levels(), [0.18, 0.43, 0.79]);
});

test('stale client reads cannot replace new folder settings or a manual adjustment', async t => {
  const first = Promise.withResolvers();
  let reads = 0;
  const { open, slide } = setup(t, () => ++reads === 1 ? first.promise : defaults);
  const volumes = open();
  const old = volumes.refresh();
  const current = volumes.refresh();
  slide('effect-volume', 45);
  await current;
  first.resolve({ stable: { master: 0.03, music: 0.25, effect: 0 } });
  await old;
  assert.deepEqual(levels(), [0.75, 0.92, 0.45]);
});

test('invalid or blocked storage and missing clients retain usable volume controls', async t => {
  const { open, slide, storage } = setup(t, () => { throw new Error('missing'); });
  storage.set('osr-renderer:game-volumes', '{');
  await open().refresh();
  assert.deepEqual(levels(), [0.5, 1, 0.25]);
  localStorage.setItem = () => { throw new Error('blocked'); };
  slide('effect-volume', 40);
  assert.deepEqual(levels(), [0.5, 1, 0.4]);
});
