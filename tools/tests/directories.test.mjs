import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';

const element = () => ({
  addEventListener(event, fn) { this[event] = fn; },
  setAttribute(key, value) { this[key] = value; },
  replaceChildren(...children) { this.children = children; },
});
const nodes = new Map();
globalThis.document = {
  getElementById(id) {
    if (!nodes.has(id)) nodes.set(id, element());
    return nodes.get(id);
  },
  createElement: element,
};
globalThis.window = { I18N: { t: key => key }, __TAURI__: { core: {}, dialog: {} } };
const { default: settings } = await import('../../src/js/features/settings/index.js');

function setup(scene_font = null) {
  nodes.clear();
  const saved = [];
  const ui = {
    store, picked: 'folder', busy: false, refreshed: 0,
    reloads: [], volumeReads: [],
    skins: { refreshSkins() { ui.refreshed++; }, reload(reason) { ui.reloads.push(reason); } },
    exporter: { isRunning: () => ui.busy },
  };
  window.__TAURI__.dialog.open = () => ui.picked;
  window.__TAURI__.core.invoke = (cmd, args) => {
    if (cmd === 'config_load') return { data: { scene_font } };
    if (cmd === 'game_volumes') {
      const { osuPath, lazerDataPath } = store.get();
      ui.volumeReads.push([osuPath, lazerDataPath]);
      return { data: {
        stable: { master: osuPath === 'stable' ? 0.45 : 0.1 },
        lazer: { master: lazerDataPath === 'folder' ? 0.77 : 0.2 },
      } };
    }
    if (cmd === 'fonts_list') {
      const stable = store.get().osuPath === 'stable';
      return { data: { stable, default: stable ? 'Aller' : 'Segoe UI', families: [{ name: 'Segoe UI' }] } };
    }
    if (cmd === 'config_save') saved.push(args.patch);
    if (cmd === 'osu_detect_path') return { data: { path: null } };
    if (cmd === 'osu_resolve_path') return { data: { path: 'stable', adjusted: true } };
    if (cmd === 'lazer_resolve_path') {
      if (args.path === 'bad') return { success: false, error: 'invalid folder' };
      return { data: { path: args.path ?? 'detected' } };
    }
    return { data: {} };
  };
  store.set({ osuPath: 'old', lazerDataPath: 'manual', open: false, renderMode: 'stable' });
  settings.init(ui);
  return { ui, saved, choose: ui.settings.chooseDirectory };
}

test('startup and committed directory changes refresh both client mixes', async () => {
  const { ui, choose } = setup();
  await ui.settings.settled();
  assert.equal(store.get().volume, 0.1);
  await choose('stable');
  assert.equal(store.get().volume, 0.45);
  store.set({ renderMode: 'lazer' });
  assert.equal(store.get().volume, 0.2);
  await choose('lazer');
  assert.equal(store.get().volume, 0.77);
  await choose('lazer', true);
  assert.equal(store.get().volume, 0.2);
  assert.deepEqual(ui.volumeReads, [['old', 'manual'], ['stable', 'manual'], ['stable', 'folder'], ['stable', null]]);
});

test('automatic scene font follows the stable folder independently of built-in textures', async () => {
  const { ui, saved, choose } = setup();
  await new Promise(resolve => setImmediate(resolve));
  const select = nodes.get('scene-font-select');
  const hint = nodes.get('scene-font-hint');
  assert.deepEqual(select.children.map(o => o.value), ['', 'Segoe UI']);
  assert.equal(hint.textContent, 'sceneFont.allerHint');
  store.set({ open: true, stableSkinSource: 'builtin' });
  await choose('stable');
  assert.equal(hint.textContent, 'sceneFont.stableHint');
  assert.deepEqual(ui.reloads, ['defaults']);
  select.value = 'Segoe UI';
  await select.change();
  assert.equal(hint.hidden, true);
  assert.deepEqual(saved.at(-1), { scene_font: 'Segoe UI' });
  select.value = '';
  await select.change();
  assert.deepEqual(saved.at(-1), { scene_font: null });
  assert.equal(hint.hidden, false);
  assert.equal(hint.textContent, 'sceneFont.stableHint');
});

test('missing manual font falls back without overwriting the saved preference', async () => {
  const { saved, choose } = setup('Missing');
  await choose('stable');
  assert.equal(nodes.get('scene-font-select').value, 'Missing');
  assert.equal(nodes.get('scene-font-hint').textContent, 'sceneFont.fallback');
  assert.deepEqual(saved, [{ osu_path: 'stable' }]);
});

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
