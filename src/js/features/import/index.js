// Package import (spec §8.3, 工序⑧): .osz/.osk/.zip → backend
// import_package. Chart packs land in the app's own library (MD5-indexed;
// the song-select library merges them), skin packs into the osu! Skins
// folder (the next scan lists them). Shared by the drawer's 高级 button
// (features/settings) and drag-drop (features/drop) via ctx.import.

import { invoke, errorMessage, unwrap } from '../../core/ipc.js';
import store from '../../core/store.js';

let ctx = null;

async function runFile(path) {
  store.setStatus(window.I18N.t('status.importing'));
  try {
    const s = store.get();
    const report = unwrap(await invoke('import_package', {
      osuPath: s.osuPath || '',
      path,
      renderMode: s.renderMode,
    }));
    const detail = report.kind === 'skin'
      ? window.I18N.t('import.skin')
      : window.I18N.t('import.charts', { n: report.charts });
    store.setStatus(`${window.I18N.t('import.done')} · ${detail}`);
    // 皮肤列表自动出现 + 选曲库合并。刷新失败单独降级，不覆盖"导入成功"。
    // lazer 模式导入后像 lazer 一样选中新皮肤（放到 lazer 栈最上层）。
    try {
      await ctx.skins.refreshSkins();
      if (report.lazerId) ctx.skins.useLazerSkin(report.lazerId);
    } catch {
      store.setStatus(window.I18N.t('import.refreshFailed'));
    }
  } catch (e) {
    store.setStatus(errorMessage(e));
  }
}

export default {
  id: 'import',
  init(ctxRef) {
    ctx = ctxRef;
    ctx.import = { runFile };
  },
};
