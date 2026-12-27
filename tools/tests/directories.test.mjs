import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';

const element = () => ({ addEventListener() {}, setAttribute() {}, replaceChildren() {} });
globalThis.document = { getElementById: element, createElement: element };
globalThis.window = { I18N: { t: key => key }, __TAURI__: { core: {}, dialog: {} } };
const { default: settings } = await import('../../src/js/features/settings/index.js');

function setup() {
  const saved = [];
  const ui = {
    store, picked: 'folder', busy: false, refreshed: 0,
    skins: { refreshSkins() { ui.refreshed++; } },
    exporter: { isRunning: () => ui.busy },
  };
  window.__TAURI__.dialog.open = () => ui.picked;
  window.__TAURI__.core.invoke = (cmd, args) => {
    if (cmd === 'config_save') saved.push(args.patch);
    if (cmd === 'osu_detect_path') return { data: { path: null } };
    if (cmd === 'osu_resolve_path') return { data: { path: 'stable', adjusted: true } };
    if (cmd === 'lazer_resolve_path') {
      if (args.path === 'bad') return { success: false, error: 'invalid folder' };
      return { data: { path: args.path ?? 'detected' } };
    }
    return { data: {} };
  };
  store.set({ osuPath: 'old', lazerDataPath: 'manual', open: false });
  settings.init(ui);
  return { ui, saved, choose: ui.settings.chooseDirectory };
}

test('cancelled, invalid and undetected folders preserve both clients', async () => {
  const { ui, saved, choose } = setup();
  ui.picked = null;
  assert.equal(await choose('stable'), false);
  await assert.rejects(choose('stable', true), /recent\.notDetected/);
  ui.picked = 'bad';
  await assert.rejects(choose('lazer'), /invalid folder/);
  assert.deepEqual(saved, []);
  assert.equal(ui.refreshed, 0);
  assert.equal(store.get().osuPath, 'old');
  assert.equal(store.get().lazerDataPath, 'manual');
});

test('folder changes persist independently and queued exports keep the current lazer library', async () => {
  const { ui, saved, choose } = setup();
  await choose('stable');
  await choose('lazer');
  ui.busy = true;
  await assert.rejects(choose('lazer', true), /lazerDir\.exporting/);
  assert.equal(store.get().lazerDataPath, 'folder');
  ui.busy = false;
  await choose('lazer', true);
  assert.deepEqual(saved, [{ osu_path: 'stable' }, { lazer_data_path: 'folder' }, { lazer_data_path: null }]);
  assert.equal(store.get().osuPath, 'stable');
  assert.equal(store.get().lazerDataPath, null);
  assert.equal(ui.refreshed, 3);
});
