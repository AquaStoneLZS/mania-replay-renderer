import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import importer from '../../src/js/features/import/index.js';
import { movedPaths } from '../../src/js/features/settings/library.js';
import { localizeError } from '../../src/js/core/ipc.js';

globalThis.window = { I18N: { t: key => key }, __TAURI__: { core: {} } };

test('a move follows the loaded chart and audio across drives without rewriting sibling folders', () => {
  const state = {
    chartPath: 'd:/LIB/set/chart.osu',
    replayChartPath: 'D:\\Lib-old\\set\\chart.osu',
    audioPath: 'D:\\Lib\\set/song.ogg',
    osrPath: 'D:\\Lib\\session.osr',
  };
  assert.deepEqual(movedPaths(state, 'D:\\Lib\\', 'E:\\My Maps'), {
    chartPath: 'E:\\My Maps\\set\\chart.osu',
    audioPath: 'E:\\My Maps\\set\\song.ogg',
  });
  assert.deepEqual(movedPaths({ replayChartPath: '/old/set/chart.osu' }, '/old', '/new'),
    { replayChartPath: '/new/set/chart.osu' });
  assert.equal(localizeError('library: not-empty'), 'library.error.not-empty');
  assert.equal(localizeError('library: io: write'), 'library.error.io');
});

function setup(report) {
  const calls = [];
  const ui = {
    library: { refresh: () => calls.push('counts'), isChanging: () => false },
    recent: {
      libraryChanged: () => calls.push('invalidate'),
      openChart: path => { calls.push(path); return true; },
      showImported: hash => calls.push(hash),
    },
    skins: { refreshSkins: () => calls.push('skins'), useLazerSkin: id => calls.push(id) },
  };
  window.__TAURI__.core.invoke = async (cmd, args) => {
    assert.equal(cmd, 'import_package');
    assert.equal(args.osuPath, '');
    return { data: report };
  };
  store.set({ osuPath: null, exporting: false });
  importer.init(ui);
  return { ui, calls };
}

test('without a client, one difficulty opens Auto, several focus the set and zero leave the session alone', async () => {
  for (const [charts, expected] of [[1, ['counts', 'invalidate', 'chart']], [3, ['counts', 'hash']], [0, ['counts']]]) {
    const { ui, calls } = setup({ kind: 'chart', charts, chartPath: 'chart', focusMd5: 'hash' });
    await ui.import.runFile('pack.osz');
    assert.deepEqual(calls, expected);
    assert.equal(store.get().status, charts ? 'import.charts · import.saved' : 'import.noMania');
  }
});

test('a failed Auto load keeps the error, and a skin import only refreshes skins', async () => {
  const { ui } = setup({ kind: 'chart', charts: 1 });
  ui.recent.openChart = () => { store.setStatus('preview failed'); return false; };
  await ui.import.runFile('one.osz');
  assert.equal(store.get().status, 'preview failed');
  const skin = setup({ kind: 'skin', lazerId: 'lazer' });
  await skin.ui.import.runFile('skin.osk');
  assert.deepEqual(skin.calls, ['skins', 'lazer']);
});
