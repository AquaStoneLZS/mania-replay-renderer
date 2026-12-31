import { $ } from '../../core/dom.js';
import { invoke, unwrap } from '../../core/ipc.js';
import { gameVolume } from '../../core/store.js';

const STORAGE_KEY = 'osr-renderer:game-volumes';
const channels = { master: 'volume', music: 'musicVolume', effect: 'effectVolume' };

// The legacy dock and stable hit levels were preview-only or applied to
// a narrower set of sounds. Neither represents a client mix override.
function readOverrides() {
  const overrides = { stable: {}, lazer: {} };
  try {
    const saved = JSON.parse(localStorage.getItem(STORAGE_KEY));
    for (const mode of Object.keys(overrides)) {
      for (const name of Object.keys(channels)) {
        const value = saved?.[mode]?.[name];
        if (Number.isFinite(value)) overrides[mode][name] = gameVolume(value, name);
      }
    }
  } catch { /* follow both clients if storage is blocked or corrupt */ }
  return overrides;
}

export function initGameVolumes(store, trackChange) {
  store.set({ volumeOverrides: readOverrides() });
  let readId = 0;

  async function refresh() {
    const id = ++readId;
    let gameVolumes;
    try {
      gameVolumes = unwrap(await invoke('game_volumes'));
    } catch {
      gameVolumes = {};
    }
    if (id === readId) store.set({ gameVolumes });
  }

  function change(name, value) {
    const { renderMode, volumeOverrides } = store.get();
    const mix = { ...volumeOverrides[renderMode] };
    if (value === null) delete mix[name];
    else mix[name] = value;
    const next = { ...volumeOverrides, [renderMode]: mix };
    store.set({ volumeOverrides: next });
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
    } catch { /* keep the current session's mix */ }
  }

  function bind(slider, name) {
    slider.addEventListener('input', () => change(name, Number(slider.value) / 100));
  }
  bind($('volume'), 'master');
  const controls = Object.entries(channels).map(([name, field]) => {
    const id = name + '-volume';
    const slider = $(id);
    const value = $(id + '-value');
    const reset = $(id + '-reset');
    bind(slider, name);
    reset.addEventListener('click', () => {
      reset.blur();
      change(name, null);
      return trackChange(refresh());
    });
    return { name, field, slider, value, reset };
  });

  function sync(s) {
    const current = s.volumeOverrides[s.renderMode];
    for (const { name, field, slider, value, reset } of controls) {
      const percent = String(Math.round(s[field] * 100));
      if (slider.value !== percent) slider.value = percent;
      if (value.textContent !== percent + '%') {
        value.textContent = percent + '%';
        slider.setAttribute('aria-valuetext', value.textContent);
      }
      const follow = String(current?.[name] == null);
      if (reset.getAttribute('aria-pressed') !== follow) reset.setAttribute('aria-pressed', follow);
    }
  }
  return { refresh, sync };
}
