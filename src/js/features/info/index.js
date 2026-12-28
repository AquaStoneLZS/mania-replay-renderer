// Beatmap info panel (docs/dev/frontend.md §4): the read-only
// top-left wedge — source line, title, artist, keys / difficulty / BPM and
// the mod tags (§1.4). Also owns the scroll-speed field of the replay panel
// and the #status message toast (store.status, see showStatus).

import { $, el } from '../../core/dom.js';
import { logLine } from '../../core/log.js';
import { applyScrollSetting } from '../../core/loop.js';
import { formatScrollSetting } from '../../core/store.js';

// Mod type per acronym, for the tag colour. Types follow lazer 源码
// osu.Game.Rulesets.Mania/Mods/ (`Type`; table ported in
// src-tauri/src/lazer_play/replay_overlay.rs). The acronyms come from
// Replay::display_mods: lazer's score info when present, else the .osr mod
// bits with stable's co-op reported as DS. So CO is lazer's Cover (increase)
// and DS is Dual Stages (conversion); V2 (mask) / SV2 (lazer) are Score V2.
export const MOD_TYPES = { // also colours the recent list's mod tags (features/recent)
  EZ: 'reduction', NF: 'reduction', HT: 'reduction', DC: 'reduction', NR: 'reduction',
  HR: 'increase', SD: 'increase', PF: 'increase', DT: 'increase', NC: 'increase',
  FI: 'increase', HD: 'increase', CO: 'increase', FL: 'increase', AC: 'increase',
  RD: 'conversion', DS: 'conversion', MR: 'conversion', IN: 'conversion',
  CS: 'conversion', HO: 'conversion', DA: 'conversion', CL: 'conversion',
  AT: 'automation', CN: 'automation',
  WU: 'fun', WD: 'fun', MU: 'fun', AS: 'fun',
  V2: 'system', SV2: 'system',
};
const TYPE_ORDER = ['reduction', 'increase', 'conversion', 'automation', 'fun', 'system', 'unknown'];
// Tooltip names: proper nouns, identical in every locale (as in the game).
const MOD_NAMES = {
  EZ: 'Easy', NF: 'No Fail', HT: 'Half Time', DC: 'Daycore', HR: 'Hard Rock',
  SD: 'Sudden Death', PF: 'Perfect', DT: 'Double Time', NC: 'Nightcore', FI: 'Fade In',
  HD: 'Hidden', CO: 'Cover', FL: 'Flashlight', AC: 'Accuracy Challenge', NR: 'No Release',
  RD: 'Random', DS: 'Dual Stages', MR: 'Mirror', DA: 'Difficulty Adjust', CL: 'Classic',
  IN: 'Invert', CS: 'Constant Speed', HO: 'Hold Off',
  AT: 'Autoplay', CN: 'Cinema', WU: 'Wind Up', WD: 'Wind Down', MU: 'Muted',
  AS: 'Adaptive Speed', V2: 'Score V2', SV2: 'Score V2', TD: 'Touch Device', RX: 'Relax',
  AP: 'Autopilot', SO: 'Spun Out', TP: 'Target Practice',
};
// Rate-changing mods carry the effective rate under the acronym.
const RATE_MODS = new Set(['DT', 'NC', 'HT', 'DC']);
const MAX_TAGS = 5;

let sourceEl = null;
let titleEl = null;
let artistEl = null;
let keysEl = null;
let versionEl = null;
let bpmEl = null;
let tapsEl;
let holdsEl;
let totalEl;
let modsEl = null;
let scrollSlider;
let scrollValue;
let scrollReset;
let statusBar = null;
let statusTimer = 0;
let statusFade = 0;

// store.status is one free-text outlet, so toasts are classified by comparing
// the text with the translated templates of the CURRENT locale.
// QUIET: progress / routine lines (the loading card shows them, or there is
// nothing to report) -- never toast, and hide a toast that is still up.
const QUIET_KEYS = [
  'status.starting', 'status.loading', 'status.loadingChart', 'status.ready',
  'gpu.init', 'gpu.active', 'gpu.cpuActive', 'gpu.tierActive',
];
// BUSY: "working..." lines without a loading card; the toast stays until the
// next message replaces it (a result, or 'status.ready' which hides it), with
// a generous timeout as a safety net.
const BUSY_KEYS = ['status.importing', 'skins.importingFolder'];
// WARN: warnings and failures that do not come through errorMessage().
// Matched as a prefix: some carry a reason after them ("…: <reason>").
const WARN_KEYS = [
  'match.audioMissing', 'drop.multiReplay', 'drop.skin', 'drop.single', 'drop.unsupported',
  'gpu.initFailed', 'gpu.unavailable', 'error.songAudio', 'status.noOsuPath',
  'renderMode.lazerFallback', 'renderMode.hudUnsupported', 'import.refreshFailed',
];
const TOAST_MS = 3500;
const TOAST_LONG_MS = 8000;
const TOAST_BUSY_MS = 30000;
const TOAST_FADE_MS = 250;

// A translated template ("GPU ({backend}) · {n} sprites") as an anchored
// regex; each placeholder matches any text.
function templateRegex(key, prefix = false) {
  const source = window.I18N.t(key)
    .split(/\{\w+\}/)
    .map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
    .join('[\\s\\S]*');
  return new RegExp(`^${source}${prefix ? '' : '$'}`);
}

function matchesAny(text, keys, prefix = false) {
  return keys.some((key) => templateRegex(key, prefix).test(text));
}

// errorMessage() (core/ipc.js) always starts with "<error.prefix>: ".
function isError(text) {
  return text.startsWith(`${window.I18N.t('error.prefix')}: `) || matchesAny(text, WARN_KEYS, true);
}

function hideStatus() {
  clearTimeout(statusTimer);
  clearTimeout(statusFade);
  if (statusBar.hidden) return;
  statusBar.classList.add('is-leaving');
  statusFade = setTimeout(() => {
    statusBar.hidden = true;
    statusBar.classList.remove('is-leaving');
  }, TOAST_FADE_MS);
}

// A newer message replaces the text and restarts the timer.
// Routine (quiet) messages only end a busy toast; results, errors and
// warnings keep their own timers.
let statusBusy = false;

function showStatus(text) {
  if (!text || matchesAny(text, QUIET_KEYS)) {
    if (statusBusy) {
      statusBusy = false;
      hideStatus();
    }
    return;
  }
  statusBusy = matchesAny(text, BUSY_KEYS);
  const error = isError(text);
  if (error) logLine('status', text); // every error toast passes here
  clearTimeout(statusTimer);
  clearTimeout(statusFade);
  statusBar.textContent = text;
  statusBar.classList.toggle('status--error', error);
  statusBar.classList.remove('is-leaving');
  statusBar.hidden = false;
  const ms = statusBusy ? TOAST_BUSY_MS : error ? TOAST_LONG_MS : TOAST_MS;
  statusTimer = setTimeout(hideStatus, ms);
}

// Per-field render memo — the store notifies every frame while playing, so
// only changed texts may touch the DOM.
const seen = {};

function setText(node, key, text) {
  if (seen[key] === text) return;
  seen[key] = text;
  node.textContent = text;
  node.title = text;
}

function typeOf(acronym) {
  if (/^\d+K$/.test(acronym)) return 'conversion'; // key mods
  return MOD_TYPES[acronym] ?? 'unknown';
}

function nameOf(acronym) {
  const keys = /^(\d+)K$/.exec(acronym);
  return keys ? `${keys[1]} Keys` : MOD_NAMES[acronym] ?? acronym;
}

function modTag(acronym, rate) {
  const withRate = rate != null;
  const label = withRate ? `${nameOf(acronym)} ${rate}` : nameOf(acronym);
  return el('span', { class: 'mod-tag', 'data-type': typeOf(acronym), title: label }, [
    el('span', {}, [acronym, withRate ? el('small', { text: rate }) : null]),
  ]);
}

// Replay: the .osr's mods; Auto: one AT tag (with its rate when not 1.0x).
// Sorted by type, stacked from three tags on, folded into "+N" past five.
function renderMods(s) {
  const mods = s.sessionKind === 'auto' ? ['AT'] : (Array.isArray(s.mods) ? s.mods : []);
  const rateText = `${(Number(s.rate) || 1).toFixed(2)}x`;
  const key = `${mods.join(',')}|${rateText}|${s.sessionKind}`;
  if (seen.mods === key) return;
  seen.mods = key;
  const sorted = mods
    .map((m, i) => ({ m, i, order: TYPE_ORDER.indexOf(typeOf(m)) }))
    .sort((a, b) => a.order - b.order || a.i - b.i)
    .map(({ m }) => m);
  const showRate = (m) => RATE_MODS.has(m) || (m === 'AT' && rateText !== '1.00x');
  const shown = sorted.length > MAX_TAGS ? sorted.slice(0, MAX_TAGS) : sorted;
  const extra = sorted.slice(shown.length);
  const nodes = shown.map((m) => modTag(m, showRate(m) ? rateText : null));
  if (extra.length) {
    nodes.push(el('span', { class: 'mod-tag mod-tag--more', title: extra.map(nameOf).join(', ') }, [
      el('span', { text: `+${extra.length}` }),
    ]));
  }
  modsEl.replaceChildren(...nodes);
  modsEl.hidden = !nodes.length;
  modsEl.classList.toggle('is-stacked', nodes.length >= 3);
}

export default {
  id: 'info',
  init(ctx) {
    sourceEl = $('info-source');
    titleEl = $('info-title');
    artistEl = $('info-artist');
    keysEl = $('meta-keys');
    versionEl = $('info-version');
    bpmEl = $('meta-bpm');
    tapsEl = $('info-taps');
    holdsEl = $('info-holds');
    totalEl = $('info-total');
    modsEl = $('mod-tags');
    scrollSlider = $('scroll-slider');
    scrollValue = $('scroll-value');
    scrollReset = $('scroll-reset');
    statusBar = $('status');
    statusBar.addEventListener('click', hideStatus); // click to dismiss

    scrollSlider.addEventListener('input', () => applyScrollSetting(Number(scrollSlider.value)));
    scrollSlider.addEventListener('pointerup', () => scrollSlider.blur()); // keep Space = play/pause
    // Typed scroll speed: same range and precision as the slider; anything
    // unparsable falls back to the current value. Only an edited field
    // commits, compared with the value in use (the shown one is rounded).
    let scrollEdited = false;
    const showScroll = () => {
      scrollEdited = false;
      scrollValue.value = formatScrollSetting(ctx.store.get());
    };
    const commitScroll = () => {
      const s = ctx.store.get();
      const text = scrollValue.value.trim().replace(',', '.');
      const typed = Number(text);
      if (scrollEdited && text !== '' && Number.isFinite(typed)) {
        const clamped = Math.min(Number(scrollSlider.max), Math.max(Number(scrollSlider.min), typed));
        const value = Number(clamped.toFixed(s.renderMode === 'lazer' ? 1 : 0));
        if (value !== (s.scrollOverride ?? s.scrollSetting)) applyScrollSetting(value);
      }
      showScroll();
    };
    scrollValue.addEventListener('input', () => { scrollEdited = true; });
    let selectOnMouseUp = false;
    scrollValue.addEventListener('focus', () => {
      scrollValue.select();
      selectOnMouseUp = true;
    });
    scrollValue.addEventListener('mouseup', (event) => {
      if (selectOnMouseUp) event.preventDefault(); // keep the focus selection
      selectOnMouseUp = false;
    });
    scrollValue.addEventListener('blur', () => {
      selectOnMouseUp = false;
      commitScroll();
    });
    scrollValue.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        commitScroll();
        scrollValue.select();
      } else if (event.key === 'Escape') {
        showScroll();
        scrollValue.blur();
      }
    });
    scrollReset.addEventListener('click', () => {
      applyScrollSetting(null);
      scrollReset.blur();
    });
  },
  onState(s) {
    if (s.gpuBackend !== seen.gpuBackend) {
      seen.gpuBackend = s.gpuBackend;
      if (s.gpuBackend) logLine('status', `Preview GPU: ${s.gpuBackend}`);
    }
    if (s.statusSeq !== seen.statusSeq) {
      seen.statusSeq = s.statusSeq;
      showStatus(s.status);
    }
    const scroll = formatScrollSetting(s);
    const step = s.renderMode === 'lazer' ? '0.1' : '1';
    if (scrollSlider.step !== step) scrollSlider.step = step;
    if (scrollSlider.value !== scroll) scrollSlider.value = scroll;
    if (document.activeElement !== scrollValue && scrollValue.value !== scroll) scrollValue.value = scroll;
    if (seen.scrollOverride !== s.scrollOverride) {
      seen.scrollOverride = s.scrollOverride;
      scrollReset.disabled = s.scrollOverride === null;
    }
    if (!s.open) return;
    if (s.locale !== seen.locale) {
      seen.locale = s.locale;
      seen.source = null;
    }
    const t = (key) => window.I18N.t(key);
    const source = s.sessionKind === 'auto'
      ? t('info.sourceAuto')
      : [t('info.sourceReplay'), s.player, s.dateText].filter(Boolean).join(' · ');
    setText(sourceEl, 'source', source);
    setText(titleEl, 'title', s.title || '—');
    setText(artistEl, 'artist', s.artist || '');
    setText(keysEl, 'keys', s.keys != null ? `${s.keys}K` : '?K');
    setText(versionEl, 'version', s.version ? `[${s.version}]` : '');
    setText(bpmEl, 'bpm', s.bpm ? `${(Number(s.bpm) || 0).toFixed(0)} BPM` : '');
    const total = s.taps != null && s.holds != null ? s.taps + s.holds : null;
    setText(tapsEl, 'taps', String(s.taps ?? '—'));
    setText(holdsEl, 'holds', String(s.holds ?? '—'));
    setText(totalEl, 'total', String(total ?? '—'));
    renderMods(s);
  },
};
