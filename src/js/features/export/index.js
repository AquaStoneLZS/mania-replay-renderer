// Export the open session (a replay or an Auto play) to MP4 from the dock.
// The backend runs the same job as the export-replay CLI; this module asks
// for the video settings (resolution / frame rate / bitrate, remembered in
// config.json) in a modal dialog, collects the preview's settings (skin /
// score mode / background dim / stage layout), asks where to save, and shows
// one card per job at the bottom right. store.exporting is true only while
// the settings dialog is open (it gates keys and drops); once the job is
// queued the window is free again, because the job keeps the settings it was
// queued with. The backend runs the queued jobs one at a time.

import { ASPECTS, bitrateHeight, frameWidth } from '../../core/aspect.js';
import { $ } from '../../core/dom.js';
import {
  invoke, unwrap, errorMessage, localizeError, saveConfig, pickSaveFile, videoDir, revealInFolder, channel,
} from '../../core/ipc.js';
import { sessionRebuildActive } from '../../core/session-gate.js';
import { exportRequest } from './request.js';
import { play as playSound } from '../../core/sfx.js';

let ctx = null;
let exportBtn = null;
let overlay = null;
let cardsEl = null;
let cardTemplate = null;
let dialogCancelBtn = null;
let startBtn = null;
let settingsErrorEl = null;
let resolutionSel = null;
let dialogAspect;
let presets;
let fpsSel = null;
let bitrateSel = null;
let bitrateInput = null;
let hasCustomBitrate = false;
let advanced = null;
let fullPowerSwitch = null;
let textureSel = null;
let qualitySel = null;
let resetAdvancedBtn = null;
let submitting = false;
let openRequest = 0;
let activeDialog = null; // Each opening owns its own save-path and picker callbacks.
// The cards, oldest first. phase: 'waiting' | 'running' | 'done' | 'failed';
// text(): the detail line in the current language; renderStart = {at, done}:
// first rendering tick, for the ETA.
let jobs = [];
let lastJobId = 0;
let lastKey = null;

const t = (key, vars) => window.I18N.t(key, vars);

const DEFAULT_SETTINGS = { fps: 60, preset: 'standard' };
// Target Mbps by output height and fps, in the same order as the menu.
const BITRATE_PRESETS = ['smallest', 'small', 'standard', 'high', 'highest'];
const BITRATES = {
  720: {
    30:  [1, 2, 3, 5, 8],
    60:  [2, 3, 4, 6, 10],
    120: [3, 5, 7, 10, 16],
    144: [3, 5, 8, 12, 20],
    240: [4, 7, 11, 16, 28],
  },
  1080: {
    30:  [2, 3, 5, 8, 12],
    60:  [3, 5, 8, 12, 20],
    120: [5, 8, 14, 20, 32],
    144: [6, 10, 16, 24, 40],
    240: [8, 14, 22, 32, 56],
  },
  1440: {
    30:  [3, 5, 8, 12, 20],
    60:  [5, 8, 14, 20, 32],
    120: [8, 14, 22, 32, 56],
    144: [10, 16, 26, 40, 64],
    240: [14, 24, 38, 56, 96],
  },
  2160: {
    30:  [7, 12, 18, 28, 45],
    60:  [12, 20, 30, 45, 75],
    120: [18, 30, 48, 72, 120],
    144: [20, 34, 54, 80, 135],
    240: [28, 46, 74, 110, 180],
  },
};

function exportable(s) {
  return s.open && !s.audioMissing && !!(s.sessionKind === 'auto' ? s.chartPath : s.osrPath);
}

function fmtDuration(seconds) {
  const s = Math.max(0, Math.round(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

function baseName(path) {
  return path.split(/[\\/]/).pop() || path;
}

// Windows-safe file name part: illegal characters (<>:"/\|?* and control
// characters) become "_", whitespace runs collapse, trailing dots / spaces go.
function safeNamePart(text) {
  return String(text ?? '')
    .replace(/[<>:"/\\|?*\u0000-\u001f\u007f]/g, '_')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/[. ]+$/, '');
}

const MAX_NAME_CHARS = 150; // before " (date).mp4"; full paths stay well under MAX_PATH

// "Player - Artist - Title [Difficulty]", safe as a file name; null when
// nothing is left of it.
function songFileName(player, artist, title, version) {
  const song = [artist, title].filter(Boolean).join(' - ');
  let base = [player, song].filter(Boolean).join(' - ');
  if (version) base += ` [${version}]`;
  base = safeNamePart(base);
  if (!base) return null;
  // Cut by code points, so an emoji is never split into a lone surrogate.
  const chars = Array.from(base);
  if (chars.length > MAX_NAME_CHARS) base = chars.slice(0, MAX_NAME_CHARS).join('').replace(/[. ]+$/, '');
  // Windows allows 255 UTF-16 units per file name: keep the base well under
  // that (an emoji is 2 units), leaving room for the date and extension.
  while (base.length > 200) base = Array.from(base).slice(0, -1).join('');
  base = base.replace(/[. ]+$/, '');
  // Windows reserves device names before the first dot (CON.x, nul ...).
  if (/^(con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³])$/i.test(base.split('.')[0].trim())) base = `_${base}`;
  return base;
}

// Opened from the recent list (store.recentReplay, same replay as now): the
// song name plus " (YYYY-MM-DD HHmm).mp4", from the session's metadata and
// the play time; null otherwise.
function recentFileName(s) {
  const recent = s.recentReplay;
  if (!recent || recent.replayPath !== s.osrPath) return null;
  const map = recent.beatmap || {};
  let base = songFileName(
    s.player || recent.player, s.artist || map.artist, s.title || map.title, s.version || map.version,
  );
  if (!base) return null;
  const played = new Date(recent.playedAtMs);
  if (Number.isFinite(played.getTime())) {
    const p2 = (n) => String(n).padStart(2, '0');
    base += ` (${played.getFullYear()}-${p2(played.getMonth() + 1)}-${p2(played.getDate())}`
      + ` ${p2(played.getHours())}${p2(played.getMinutes())})`;
  }
  return `${base}.mp4`;
}

function defaultFileName(s) {
  if (s.sessionKind === 'auto') {
    return `${songFileName('Auto', s.artist, s.title, s.version) ?? 'Auto'}.mp4`;
  }
  return recentFileName(s) ?? `${baseName(s.osrPath).replace(/\.osr$/i, '')}.mp4`;
}

async function defaultSavePath(s) {
  const name = defaultFileName(s);
  let dir = null;
  try {
    dir = unwrap(await invoke('config_load')).export_dir || null;
  } catch (e) {
    /* config unreadable — fall back to the Videos folder */
  }
  if (!dir) {
    try {
      dir = await videoDir();
    } catch (e) {
      return name;
    }
  }
  return `${dir.replace(/[\\/]+$/, '')}\\${name}`;
}

function syncButton() {
  const s = ctx.store.get();
  exportBtn.disabled = !exportable(s);
  const label = t(s.audioMissing ? 'match.audioMissing' : 'export.button');
  exportBtn.title = label;
  exportBtn.setAttribute('aria-label', label);
}

function addCard(path) {
  const root = cardTemplate.content.firstElementChild.cloneNode(true);
  const part = (name) => root.querySelector(`.export-${name}`);
  const job = {
    id: (lastJobId += 1), path, phase: 'waiting', cancelling: false, finalizing: false, renderStart: null,
    text: () => t('export.waiting'),
    root, open: part('toast-text'), detail: part('detail'), fill: part('bar-fill'), x: part('x'),
  };
  part('file').textContent = baseName(path);
  part('file').title = path;
  job.x.addEventListener('click', (e) => {
    e.stopPropagation(); // the card itself reveals the file when done
    onXClick(job);
  });
  root.addEventListener('click', () => reveal(job));
  // Keyboard activation of a done card's text; stopPropagation keeps
  // keys.js (window listener) from also taking Space / Enter.
  job.open.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' && e.key !== ' ') return;
    e.preventDefault();
    e.stopPropagation();
    reveal(job);
  });
  jobs.push(job);
  cardsEl.append(root);
  root.scrollIntoView({ block: 'nearest' });
  setPhase(job, 'waiting');
  return job;
}

function removeCard(job) {
  jobs = jobs.filter((other) => other !== job);
  // Slide out (motion.css) before leaving the column.
  job.root.hidden = true;
  const done = () => job.root.remove();
  Promise.allSettled(job.root.getAnimations().map((a) => a.finished)).then(done);
}

function setPhase(job, phase) {
  job.phase = phase;
  job.root.dataset.phase = phase;
  // Done: a click anywhere on the card reveals the file; by keyboard, its
  // text is the button (beside the x, not around it).
  if (phase === 'done') {
    job.open.tabIndex = 0;
    job.open.setAttribute('role', 'button');
  }
  job.x.disabled = job.cancelling && phase === 'running';
  setLabels(job);
}

// × cancels an unfinished job; on a finished card it dismisses it.
function setLabels(job) {
  const unfinished = job.phase === 'waiting' || job.phase === 'running';
  const label = t(unfinished ? 'export.cancel' : 'export.close');
  job.x.title = label;
  job.x.setAttribute('aria-label', `${label}: ${baseName(job.path)}`);
  job.root.title = job.phase === 'done' ? t('export.reveal') : '';
  job.detail.textContent = job.text();
}

// `text` runs again when the language changes.
function setDetail(job, text) {
  job.text = text;
  job.detail.textContent = text();
}

function setProgress(job, fraction, text) {
  job.fill.style.width = `${Math.round(Math.min(1, Math.max(0, fraction)) * 1000) / 10}%`;
  setDetail(job, text);
}

function reveal(job) {
  if (job.phase !== 'done') return;
  void revealInFolder(job.path).catch((e) => ctx.store.setStatus(errorMessage(e)));
}

function closeDialog() {
  if (submitting) return;
  // Esc closes the native dialog before this runs: go by our own token.
  if (activeDialog) playSound('UI/dialog-pop-out');
  activeDialog = null;
  startBtn.disabled = false;
  if (overlay.open) overlay.close();
  ctx.store.set({ exporting: false });
  exportBtn.blur();
}

function selectValue(select, value, fallback) {
  const v = String(value);
  select.value = [...select.options].some((o) => o.value === v) ? v : String(fallback);
}

function currentBitrates() {
  return BITRATES[bitrateHeight(dialogAspect, Number(resolutionSel.value), presets)][fpsSel.value];
}

function validBitrate(mbps) {
  return Number.isInteger(mbps) && mbps >= 1 && mbps <= 200;
}

function syncBitrateInput() {
  bitrateInput.hidden = bitrateSel.value !== 'custom';
  // Seed the custom field from the selected preset until the user edits it.
  if (bitrateInput.hidden && !hasCustomBitrate) {
    bitrateInput.value = String(currentBitrates()[bitrateSel.selectedIndex]);
  }
  settingsErrorEl.textContent = '';
}

function refreshBitrates(preset = bitrateSel.value) {
  const rates = currentBitrates();
  bitrateSel.replaceChildren(
    ...BITRATE_PRESETS.map((key, i) => new Option(t(`export.bitrate.${key}`, { mbps: rates[i] }), key)),
    new Option(t('export.custom'), 'custom'),
  );
  selectValue(bitrateSel, preset, DEFAULT_SETTINGS.preset);
  syncBitrateInput();
}

function syncAdvanced() {
  const previewMode = ctx.store.get().textureMode ?? 'hd';
  const override = textureSel.value !== 'follow';
  textureSel.options[0].textContent = t('export.textureFollow', { mode: previewMode === 'hd' ? 'HD' : 'SD' });
  const sdFallback = previewMode === 'sd-strict' && textureSel.value === 'sd';
  $('export-texture-warning').textContent = override && textureSel.value !== previewMode
    ? t(sdFallback ? 'export.textureFallbackWarning' : 'export.textureWarning') : '';

  const lowResolution = Number(resolutionSel.value) < 1080;
  $('export-quality-field').hidden = !lowResolution;
  if (!lowResolution) qualitySel.value = 'native';
  qualitySel.options[1].textContent = t('export.supersample', { width: frameWidth(dialogAspect, 1080) });
  const count = Number(fullPowerSwitch.checked) + Number(override) + Number(qualitySel.value === 'supersample');
  $('export-advanced-count').textContent = count ? t('export.advancedCount', { count }) : '';
  resetAdvancedBtn.disabled = !count;
  resetAdvancedBtn.textContent = t(count ? 'export.resetAdvanced' : 'export.atDefaults');
}

// Texture overrides and supersampling last for one export only.
function resetAdvanced(fullPower = false) {
  fullPowerSwitch.checked = fullPower;
  textureSel.value = 'follow';
  qualitySel.value = 'native';
  syncAdvanced();
}

function fillSettings(config) {
  dialogAspect = ctx.store.get().aspectRatio;
  const { initial, key } = ASPECTS[dialogAspect];
  resolutionSel.replaceChildren(...presets[dialogAspect].map(h => new Option(`${frameWidth(dialogAspect, h)} × ${h}`, h)));
  selectValue(resolutionSel, config[key], initial);
  selectValue(fpsSel, config.export_fps, DEFAULT_SETTINGS.fps);
  // Older configs only stored Mbps. Keep that value available under Custom.
  const preset = config.export_bitrate_preset;
  const mbps = config.export_bitrate_mbps;
  hasCustomBitrate = (!preset || preset === 'custom') && validBitrate(mbps);
  if (hasCustomBitrate) bitrateInput.value = String(mbps);
  refreshBitrates(!preset || (preset === 'custom' && !hasCustomBitrate) ? DEFAULT_SETTINGS.preset : preset);
  advanced.open = false;
  resetAdvanced(config.export_full_power === true);
}

// null = the custom bitrate is not a whole number in range.
function readSettings() {
  const bitrateMbps = bitrateSel.value === 'custom'
    ? bitrateInput.valueAsNumber : currentBitrates()[bitrateSel.selectedIndex];
  if (!validBitrate(bitrateMbps)) return null;
  return {
    height: Number(resolutionSel.value), fps: Number(fpsSel.value), bitrateMbps, preset: bitrateSel.value,
    fullPower: fullPowerSwitch.checked, textureMode: textureSel.value, supersample: qualitySel.value === 'supersample',
  };
}

function onEvent(job, msg) {
  switch (msg.kind) {
    case 'preparing':
      setPhase(job, 'running');
      if (!job.cancelling) setProgress(job, 0, () => t('export.preparing'));
      break;
    case 'mixing':
      if (!job.cancelling) setProgress(job, 0, () => t('export.mixing'));
      break;
    case 'rendering': {
      const { done, total } = msg;
      const pct = total > 0 ? done / total : 0;
      let left = null; // seconds
      const now = performance.now();
      const start = job.renderStart;
      if (done > 0 && !start) job.renderStart = { at: now, done };
      // ETA once a couple of seconds of frames give a stable rate.
      if (start && now - start.at > 2000 && done > start.done) {
        const perFrame = (now - start.at) / (done - start.done);
        left = ((total - done) * perFrame) / 1000;
      }
      if (!job.cancelling) {
        setProgress(job, pct, () => t('export.rendering', { done, total, pct: Math.floor(pct * 100) })
          + (left === null ? '' : ` · ${t('export.eta', { time: fmtDuration(left) })}`));
      }
      break;
    }
    case 'finalizing':
      job.finalizing = true;
      setProgress(job, 1, () => t('export.finalizing'));
      job.x.disabled = true; // the MP4 is being closed; nothing left to stop
      break;
    case 'done':
      setProgress(job, 1, () => `${t('export.done')} · ${t('export.doneDetail', { time: fmtDuration(msg.wall_s) })}`);
      setPhase(job, 'done');
      playSound('UI/notification-done');
      ctx.store.setStatus(`${t('export.done')}: ${msg.path}`);
      break;
    case 'error':
      if (msg.cancelled) {
        removeCard(job);
        ctx.store.setStatus(t('export.cancelled'));
        break;
      }
      setDetail(job, () => `${t('export.failed')}: ${localizeError(msg.message)}`);
      setPhase(job, 'failed');
      playSound('UI/notification-error');
      ctx.store.setStatus(errorMessage(msg.message));
      break;
    default:
      break;
  }
}

// Export button: open the modal settings step (the session is frozen while
// it is open, so the snapshot taken at start matches what the user sees).
async function openSettings() {
  const s = ctx.store.get();
  if (s.exporting || !exportable(s)) return;
  const request = ++openRequest;
  const { osrPath, chartPath, replayChartPath, tempId } = s;
  // Closing the drawer on mousedown can start a skin rebuild before click.
  // Check the session gate only after that rebuild and any queued edits.
  ctx.skins?.applyDraft?.();
  ctx.drawer?.close?.();
  await ctx.settings?.settled?.();
  await ctx.skins?.settled?.();
  if (request !== openRequest) return;
  // Bundled with the page and compiled into native video validation.
  // Use fetch so WebView2 versions without JSON module imports still work.
  if (!presets) {
    try {
      const response = await fetch(new URL('../../../video-presets.json', import.meta.url));
      const options = await response.json();
      if (request !== openRequest) return;
      presets = options;
    } catch (e) {
      if (request === openRequest) ctx.store.setStatus(errorMessage(e));
      return;
    }
  }
  // A folder change can start a new aspect probe and a skin rebuild.
  await ctx.settings?.settled?.();
  await ctx.aspectSettled?.();
  // Game detection may have triggered a second rebuild for the texture mode.
  await ctx.skins?.settled?.();
  if (ctx.store.get().renderMode === 'lazer') await ctx.skins?.lazerSceneReady?.();
  const now = ctx.store.get();
  if (request !== openRequest || now.exporting || !exportable(now) || ctx.settings?.isChanging?.()) return;
  if (now.osrPath !== osrPath || now.chartPath !== chartPath
    || now.replayChartPath !== replayChartPath || now.tempId !== tempId || sessionRebuildActive()) return;
  ctx.transport.stop();
  ctx.store.set({ exporting: true });
  let config = {};
  try {
    config = unwrap(await invoke('config_load')) || {};
  } catch (e) {
    /* config unreadable — defaults */
  }
  fillSettings(config);
  activeDialog = Symbol();
  overlay.showModal();
  overlay.querySelector('.export-options').scrollTop = 0;
  playSound('UI/dialog-pop-in');
  startBtn.focus();
}

async function startExport() {
  if (!activeDialog || !overlay.open || startBtn.disabled) return;
  const dialog = activeDialog;
  const stillOpen = () => activeDialog === dialog && overlay.open;
  const settings = readSettings();
  if (!settings) {
    settingsErrorEl.textContent = t('export.badBitrate');
    bitrateInput.focus();
    return;
  }
  settingsErrorEl.textContent = '';
  void saveConfig({
    [ASPECTS[dialogAspect].key]: settings.height,
    export_fps: settings.fps,
    export_bitrate_preset: settings.preset,
    export_bitrate_mbps: settings.bitrateMbps,
    export_full_power: settings.fullPower,
  }).catch(() => { /* defaults next time */ });
  const s = { ...ctx.store.get() };
  const skinNames = [...s.skinStack];
  let path;
  startBtn.disabled = true;
  try {
    const defaultPath = await defaultSavePath(s);
    if (!stillOpen()) return;
    path = await pickSaveFile(defaultPath, [{ name: 'MP4', extensions: ['mp4'] }]);
  } catch (e) {
    if (stillOpen()) settingsErrorEl.textContent = errorMessage(e);
    return;
  } finally {
    if (stillOpen()) startBtn.disabled = false;
  }
  if (!path || !stillOpen()) return;
  if (!/\.mp4$/i.test(path)) path += '.mp4';
  const job = addCard(path);
  // Only unfreeze the session after the queue has retained the pack.
  submitting = startBtn.disabled = dialogCancelBtn.disabled = true;
  try {
    unwrap(await invoke('export_start', {
      jobId: job.id,
      request: exportRequest(s, skinNames, path, dialogAspect, settings),
      onEvent: channel((msg) => onEvent(job, msg)),
    }));
  } catch (e) {
    onEvent(job, { kind: 'error', message: e?.message ?? String(e), cancelled: false });
    return;
  } finally {
    submitting = startBtn.disabled = dialogCancelBtn.disabled = false;
    closeDialog();
  }
  const dir = path.replace(/[\\/][^\\/]*$/, '');
  if (dir && dir !== path) {
    void saveConfig({ export_dir: dir }).catch(() => { /* default location only */ });
  }
}

async function onXClick(job) {
  if (job.phase === 'done' || job.phase === 'failed') {
    removeCard(job);
    return;
  }
  job.cancelling = true;
  job.x.disabled = true;
  setDetail(job, () => t('export.cancelling'));
  try {
    unwrap(await invoke('export_cancel', { jobId: job.id }));
  } catch (e) {
    // A progress event may have completed or retired the card meanwhile.
    if (!jobs.includes(job) || job.finalizing || !['waiting', 'running'].includes(job.phase)) return;
    job.cancelling = false;
    job.x.disabled = false;
    setDetail(job, () => t('export.cancelFailed'));
    ctx.store.setStatus(errorMessage(e));
  }
}

function refreshLabels() {
  syncButton();
  cardsEl.setAttribute('aria-label', t('export.title'));
  jobs.forEach(setLabels);
}

export default {
  id: 'export',
  init(ctxRef) {
    ctx = ctxRef;
    exportBtn = $('export-btn');
    overlay = $('export-overlay');
    cardsEl = $('export-cards');
    cardTemplate = $('export-card-template');
    dialogCancelBtn = $('export-dialog-cancel-btn');
    startBtn = $('export-start-btn');
    settingsErrorEl = $('export-settings-error');
    resolutionSel = $('export-resolution');
    fpsSel = $('export-fps');
    bitrateSel = $('export-bitrate');
    bitrateInput = $('export-bitrate-custom');
    advanced = $('export-advanced');
    fullPowerSwitch = $('export-full-power');
    textureSel = $('export-texture-mode');
    qualitySel = $('export-quality');
    resetAdvancedBtn = $('export-reset-advanced');
    exportBtn.addEventListener('click', () => {
      exportBtn.blur();
      void openSettings();
    });
    resolutionSel.addEventListener('change', () => {
      refreshBitrates();
      syncAdvanced();
    });
    advanced.addEventListener('change', syncAdvanced);
    resetAdvancedBtn.addEventListener('click', () => resetAdvanced());
    fpsSel.addEventListener('change', () => refreshBitrates());
    bitrateSel.addEventListener('change', () => {
      syncBitrateInput();
      if (!bitrateInput.hidden) bitrateInput.focus();
    });
    bitrateInput.addEventListener('input', () => {
      hasCustomBitrate = true;
      settingsErrorEl.textContent = '';
    });
    startBtn.addEventListener('click', () => void startExport());
    dialogCancelBtn.addEventListener('click', closeDialog);
    // Esc closes the modal natively. Ignore a delayed close event from
    // the previous export if the user has already opened a new dialog.
    overlay.addEventListener('cancel', event => {
      if (submitting) event.preventDefault();
    });
    overlay.addEventListener('close', () => {
      if (activeDialog && !overlay.open) closeDialog();
    });
    // features/recent: new-replay toasts stay informational while a job runs.
    ctx.exporter = { isRunning: () => jobs.some((job) => job.phase === 'waiting' || job.phase === 'running') };
  },
  onState(s) {
    const key = `${s.open}|${s.sessionKind}|${!!s.osrPath}|${!!s.chartPath}|${s.audioMissing}|${s.locale}|${s.textureMode}`;
    if (key === lastKey) return;
    lastKey = key;
    refreshLabels();
    if (activeDialog) {
      refreshBitrates();
      syncAdvanced();
    }
  },
};
