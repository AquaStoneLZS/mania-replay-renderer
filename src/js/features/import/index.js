// One import gate for settings, drops and replay companions. The destination
// is chosen after inspection and before publishing any traditional skins.

import { invoke, errorMessage, unwrap } from '../../core/ipc.js';
import store from '../../core/store.js';
import { play as playSound } from '../../core/sfx.js';

let ctx = null;
let importing = false;

function beginImport() {
  if (importing || ctx.library.isChanging()) {
    store.setStatus(window.I18N.t(importing ? 'status.importing' : 'library.busy'));
    return false;
  }
  if (store.get().exporting) {
    store.setStatus(window.I18N.t('export.busy'));
    return false;
  }
  importing = true;
  store.setStatus(window.I18N.t('status.importing'));
  return true;
}

async function saveBeatmap() {
  const { tempId, tempSaved } = store.get();
  if (!tempId || tempSaved || !beginImport()) return;
  try {
    unwrap(await invoke('save_beatmap', { tempId }));
    void ctx.library.refresh();
    ctx.recent.libraryChanged();
    if (store.get().tempId === tempId) {
      store.set({ tempSaved: true });
      store.setStatus(window.I18N.t('import.saved'));
      playSound('UI/notification-done');
    }
  } catch (e) {
    playSound('UI/notification-error');
    store.setStatus(errorMessage(e));
  } finally {
    importing = false;
  }
}

function chooseDestination(names) {
  const dialog = document.getElementById('skin-destination');
  document.getElementById('skin-found').textContent = window.I18N.t('import.found', { n: names.length });
  document.getElementById('skin-found-names').textContent = names.join(' · ');
  store.setStatus(window.I18N.t('status.ready'));
  dialog.returnValue = '';
  dialog.showModal();
  playSound('UI/dialog-pop-in');
  return new Promise(resolve => {
    dialog.addEventListener('close', () => {
      playSound('UI/dialog-pop-out');
      resolve(dialog.returnValue);
    }, { once: true });
  });
}

async function installSkins(paths, mode) {
  const osuPath = store.get().osuPath || '';
  const { names, stable } = unwrap(await invoke('inspect_skin_import', { paths, osuPath }));
  const destination = stable ? await chooseDestination(names) : 'renderer';
  if (!destination) return null;
  if (stable) store.setStatus(window.I18N.t('status.importing'));
  const { ids } = unwrap(await invoke('install_skin_import', { paths, osuPath, expected: names, destination }));
  let selected = ids.length === 1 ? ids[0] : null;
  if (selected && mode === 'lazer') {
    selected = unwrap(await invoke('lazer_skin_import_folder', { osuPath, folder: selected })).id;
  }
  await ctx.skins.refreshSkins(mode);
  return { ids, selected };
}

// Joint opens use the returned ID to construct a preview before committing
// the stack. Standalone imports can update the current preview immediately.
async function runSkins(paths, forReplay = null) {
  if (!beginImport()) return null;
  try {
    const mode = forReplay || store.get().renderMode;
    const result = await installSkins(paths, mode);
    if (result && !forReplay) finishSkins(result, mode);
    return result;
  } catch (e) {
    playSound('UI/notification-error');
    if (forReplay) throw e;
    store.setStatus(errorMessage(e));
  } finally {
    importing = false;
  }
}

function finishSkins({ ids, selected }, mode) {
  if (selected) {
    if (mode === 'lazer') ctx.skins.useLazerSkin(selected);
    else ctx.skins.useStableSkin(selected);
  } else {
    ctx.skins.showImported(ids);
  }
  store.setStatus(window.I18N.t(selected ? 'import.skinDone' : 'import.skinChoose', { n: ids.length }));
  playSound('UI/notification-done');
}

async function runFile(path) {
  if (/\.osk$/i.test(path) && store.get().renderMode !== 'lazer') return runSkins([path]);
  if (!beginImport()) return;
  const t = window.I18N.t;
  try {
    const s = store.get();
    const report = unwrap(await invoke('import_package', {
      path,
      renderMode: s.renderMode,
    }));
    if (report.kind === 'traditional') {
      const mode = s.renderMode;
      const result = await installSkins([path], mode);
      if (result) finishSkins(result, mode);
      return;
    }
    if (report.kind === 'skin') {
      store.setStatus(t('import.done') + ' · ' + t('import.skin'));
      try {
        await ctx.skins.refreshSkins();
        if (report.lazerId) ctx.skins.useLazerSkin(report.lazerId);
      } catch {
        store.setStatus(t('import.refreshFailed'));
      }
      return;
    }
    void ctx.library.refresh();
    if (!report.charts) {
      store.setStatus(t('import.noMania'));
      return;
    }
    if (report.charts === 1) {
      ctx.recent.libraryChanged();
      if (!await ctx.recent.openChart(report.chartPath)) return;
    } else {
      await ctx.recent.showImported(report.focusMd5);
    }
    store.setStatus(t('import.charts', { n: report.charts }) + ' · ' + t('import.saved'));
  } catch (e) {
    store.setStatus(errorMessage(e));
  } finally {
    importing = false;
  }
}

export default {
  id: 'import',
  init(ctxRef) {
    ctx = ctxRef;
    ctx.import = { runFile, runSkins, saveBeatmap, isRunning: () => importing };
  },
};
