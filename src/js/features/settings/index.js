// Settings and configuration. The pipeline toggle lives in core/preview-pipeline.js.

import { el, $ } from '../../core/dom.js';
import { pickDirectory, pickFile, pickFiles, errorMessage, saveConfig, invoke, unwrap } from '../../core/ipc.js';
import { applyOffsets, applyRenderMode } from '../../core/loop.js';
import { playbackOffsets, RENDER_MODES } from '../../core/store.js';

let ctx = null;
let dirBtn = null;
let langSelect = null;
let renderModeSelect = null;
let fontSelect = null;
let fontHint = null;
let fontFamilies = [];
let fontDefault = 'Segoe UI';
let fontChosen = null; // config.json scene_font; null = the default
let importBtn = null;
let lastLocale = null;
let lastLazerInstalled = null;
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

function offsetControl(id, commit) {
  const slider = $(id);
  const value = $(`${id}-value`);
  const reset = $(`${id}-reset`);
  let shownValue;
  function readout() {
    const ms = Number(slider.value);
    const label = `${ms > 0 ? '+' : ''}${ms} ms`;
    value.textContent = label;
    slider.setAttribute('aria-valuetext', label);
  }
  slider.addEventListener('input', readout);
  slider.addEventListener('change', () => commit(Number(slider.value)));
  reset.addEventListener('click', () => commit(null));
  return {
    render(ms) {
      if (ms === shownValue) return;
      shownValue = ms;
      slider.value = String(ms);
      readout();
    },
    slider, reset,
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

// 场景字体：本机字体 + 导入的字体（应用数据目录 fonts/）。换字体后重建会话。
const isAller = (name) => name.toLowerCase().startsWith('aller');

function fillFontSelect() {
  const t = window.I18N.t;
  const options = [el('option', { value: '', text: t('sceneFont.default', { name: fontDefault }) })];
  for (const family of fontFamilies) {
    if (family.name.toLowerCase() === fontDefault.toLowerCase()) continue;
    const text = family.imported ? t('sceneFont.imported', { name: family.name }) : family.name;
    options.push(el('option', { value: family.name, text }));
  }
  fontSelect.replaceChildren(...options);
  const chosen = fontFamilies.some((f) => f.name === fontChosen) ? fontChosen : '';
  fontSelect.value = chosen;
  // stable draws its scene text in Aller: when the scene uses another font
  // (the chosen one if present, else the default — fonts.rs scene_fonts),
  // say which, and whether Aller is here to pick or still to import.
  const inUse = chosen || fontDefault;
  const allerHere = fontFamilies.some((f) => isAller(f.name));
  fontHint.hidden = isAller(inUse);
  fontHint.textContent = t(allerHere ? 'sceneFont.allerAvailable' : 'sceneFont.allerHint', { name: inUse });
}

async function refreshFonts() {
  try {
    const data = unwrap(await invoke('fonts_list'));
    fontFamilies = data.families || [];
    fontDefault = data.default || fontDefault;
    fillFontSelect();
  } catch (e) {
    ctx.store.setStatus(errorMessage(e));
  }
}

async function chooseFont(value) {
  fontChosen = value || null;
  fontSelect.value = fontChosen ?? '';
  try {
    await saveConfig({ scene_font: fontChosen });
    await ctx.skins.reload();
  } catch (e) {
    ctx.store.setStatus(errorMessage(e));
  }
}

async function initFonts() {
  try {
    fontChosen = unwrap(await invoke('config_load')).scene_font ?? null;
  } catch (e) {
    /* config unreadable — default font */
  }
  await refreshFonts();
  fontSelect.addEventListener('change', () => chooseFont(fontSelect.value));
  $('scene-font-import').addEventListener('click', async (event) => {
    event.currentTarget.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
    try {
      const picked = await pickFiles([{ name: 'Fonts', extensions: ['ttf', 'otf', 'ttc'] }]);
      if (!picked || picked.length === 0) return;
      const { imported } = unwrap(await invoke('fonts_import', { paths: picked }));
      const names = [...new Set(imported.flatMap((i) => i.families))].join(', ');
      const key = imported.some((i) => i.aller_digits_missing) ? 'sceneFont.allerDigits' : 'sceneFont.done';
      ctx.store.setStatus(window.I18N.t(key, { names }));
      await refreshFonts();
      // Importing Aller selects it (stable's own scene font).
      if (imported.some((i) => i.families.some(isAller))) {
        const aller = fontFamilies.filter((f) => isAller(f.name))
          .sort((a, b) => a.name.length - b.name.length)[0];
        if (aller && aller.name !== fontChosen) await chooseFont(aller.name);
      }
    } catch (e) {
      ctx.store.setStatus(errorMessage(e));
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
    await copyText(`${navigator.userAgent}\npreview pipeline: ${preview}\n${text}`);
    ctx.store.setStatus(window.I18N.t('diagnostics.copied'));
  } catch (e) {
    ctx.store.setStatus(errorMessage(e));
  }
}

// Render-mode options; lazer mode needs a local lazer install, so without
// one its entry says so and cannot be picked.
function fillRenderModeSelect(lazerInstalled) {
  const t = window.I18N.t;
  renderModeSelect.replaceChildren(
    ...RENDER_MODES.map(({ value, label, labelKey }) => {
      const missing = value === 'lazer' && !lazerInstalled;
      return el('option', {
        value,
        text: missing ? t('renderMode.lazerMissing') : labelKey ? t(labelKey) : label,
        disabled: missing,
      });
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
  const lazer = source === 'lazer';
  const t = window.I18N.t;
  picking = true;
  try {
    const picked = automatic ? null : await pickDirectory();
    if (!automatic && !picked) return false;
    const cmd = lazer ? 'lazer_resolve_path' : automatic ? 'osu_detect_path' : 'osu_resolve_path';
    const { path, adjusted } = unwrap(await invoke(cmd, { path: picked }));
    if (!path) throw new Error(t('recent.notDetected', { source }));
    const key = lazer ? 'lazerDataPath' : 'osuPath';
    const value = lazer && automatic ? null : path;
    const changed = ctx.store.get()[key] !== value;
    if (changed && lazer && ctx.exporter?.isRunning()) throw new Error(t('lazerDir.exporting'));
    await saveConfig({ [lazer ? 'lazer_data_path' : 'osu_path']: value });
    ctx.store.set({ [key]: value });
    await ctx.skins.refreshSkins();
    const s = ctx.store.get();
    if (changed && s.open && (lazer ? s.renderMode === 'lazer' : s.stableSkinSource === 'auto')) {
      await ctx.skins.reload('defaults');
    }
    return t(adjusted ? 'osuDir.adjusted' : 'osuDir.changed', { source, path });
  } finally {
    picking = false;
  }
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
    ctx.settings = { fillLangSelect, chooseDirectory };

    globalOffsetControl = offsetControl('global-offset', setGlobalOffset);
    localOffsetControl = offsetControl('local-offset', (value) => {
      applyOffsets({ localOffsetOverride: value });
    });

    // Package import: .osz/.osk/.zip → features/import's shared flow.
    importBtn.addEventListener('click', async () => {
      importBtn.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
      try {
        const picked = await pickFile([{ name: 'osu! packages', extensions: ['osz', 'osk', 'zip'] }]);
        if (!picked) return;
        await ctx.import.runFile(picked);
      } catch (e) {
        ctx.store.setStatus(errorMessage(e));
      }
    });

    dirBtn.addEventListener('click', () => pickFromSettings(dirBtn, 'stable'));
    $('lazer-dir-btn').addEventListener('click', e => pickFromSettings(e.currentTarget, 'lazer'));
    $('lazer-dir-auto').addEventListener('click', e => pickFromSettings(e.currentTarget, 'lazer', true));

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
    fillRenderModeSelect(ctx.store.get().lazerInstalled);
    renderModeSelect.addEventListener('change', () => {
      const renderMode = renderModeSelect.value;
      ctx.store.set({ renderMode });
      applyRenderMode();
      void saveConfig({ render_mode: renderMode }).catch((error) => {
        ctx.store.setStatus(errorMessage(error));
      });
    });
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
    const { globalOffsetMs, localOffsetMs } = playbackOffsets(s);
    globalOffsetControl.render(globalOffsetMs);
    localOffsetControl.render(localOffsetMs);
    const follow = String(s.globalOffsetOverride === null);
    if (globalOffsetControl.reset.getAttribute('aria-pressed') !== follow) {
      globalOffsetControl.reset.setAttribute('aria-pressed', follow);
    }
    if (localOffsetControl.slider.disabled === s.open) localOffsetControl.slider.disabled = !s.open;
    const canReset = s.open && s.localOffsetOverride !== null;
    if (localOffsetControl.reset.disabled === canReset) localOffsetControl.reset.disabled = !canReset;
    if (s.lazerInstalled !== lastLazerInstalled) {
      lastLazerInstalled = s.lazerInstalled;
      fillRenderModeSelect(s.lazerInstalled);
    }
    if (renderModeSelect.value !== s.renderMode) renderModeSelect.value = s.renderMode;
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
      void refreshOsuOffset(s.osuPath);
    }
    if (s.locale !== lastLocale) {
      lastLocale = s.locale;
      langSelect.value = window.I18N.locale;
      langSelect.title = window.I18N.t('lang.label');
      setProfileHints();
      fillFontSelect();
      fillRenderModeSelect(s.lazerInstalled);
    }
  },
};
