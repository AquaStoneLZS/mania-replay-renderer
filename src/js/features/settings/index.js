// Settings and configuration. The pipeline toggle lives in core/preview-pipeline.js.

import { initLibrary } from './library.js';
import { initGameVolumes } from './game-volumes.js';
import { initStableHitsounds } from './stable-hitsounds.js';
import { el, $ } from '../../core/dom.js';
import { pickDirectory, pickFile, pickFiles, errorMessage, saveConfig, invoke, unwrap } from '../../core/ipc.js';
import { applyOffsets, applyRenderMode } from '../../core/loop.js';
import { sessionRebuildActive } from '../../core/session-gate.js';
import { playbackOffsets, RENDER_MODES } from '../../core/store.js';
import { resourceLines } from '../../core/preview-perf.js';

let ctx = null;
let dirBtn = null;
let langSelect = null;
let renderModeSelect = null;
let quickModes;
let lastRenderMode;
let fontSelect = null;
let fontHint = null;
let fontFamilies = [];
let fontDefault = 'Segoe UI';
let fontFromStable = false;
let fontReadId = 0;
let fontChosen = null;
let savedFont = null; // Last successful scene_font write, null = automatic.
let fontWrite = Promise.resolve();
let fontImportId = 0;
let importBtn = null;
let lastLocale = null;
let lastLazerInstalled = null;
let syncStableHitsounds;
let gameVolumes;
let uiSoundsSwitch = null;
let uiVolume = null;
let uiVolumeValue = null;
let lastOsuPath = null;
let lastLazerPath;
let picking = false;
let offsetReadId = 0;
let globalOffsetControl;
let localOffsetControl;
let offsetSave = Promise.resolve();

// Export must wait from the first config write through the resulting rebuild.
// Native pickers aren't changes until the user confirms a selection.
const pendingChanges = new Set();
async function trackChange(task) {
  pendingChanges.add(task);
  try {
    return await task;
  } finally {
    pendingChanges.delete(task);
  }
}

async function settled() {
  while (pendingChanges.size) await Promise.allSettled(pendingChanges);
}

function offsetControl(ids, commit) {
  const controls = ids.map(id => ({
    slider: $(id), value: $(`${id}-value`), reset: $(`${id}-reset`),
  }));
  let shownValue;
  function readout(ms) {
    const label = `${ms > 0 ? '+' : ''}${ms} ms`;
    for (const { slider, value } of controls) {
      if (slider.value !== String(ms)) slider.value = String(ms);
      value.textContent = label;
      slider.setAttribute('aria-valuetext', label);
    }
  }
  for (const { slider, reset } of controls) {
    // Mirror the drag immediately, but rebase the audio clock only on commit.
    slider.addEventListener('input', () => readout(Number(slider.value)));
    slider.addEventListener('change', () => commit(Number(slider.value)));
    slider.addEventListener('pointerup', () => slider.blur());
    reset.addEventListener('click', () => {
      commit(null);
      reset.blur();
    });
  }
  return {
    render(ms) {
      if (ms === shownValue) return;
      shownValue = ms;
      readout(ms);
    },
    controls,
  };
}

async function refreshOsuOffset(osuPath) {
  const id = ++offsetReadId;
  try {
    const data = osuPath ? unwrap(await invoke('osu_global_offset', { osuPath })) : {};
    if (id === offsetReadId) applyOffsets({ osuGlobalOffsetMs: data.offset_ms ?? null });
  } catch (error) {
    if (id === offsetReadId) ctx.store.setStatus(errorMessage(error));
  }
}

function setGlobalOffset(value) {
  applyOffsets({ globalOffsetOverride: value });
  offsetSave = offsetSave.then(() => saveConfig({ global_offset_ms: value })).catch((error) => {
    ctx.store.setStatus(errorMessage(error));
  });
  if (value === null) void refreshOsuOffset(ctx.store.get().osuPath);
}

// Song-select intro user panel (config profile_*): name falls back to the
// replay's player, empty numbers are not drawn. Saving rebuilds the session so
// the preview shows what the export (which re-reads the config) will draw.
const PROFILE_FIELDS = [
  { id: 'profile-name', key: 'profile_name', hint: 'profile.name', text: true },
  { id: 'profile-pp', key: 'profile_pp', hint: 'profile.pp' },
  { id: 'profile-acc', key: 'profile_accuracy', hint: 'profile.acc', max: 100 },
  { id: 'profile-rank', key: 'profile_rank', hint: 'profile.pp', rank: true },
  { id: 'profile-level', key: 'profile_level', hint: 'profile.level' },
];

function profileValue(field, input) {
  const raw = input.value.trim();
  if (field.text) return raw || null;
  const value = Number(raw);
  if (!raw || !Number.isFinite(value) || value < 0) return null;
  if (field.rank) return Number.isInteger(value) && value >= 1 && value <= 0xffffffff ? value : null;
  return field.max ? Math.min(value, field.max) : value;
}

async function saveProfile(patch) {
  try {
    await saveConfig(patch);
    await ctx.skins.reload();
    ctx.store.setStatus(window.I18N.t('profile.saved'));
  } catch (e) {
    ctx.store.setStatus(errorMessage(e));
  }
}

function setProfileHints() {
  for (const field of PROFILE_FIELDS) $(field.id).placeholder = window.I18N.t(field.hint);
}

async function initProfile() {
  let config = {};
  try {
    config = unwrap(await invoke('config_load'));
  } catch (e) {
    /* config unreadable — start empty */
  }
  for (const field of PROFILE_FIELDS) {
    const input = $(field.id);
    const saved = config[field.key];
    input.value = saved === null || saved === undefined ? '' : String(saved);
    input.addEventListener('change', () => {
      const value = profileValue(field, input);
      input.value = value === null ? '' : String(value);
      void saveProfile({ [field.key]: value });
    });
  }
  setProfileHints();
  $('profile-avatar-btn').addEventListener('click', async (event) => {
    event.currentTarget.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
    try {
      const picked = await pickFile([{ name: 'Images', extensions: ['png', 'jpg', 'jpeg'] }]);
      if (picked) await saveProfile({ profile_avatar: picked });
    } catch (e) {
      ctx.store.setStatus(errorMessage(e));
    }
  });
  $('profile-avatar-clear').addEventListener('click', (event) => {
    event.currentTarget.blur();
    void saveProfile({ profile_avatar: null });
  });
}

// Automatic selection is distinct from pinning the same family manually.
const isAller = (name) => name.toLowerCase().startsWith('aller');
const selectedFont = () => fontFamilies.find(f => f.name.toLowerCase() === fontChosen?.toLowerCase());

function fillFontSelect() {
  const t = window.I18N.t;
  const name = fontFromStable ? t('sceneFont.fromStable', { name: fontDefault }) : fontDefault;
  const options = [el('option', { value: '', text: t('sceneFont.default', { name }) })];
  for (const family of fontFamilies) {
    const text = family.imported ? t('sceneFont.imported', { name: family.name }) : family.name;
    options.push(el('option', { value: family.name, text }));
  }
  const chosen = selectedFont();
  if (fontChosen && !chosen) {
    options.push(el('option', { value: fontChosen, text: t('sceneFont.missing', { name: fontChosen }), disabled: true }));
  }
  fontSelect.replaceChildren(...options);
  fontSelect.value = chosen?.name ?? fontChosen ?? '';
  fontHint.hidden = !!chosen;
  const hint = fontChosen ? 'sceneFont.fallback' : fontFromStable ? 'sceneFont.stableHint'
    : isAller(fontDefault) ? 'sceneFont.localHint' : 'sceneFont.allerHint';
  fontHint.textContent = chosen ? '' : t(hint, { name });
}

async function refreshFonts() {
  const id = ++fontReadId;
  try {
    const data = unwrap(await invoke('fonts_list'));
    if (id !== fontReadId) return;
    fontFamilies = data.families || [];
    fontDefault = data.default || 'Segoe UI';
    fontFromStable = !!data.stable;
    fillFontSelect();
    return true;
  } catch (e) {
    if (id === fontReadId) ctx.store.setStatus(errorMessage(e));
  }
}

function chooseFont(value) {
  const choice = value || null;
  fontChosen = choice;
  fillFontSelect();
  // Serialize writes, leaving the skin queue free to coalesce rebuilds.
  const write = fontWrite.then(async () => {
    try {
      await saveConfig({ scene_font: choice });
      savedFont = choice;
      return true;
    } catch (e) {
      if (fontWrite === write) {
        fontChosen = savedFont;
        fillFontSelect();
        ctx.store.setStatus(errorMessage(e));
      }
      return false;
    }
  });
  fontWrite = write;
  return trackChange(write.then(saved => saved && ctx.skins.reload('defaults')).catch(e => {
    if (fontWrite === write) ctx.store.setStatus(errorMessage(e));
  }));
}

async function importFonts(paths, id, previousWrite) {
  const { imported } = unwrap(await invoke('fonts_import', { paths }));
  const names = [...new Set(imported.flatMap((i) => i.families))].join(', ');
  const key = imported.some((i) => i.aller_digits_missing) ? 'sceneFont.allerDigits' : 'sceneFont.done';
  if (id === fontImportId) ctx.store.setStatus(window.I18N.t(key, { names }));
  if (!(await refreshFonts())) return;
  // An import may add files even after a newer choice has taken priority.
  if (id === fontImportId && previousWrite === fontWrite && imported.some(i => i.families.some(isAller))) {
    const aller = fontFamilies.filter(f => isAller(f.name)).sort((a, b) => a.name.length - b.name.length)[0];
    if (aller) await chooseFont(aller.name);
  } else if (imported.some(i => i.families.includes(fontChosen))) {
    await ctx.skins.reload('defaults');
  }
}

async function initFonts() {
  try {
    savedFont = unwrap(await invoke('config_load')).scene_font ?? null;
  } catch (e) {
    savedFont = null;
  }
  fontChosen = savedFont;
  await refreshFonts();
  fontSelect.addEventListener('change', () => chooseFont(fontSelect.value));
  $('scene-font-import').addEventListener('click', async (event) => {
    event.currentTarget.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
    const previousWrite = fontWrite;
    let id = fontImportId;
    try {
      const picked = await pickFiles([{ name: 'Fonts', extensions: ['ttf', 'otf', 'ttc'] }]);
      if (!picked || picked.length === 0) return;
      if (ctx.store.get().exporting) throw new Error(window.I18N.t('settings.exporting'));
      id = ++fontImportId;
      await trackChange(importFonts(picked, id, previousWrite));
    } catch (e) {
      if (id === fontImportId) ctx.store.setStatus(errorMessage(e));
    }
  });
}

// The textarea fallback covers a WebView that refuses the clipboard API.
async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch (e) {
    const area = el('textarea');
    area.value = text;
    document.body.append(area);
    area.select();
    const copied = document.execCommand('copy');
    area.remove();
    if (!copied) throw new Error(window.I18N.t('diagnostics.failed'));
  }
}

// The backend's report (header, environment, log tail) plus what only the
// page knows.
async function copyDiagnostics() {
  try {
    const { text } = unwrap(await invoke('diagnostics_text'));
    const { open, pipeline, gpuBackend } = ctx.store.get();
    const preview = !open ? 'no session' : pipeline === 'gpu' ? `GPU (${gpuBackend ?? '?'})` : 'CPU';
    const usage = resourceLines(ctx.store.get(), ctx.perf.resources()).join('\n');
    await copyText(`${navigator.userAgent}\npreview pipeline: ${preview}\n${usage}\n${text}`);
    ctx.store.setStatus(window.I18N.t('diagnostics.copied'));
  } catch (e) {
    ctx.store.setStatus(errorMessage(e));
  }
}

function setButtonLabel(button, text) {
  button.title = text;
  button.setAttribute('aria-label', text);
}

function setRenderMode(renderMode) {
  const s = ctx.store.get();
  if (renderMode === s.renderMode || (renderMode === 'lazer' && !s.lazerInstalled)) return;
  ctx.store.set({ renderMode });
  applyRenderMode();
  void saveConfig({ render_mode: renderMode }).catch((error) => {
    ctx.store.setStatus(errorMessage(error));
  });
}

// Both pickers reflect the same local installation check.
function fillRenderModeSelect(lazerInstalled) {
  const t = window.I18N.t;
  $('quick-render-hint').hidden = lazerInstalled;
  renderModeSelect.replaceChildren(
    ...RENDER_MODES.map(({ value, label, labelKey }) => {
      const missing = value === 'lazer' && !lazerInstalled;
      const text = missing ? t('renderMode.lazerMissing') : labelKey ? t(labelKey) : label;
      quickModes[value].disabled = missing;
      setButtonLabel(quickModes[value], text);
      return el('option', { value, text, disabled: missing });
    }),
  );
  renderModeSelect.value = ctx.store.get().renderMode;
}

function fillLangSelect() {
  langSelect.replaceChildren(
    ...Object.entries(window.LOCALES).map(([code, table]) => el('option', { value: code, text: table._name })),
  );
  langSelect.value = window.I18N.locale;
}

// Share validation, persistence and live reload between Settings and Recent.
// A failed scan or a cancelled picker preserves the current folder.
async function chooseDirectory(source, automatic = false) {
  if (picking) return false;
  picking = true;
  try {
    const picked = automatic ? null : await pickDirectory();
    if (!automatic && !picked) return false;
    return await trackChange(applyDirectory(source, automatic, picked));
  } finally {
    picking = false;
  }
}

async function applyDirectory(source, automatic, picked) {
  const lazer = source === 'lazer';
  const t = window.I18N.t;
  const cmd = lazer ? 'lazer_resolve_path' : automatic ? 'osu_detect_path' : 'osu_resolve_path';
  const { path, adjusted } = unwrap(await invoke(cmd, { path: picked }));
  if (!path) throw new Error(t('recent.notDetected', { source }));
  const key = lazer ? 'lazerDataPath' : 'osuPath';
  const value = lazer && automatic ? null : path;
  const changed = ctx.store.get()[key] !== value;
  if (ctx.store.get().exporting) throw new Error(t('settings.exporting'));
  if (changed && lazer && ctx.exporter?.isRunning()) throw new Error(t('lazerDir.exporting'));
  await saveConfig({ [lazer ? 'lazer_data_path' : 'osu_path']: value });
  ctx.store.set({ [key]: value });
  await gameVolumes.refresh();
  if (!lazer) await refreshFonts();
  await ctx.skins.refreshSkins();
  const s = ctx.store.get();
  // Even with built-in defaults and a pinned font, the stable folder
  // supplies custom skins, effects and local scores. A first open may
  // already be reading the previous folder before publishing s.open.
  const opening = sessionRebuildActive();
  if (changed && (opening || (s.open && (!lazer || s.renderMode === 'lazer')))) {
    await ctx.skins.reload('defaults');
  }
  return t(adjusted ? 'osuDir.adjusted' : 'osuDir.changed', { source, path });
}

async function pickFromSettings(button, source, automatic = false) {
  const status = $('directory-status');
  button.blur();
  status.hidden = true;
  button.disabled = true;
  try {
    const message = await chooseDirectory(source, automatic);
    if (message) {
      status.textContent = message;
      status.hidden = false;
    }
  } catch (e) {
    status.textContent = errorMessage(e);
    status.hidden = false;
  } finally {
    button.disabled = false;
  }
}

export default {
  id: 'settings',
  init(ctxRef) {
    ctx = ctxRef;
    dirBtn = $('osu-dir-btn');
    langSelect = $('lang-select');
    importBtn = $('import-btn');
    ctx.settings = { fillLangSelect, chooseDirectory, settled, isChanging: () => pendingChanges.size > 0 };
    ctx.library = initLibrary(ctx);

    globalOffsetControl = offsetControl(['global-offset'], setGlobalOffset);
    localOffsetControl = offsetControl(['local-offset', 'quick-local-offset'], (value) => {
      applyOffsets({ localOffsetOverride: value });
    });

    // Package import: .osz/.osk/.zip → features/import's shared flow.
    importBtn.addEventListener('click', async () => {
      importBtn.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
      try {
        const picked = await pickFiles([{ name: 'osu! packages', extensions: ['osz', 'osk', 'zip'] }]);
        if (!picked?.length) return;
        if (picked.length === 1) await ctx.import.runFile(picked[0]);
        else if (picked.every(path => /\.osk$/i.test(path))) await ctx.import.runSkins(picked);
        else ctx.store.setStatus(window.I18N.t('drop.single'));
      } catch (e) {
        ctx.store.setStatus(errorMessage(e));
      }
    });

    dirBtn.addEventListener('click', () => pickFromSettings(dirBtn, 'stable'));
    $('lazer-dir-btn').addEventListener('click', e => pickFromSettings(e.currentTarget, 'lazer'));
    $('lazer-dir-auto').addEventListener('click', e => pickFromSettings(e.currentTarget, 'lazer', true));

    $('open-log-folder').addEventListener('click', async (event) => {
      event.currentTarget.blur();
      try {
        unwrap(await invoke('open_log_folder'));
      } catch (error) {
        ctx.store.setStatus(window.I18N.t('diagnostics.openFailed', { reason: error?.message ?? String(error) }));
      }
    });
    $('diagnostics-copy').addEventListener('click', (event) => {
      event.currentTarget.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
      void copyDiagnostics();
    });

    // Language dropdown — persistence happens inside I18N.set (config).
    langSelect.addEventListener('change', async () => {
      try {
        await window.I18N.set(langSelect.value);
      } catch (e) {
        ctx.store.setStatus(errorMessage(e));
      } finally {
        ctx.store.set({ locale: window.I18N.locale });
      }
    });
    langSelect.title = window.I18N.t('lang.label');

    renderModeSelect = $('render-mode-select');
    quickModes = {};
    for (const { value } of RENDER_MODES) {
      const button = $(`quick-render-${value}`);
      quickModes[value] = button;
      button.addEventListener('click', () => {
        setRenderMode(value);
        button.blur();
      });
    }
    fillRenderModeSelect(ctx.store.get().lazerInstalled);
    renderModeSelect.addEventListener('change', () => setRenderMode(renderModeSelect.value));
    gameVolumes = initGameVolumes(ctx.store, trackChange);
    void trackChange(gameVolumes.refresh());
    syncStableHitsounds = initStableHitsounds(ctx.store);
    uiSoundsSwitch = $('ui-sounds-switch');
    uiVolume = $('ui-volume');
    uiVolumeValue = $('ui-volume-value');
    uiSoundsSwitch.addEventListener('change', () => {
      ctx.store.set({ uiSounds: uiSoundsSwitch.checked });
      void saveConfig({ ui_sounds: uiSoundsSwitch.checked }).catch((error) => {
        ctx.store.setStatus(errorMessage(error));
      });
    });
    uiVolume.addEventListener('input', () => ctx.store.set({ uiVolume: Number(uiVolume.value) / 100 }));
    uiVolume.addEventListener('change', () => {
      void saveConfig({ ui_volume: Number(uiVolume.value) / 100 }).catch((error) => {
        ctx.store.setStatus(errorMessage(error));
      });
    });
    void initProfile();
    fontSelect = $('scene-font-select');
    fontHint = $('scene-font-hint');
    void initFonts();
  },
  onState(s) {
    ctx.library.render(s);
    const { globalOffsetMs, localOffsetMs } = playbackOffsets(s);
    globalOffsetControl.render(globalOffsetMs);
    localOffsetControl.render(localOffsetMs);
    const follow = String(s.globalOffsetOverride === null);
    const globalReset = globalOffsetControl.controls[0].reset;
    if (globalReset.getAttribute('aria-pressed') !== follow) {
      globalReset.setAttribute('aria-pressed', follow);
    }
    const canReset = s.open && s.localOffsetOverride !== null;
    for (const { slider, reset } of localOffsetControl.controls) {
      if (slider.disabled === s.open) slider.disabled = !s.open;
      if (reset.disabled === canReset) reset.disabled = !canReset;
    }
    if (s.lazerInstalled !== lastLazerInstalled || s.locale !== lastLocale) {
      lastLazerInstalled = s.lazerInstalled;
      fillRenderModeSelect(s.lazerInstalled);
    }
    if (lastRenderMode !== s.renderMode) {
      lastRenderMode = s.renderMode;
      renderModeSelect.value = s.renderMode;
      for (const [value, button] of Object.entries(quickModes)) {
        button.classList.toggle('is-active', value === s.renderMode);
        button.setAttribute('aria-pressed', String(value === s.renderMode));
      }
    }
    gameVolumes.sync(s);
    syncStableHitsounds(s);
    if (uiSoundsSwitch.checked !== s.uiSounds) uiSoundsSwitch.checked = s.uiSounds;
    const volume = String(Math.round(s.uiVolume * 100));
    if (uiVolume.value !== volume) uiVolume.value = volume;
    uiVolumeValue.textContent = `${volume}%`;
    if (uiVolume.disabled === s.uiSounds) uiVolume.disabled = !s.uiSounds;
    $('ui-sounds-hint').hidden = s.lazerInstalled !== false;
    if (s.osuPath !== lastOsuPath || s.lazerDataPath !== lastLazerPath || s.locale !== lastLocale) {
      lastLazerPath = s.lazerDataPath;
      $('stable-dir-path').textContent = s.osuPath || window.I18N.t('recent.hint.stable');
      $('lazer-dir-path').textContent = s.lazerDataPath || window.I18N.t('lazerDir.follow');
      $('lazer-dir-auto').hidden = !s.lazerDataPath;
      $('directory-status').hidden = true;
    }
    if (s.osuPath !== lastOsuPath) {
      lastOsuPath = s.osuPath;
      void trackChange(refreshOsuOffset(s.osuPath));
    }
    if (s.locale !== lastLocale) {
      lastLocale = s.locale;
      langSelect.value = window.I18N.locale;
      langSelect.title = window.I18N.t('lang.label');
      setProfileHints();
      fillFontSelect();
      setButtonLabel($('scroll-reset'), window.I18N.t('scroll.reset'));
      setButtonLabel($('quick-local-offset-reset'), window.I18N.t('offset.resetLocal'));
    }
  },
};
