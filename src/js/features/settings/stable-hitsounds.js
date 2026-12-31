import { $ } from '../../core/dom.js';
import { refreshPlaybackCues } from '../../core/preview-cues.js';

const STORAGE_KEY = 'osr-renderer:stable-hitsounds';

export function initStableHitsounds(store) {
  const heading = $('stable-hitsounds-heading');
  const block = $('stable-hitsounds');
  const toggle = $('stable-beatmap-hitsounds');

  let saved;
  try {
    saved = JSON.parse(localStorage.getItem(STORAGE_KEY));
  } catch { /* use defaults if storage is unavailable or malformed */ }
  store.set({ stableBeatmapHitsounds: saved?.beatmap !== false });
  toggle.addEventListener('change', () => {
    if (store.get().renderMode !== 'stable') return;
    store.set({ stableBeatmapHitsounds: toggle.checked });
    void refreshPlaybackCues();
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify({ beatmap: toggle.checked }));
    } catch { /* keep the current session's choice */ }
  });

  return function sync(s) {
    const hidden = s.renderMode !== 'stable';
    if (block.hidden !== hidden) heading.hidden = block.hidden = hidden;
    if (!hidden && toggle.checked !== s.stableBeatmapHitsounds) toggle.checked = s.stableBeatmapHitsounds;
  };
}
