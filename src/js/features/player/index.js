// Player dock: play/pause, ±5s, volume slider + mute, loop toggle.
// Scrub handlers live in features/timeline, transport and looping in
// core/loop.js, and gain control in core/preview-audio.js.
//
// Volume persistence goes to localStorage — the backend Config struct
// (src-tauri/src/shell/config_store.rs) has no volume field, and values
// slipped into config_save would be dropped on deserialize.

import { $ } from '../../core/dom.js';

const ICON_PLAY = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="6 3 20 12 6 21 6 3"/></svg>';
const ICON_PAUSE = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="9" x2="9" y1="4" y2="20"/><line x1="15" x2="15" y1="4" y2="20"/></svg>';
const ICON_SOUND = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/></svg>';
const ICON_MUTED = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/></svg>';

const LS_VOLUME = 'osr-renderer:volume';
const LS_MUTED = 'osr-renderer:muted';

let ctx = null;
let playBtn = null;
let seekBackBtn = null;
let seekFwdBtn = null;
let muteBtn = null;
let volumeSlider = null;
let loopBtn = null;
let transportBtns = null;
let lastPlaying = null;
let lastOpen = null;
let lastLocale = null;
let lastMuted = null;
let lastVolume = null;
let lastLoop = null;

function refreshStaticTooltips() {
  seekBackBtn.title = window.I18N.t('dock.back5');
  seekFwdBtn.title = window.I18N.t('dock.fwd5');
  volumeSlider.title = window.I18N.t('dock.volume');
  loopBtn.title = window.I18N.t('dock.loop');
  // The mute label is state-dependent (also refreshed by onState).
  muteBtn.title = window.I18N.t(ctx.store.get().muted ? 'dock.unmute' : 'dock.mute');
}

// Clicked dock buttons release focus: otherwise Space/Enter would re-trigger
// the last-clicked button instead of the spec's "Space = play/pause".
function onClick(btn, handler) {
  btn.addEventListener('click', (e) => {
    handler(e);
    btn.blur();
  });
}

export default {
  id: 'player',
  init(ctxRef) {
    ctx = ctxRef;
    playBtn = $('play-btn');
    seekBackBtn = $('seek-back-btn');
    seekFwdBtn = $('seek-fwd-btn');
    muteBtn = $('mute-btn');
    volumeSlider = $('volume');
    loopBtn = $('loop-btn');
    transportBtns = [playBtn, seekBackBtn, seekFwdBtn, muteBtn, volumeSlider, loopBtn];
    onClick(playBtn, () => ctx.transport.toggle());
    onClick(seekBackBtn, () => ctx.transport.nudge(-5000));
    onClick(seekFwdBtn, () => ctx.transport.nudge(5000));
    onClick(muteBtn, () => ctx.store.set({ muted: !ctx.store.get().muted }));
    onClick(loopBtn, () => ctx.store.set({ loop: !ctx.store.get().loop }));
    volumeSlider.addEventListener('input', () => {
      ctx.store.set({ volume: Number(volumeSlider.value) / 100 });
    });
    // Restore the persisted volume/mute before the first onState pass.
    let rawVol, rawMuted;
    try {
      rawVol = localStorage.getItem(LS_VOLUME);
      rawMuted = localStorage.getItem(LS_MUTED);
    } catch {
      return; // Keep the store defaults if WebView storage is blocked.
    }
    const vol = rawVol === null ? NaN : Number(rawVol);
    ctx.store.set({
      volume: Number.isFinite(vol) ? Math.min(1, Math.max(0, vol)) : 1.0,
      muted: rawMuted === '1',
    });
  },
  onState(s) {
    // The dock region-reveals even without a session
    // (docs/dev/frontend.md §6) —
    // only the transport controls disable; ⚙ stays usable.
    if (s.open !== lastOpen) {
      lastOpen = s.open;
      for (const btn of transportBtns) btn.disabled = !s.open;
    }
    if (s.playing !== lastPlaying || s.locale !== lastLocale) {
      const localeChanged = s.locale !== lastLocale;
      lastPlaying = s.playing;
      lastLocale = s.locale;
      playBtn.innerHTML = s.playing ? ICON_PAUSE : ICON_PLAY;
      const label = window.I18N.t(s.playing ? 'timeline.pause' : 'timeline.play');
      playBtn.title = label;
      playBtn.setAttribute('aria-label', label);
      if (localeChanged) refreshStaticTooltips();
    }
    if (s.muted !== lastMuted || s.volume !== lastVolume) {
      const wasMuted = lastMuted;
      lastMuted = s.muted;
      lastVolume = s.volume;
      volumeSlider.value = Math.round(s.volume * 100);
      ctx.audio.applyVolume();
      try {
        localStorage.setItem(LS_VOLUME, String(s.volume));
        localStorage.setItem(LS_MUTED, s.muted ? '1' : '0');
      } catch {
        // Volume and mute still apply for this session.
      }
      if (s.muted !== wasMuted) {
        muteBtn.innerHTML = s.muted ? ICON_MUTED : ICON_SOUND;
        muteBtn.title = window.I18N.t(s.muted ? 'dock.unmute' : 'dock.mute');
        muteBtn.setAttribute('aria-pressed', String(s.muted));
      }
    }
    if (s.loop !== lastLoop) {
      lastLoop = s.loop;
      loopBtn.classList.toggle('is-active', s.loop);
      loopBtn.setAttribute('aria-pressed', String(s.loop));
    }
  },
};
