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
    assert.ok(args.path);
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
  store.set({ renderMode: 'lazer' });
  await skin.ui.import.runFile('skin.osk');
  assert.deepEqual(skin.calls, ['skins', 'lazer']);
});

test('traditional packs ask once before writing, support cancellation and default to local without stable', async () => {
  const { ui, calls } = setup({});
  const modal = {
    showModal() { calls.push('choose'); },
    addEventListener(_, close) { this.close = close; },
  };
  globalThis.document = { getElementById: () => modal };
  ui.skins.useStableSkin = id => calls.push(id);
  ui.skins.showImported = ids => calls.push(ids);
  for (const destination of [null, '', 'stable', 'renderer']) {
    calls.length = 0;
    store.set({ renderMode: 'stable', osuPath: destination === null ? null : 'client' });
    const names = destination === null ? ['Blue'] : ['Blue', 'Blue'];
    const ids = destination === 'stable' ? ['Blue', 'Blue (1)'] : names.map((_, i) => 'local:Blue' + i);
    window.__TAURI__.core.invoke = async (cmd, args) => {
      calls.push(cmd);
      if (cmd === 'inspect_skin_import') return { data: { names, stable: !!args.osuPath } };
      calls.push(args.destination, args.expected);
      return { data: { ids } };
    };
    const pending = ui.import.runFile('skin.osk');
    if (destination !== null) {
      await new Promise(resolve => setImmediate(resolve));
      assert.deepEqual(calls, ['inspect_skin_import', 'choose']);
      assert.equal(modal.returnValue, '');
      assert.equal(modal.textContent, 'Blue · Blue');
      modal.returnValue = destination;
      modal.close();
    }
    await pending;
    assert.equal(ui.import.isRunning(), false);
    if (destination === '') assert.equal(calls.length, 2);
    else assert.deepEqual(calls.slice(-5), ['install_skin_import', destination || 'renderer', names, 'skins',
      ids.length === 1 ? ids[0] : ids]);
  }
});

test('saving a pack stays in the preview, allows retry and ignores stale completion', async () => {
  const { ui, calls } = setup({});
  const session = { tempId: 'p1', tempSaved: false, replayChartPath: 'cache/map.osu', nowMs: 7500 };
  store.set(session);
  window.__TAURI__.core.invoke = async () => ({ success: false, error: 'library: io' });
  await ui.import.saveBeatmap();
  assert.equal(store.get().tempSaved, false);
  assert.equal(ui.import.isRunning(), false);
  let finish;
  window.__TAURI__.core.invoke = (cmd, args) => {
    assert.equal(cmd, 'save_beatmap');
    assert.equal(args.tempId, 'p1');
    return new Promise(resolve => { finish = () => resolve({ data: { charts: 2 } }); });
  };
  const saving = ui.import.saveBeatmap();
  assert.equal(ui.import.isRunning(), true);
  await ui.import.saveBeatmap();
  store.set({ tempId: 'p2' });
  finish();
  await saving;
  assert.equal(store.get().tempSaved, false);
  store.set(session);
  const retry = ui.import.saveBeatmap();
  finish();
  await retry;
  assert.equal(store.get().tempSaved, true);
  assert.equal(store.get().replayChartPath, session.replayChartPath);
  assert.equal(store.get().nowMs, session.nowMs);
  await ui.import.saveBeatmap();
  assert.deepEqual(calls, ['counts', 'invalidate', 'counts', 'invalidate']);
});

test('joint lazer imports copy only the selected traditional folder and leave activation to the opener', async () => {
  const { ui, calls } = setup({});
  store.set({ renderMode: 'stable' });
  const events = [];
  window.__TAURI__.core.invoke = async (cmd, args) => {
    events.push([cmd, args]);
    if (cmd === 'inspect_skin_import') return { data: { names: ['Blue'], stable: false } };
    if (cmd === 'install_skin_import') return { data: { ids: ['local:Blue'] } };
    return { data: { id: 'import:copy' } };
  };
  const result = await ui.import.runSkins(['blue.osk'], 'lazer');
  assert.deepEqual(result, { ids: ['local:Blue'], selected: 'import:copy' });
  assert.deepEqual(events.at(-1), ['lazer_skin_import_folder', { osuPath: '', folder: 'local:Blue' }]);
  assert.deepEqual(calls, ['skins']);
});
