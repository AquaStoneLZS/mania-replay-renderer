import { $ } from '../../core/dom.js';
import { DEFAULT_STABLE_HIT_VOLUME } from '../../core/store.js';
import { applyStableHitVolume } from '../../core/preview-audio.js';
import { refreshPlaybackCues } from '../../core/preview-cues.js';

const STORAGE_KEY = 'osr-renderer:stable-hitsounds';

export function initStableHitsounds(store) {
  const heading = $('stable-hitsounds-heading');
  const block = $('stable-hitsounds');
  const slider = $('stable-hit-volume');
  const value = $('stable-hit-volume-value');
  const toggle = $('stable-beatmap-hitsounds');

  let saved;
  try {
    saved = JSON.parse(localStorage.getItem(STORAGE_KEY));
  } catch { /* use defaults if storage is unavailable or malformed */ }
  store.set({
    stableHitVolume: Number.isFinite(saved?.volume) ? Math.min(1, Math.max(0, saved.volume)) : DEFAULT_STABLE_HIT_VOLUME,
    stableBeatmapHitsounds: saved?.beatmap !== false,
  });

  function save() {
    const { stableHitVolume: volume, stableBeatmapHitsounds: beatmap } = store.get();
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify({ volume, beatmap }));
    } catch { /* keep the current session's settings */ }
  }
  slider.addEventListener('input', () => {
    if (store.get().renderMode !== 'stable') return;
    store.set({ stableHitVolume: Number(slider.value) / 100 });
    applyStableHitVolume();
    save();
  });
  toggle.addEventListener('change', () => {
    if (store.get().renderMode !== 'stable') return;
    store.set({ stableBeatmapHitsounds: toggle.checked });
    void refreshPlaybackCues();
    save();
  });

  return function sync(s) {
    const hidden = s.renderMode !== 'stable';
    if (block.hidden !== hidden) heading.hidden = block.hidden = hidden;
    if (hidden) return;
    if (toggle.checked !== s.stableBeatmapHitsounds) toggle.checked = s.stableBeatmapHitsounds;
    const percent = String(Math.round(s.stableHitVolume * 100));
    if (slider.value !== percent) slider.value = percent;
    if (value.textContent !== percent + '%') {
      value.textContent = percent + '%';
      slider.setAttribute('aria-valuetext', value.textContent);
    }
  };
}
