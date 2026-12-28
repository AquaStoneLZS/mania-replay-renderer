// Package import: .osz/.osk/.zip → backend import_package. Chart packs land in the app's own library (MD5-indexed;
// the song-select library merges them), skin packs into the osu! Skins
// folder (the next scan lists them). Shared by the drawer's import button
// (features/settings) and drag-drop (features/drop) via ctx.import.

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

async function runFile(path) {
  if (!beginImport()) return;
  const t = window.I18N.t;
  try {
    const s = store.get();
    const report = unwrap(await invoke('import_package', {
      osuPath: s.osuPath || '',
      path,
      renderMode: s.renderMode,
    }));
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
    ctx.import = { runFile, saveBeatmap, isRunning: () => importing };
  },
};
