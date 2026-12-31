import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { beginSessionRebuild, endSessionRebuild } from '../../src/js/core/session-gate.js';

const tick = () => new Promise(resolve => setImmediate(resolve));
const nodes = new Map();
const element = () => ({
  addEventListener(name, handler) { this[name] = handler; },
  setAttribute(key, value) { this[key] = value; },
  replaceChildren(...children) { this.children = children; },
  blur() {},
});
globalThis.document = {
  getElementById(id) {
    if (!nodes.has(id)) nodes.set(id, element());
    return nodes.get(id);
  },
  createElement: element,
};
globalThis.window = { I18N: { t: key => key }, __TAURI__: { core: {}, dialog: {} } };
const { default: settings } = await import('../../src/js/features/settings/index.js');

async function setup() {
  nodes.clear();
  const writes = [], reloads = [];
  const ctx = {
    store, writes, reloads, config: { scene_font: 'First' },
    families: ['First', 'Second', 'Third'],
    skins: { refreshSkins() {}, reload(reason) { reloads.push(reason); } },
    exporter: { isRunning: () => false },
  };
  window.__TAURI__.dialog.open = () => 'new';
  window.__TAURI__.core.invoke = async (cmd, args) => {
    if (cmd === 'config_load') return { data: { ...ctx.config } };
    if (cmd === 'config_save') {
      writes.push(args.patch);
      await ctx.save?.(args.patch);
      Object.assign(ctx.config, args.patch);
    }
    if (cmd === 'fonts_list') {
      await ctx.read?.();
      return { data: { families: ctx.families.map(name => ({ name })) } };
    }
    if (cmd === 'fonts_import') return { data: await ctx.import() };
    if (cmd.endsWith('_resolve_path')) return { data: { path: args.path } };
    return { data: {} };
  };
  store.set({ status: '', osuPath: 'old', lazerDataPath: 'old', exporting: false, open: true,
    stableSkinSource: 'builtin', renderMode: 'stable', skinStack: ['custom'] });
  settings.init(ctx);
  await tick();
  return ctx;
}

function font(name) {
  const select = nodes.get('scene-font-select');
  select.value = name;
  return select.change();
}

test('failed font saves restore the persisted choice and allow another selection', async () => {
  const ctx = await setup();
  ctx.save = () => { throw new Error('write failed'); };
  await font('Second');
  assert.equal(nodes.get('scene-font-select').value, 'First');
  assert.match(store.get().status, /write failed/);
  assert.deepEqual(ctx.reloads, []);
  ctx.save = null;
  await font('Third');
  assert.equal(ctx.config.scene_font, 'Third');
  assert.deepEqual(ctx.reloads, ['defaults']);
});

test('font writes stay ordered and a superseded failure cannot undo the latest choice', async () => {
  const ctx = await setup();
  const pending = Promise.withResolvers();
  ctx.save = patch => patch.scene_font === 'Second' ? pending.promise : undefined;
  const first = font('Second');
  const last = font('Third');
  await tick();
  const calls = ctx.writes.length;
  pending.reject(new Error('obsolete failure'));
  await Promise.all([first, last]);
  assert.equal(calls, 1);
  assert.equal(ctx.config.scene_font, 'Third');
  assert.equal(nodes.get('scene-font-select').value, 'Third');
  assert.equal(store.get().status, '');
  assert.deepEqual(ctx.reloads, ['defaults']);
});

test('a late Aller import refreshes the list without overriding a newer manual choice', async () => {
  const ctx = await setup();
  const pending = Promise.withResolvers();
  ctx.import = () => pending.promise;
  const button = nodes.get('scene-font-import');
  const importing = button.click({ currentTarget: button });
  await tick();
  await font('Second');
  ctx.families.push('Aller');
  pending.resolve({ imported: [{ families: ['Aller'] }] });
  await importing;
  const select = nodes.get('scene-font-select');
  assert.equal(select.children.at(-1).value, 'Aller');
  assert.equal(select.value, 'Second');
  assert.equal(ctx.config.scene_font, 'Second');
  await button.click({ currentTarget: button });
  assert.equal(ctx.config.scene_font, 'Aller');
});

test('a superseded directory font list failure cannot overwrite the newer import result', async () => {
  const ctx = await setup();
  const pending = Promise.withResolvers();
  ctx.read = () => pending.promise;
  const directory = ctx.settings.chooseDirectory('stable');
  await tick();
  ctx.read = null;
  ctx.import = () => ({ imported: [{ families: ['Third'] }] });
  const button = nodes.get('scene-font-import');
  await button.click({ currentTarget: button });
  pending.reject(new Error('stale list'));
  await directory;
  assert.equal(store.get().status, 'sceneFont.done');
});

test('a late import failure cannot replace a newer import result', async () => {
  const ctx = await setup();
  const pending = Promise.withResolvers();
  ctx.import = () => pending.promise;
  const button = nodes.get('scene-font-import');
  const old = button.click({ currentTarget: button });
  await tick();
  ctx.import = () => ({ imported: [{ families: ['Third'] }] });
  await button.click({ currentTarget: button });
  pending.reject(new Error('stale import'));
  await old;
  assert.equal(store.get().status, 'sceneFont.done');
  assert.equal(ctx.settings.isChanging(), false);
});

test('a font picker confirmed during export cannot import or change fonts', async () => {
  const ctx = await setup();
  const button = nodes.get('scene-font-import');
  let imports = 0;
  ctx.import = () => { imports++; return { imported: [] }; };
  const opening = button.click({ currentTarget: button });
  store.set({ exporting: true });
  await opening;
  assert.equal(imports, 0);
  assert.match(store.get().status, /settings.exporting/);
  assert.deepEqual(ctx.writes, []);
});

test('switching stable roots reloads custom skins even with built-in defaults and pinned text', async () => {
  const ctx = await setup();
  await ctx.settings.chooseDirectory('stable');
  assert.deepEqual(ctx.reloads, ['defaults']);
  assert.equal(store.get().osuPath, 'new');
});

test('a root change during the first open queues a rebuild behind the session gate', async () => {
  const ctx = await setup();
  store.set({ open: false });
  assert.ok(beginSessionRebuild());
  try {
    await ctx.settings.chooseDirectory('stable');
    assert.deepEqual(ctx.reloads, ['defaults']);
  } finally {
    endSessionRebuild();
  }
});

test('a picker returning after export settings open cannot redirect the active lazer folder', async () => {
  const ctx = await setup();
  const picker = Promise.withResolvers();
  window.__TAURI__.dialog.open = () => picker.promise;
  const result = ctx.settings.chooseDirectory('lazer');
  store.set({ exporting: true });
  picker.resolve('new');
  await assert.rejects(result, /settings.exporting/);
  assert.equal(store.get().lazerDataPath, 'old');
  assert.deepEqual(ctx.writes, []);
});

test('a queued export starting before a picker returns keeps its lazer data folder', async () => {
  const ctx = await setup();
  const picker = Promise.withResolvers();
  window.__TAURI__.dialog.open = () => picker.promise;
  const result = ctx.settings.chooseDirectory('lazer');
  ctx.exporter.isRunning = () => true;
  picker.resolve('new');
  await assert.rejects(result, /lazerDir.exporting/);
  assert.equal(store.get().lazerDataPath, 'old');
  assert.deepEqual(ctx.writes, []);
  assert.equal(ctx.settings.isChanging(), false);
});

test('export waits for saves and rebuilds but not an unconfirmed directory picker', async () => {
  const ctx = await setup();
  const picker = Promise.withResolvers();
  window.__TAURI__.dialog.open = () => picker.promise;
  const result = ctx.settings.chooseDirectory('stable');
  const picking = ctx.settings.isChanging?.();
  picker.resolve(null);
  assert.equal(await result, false);
  assert.equal(picking, false);
  const save = Promise.withResolvers(), reload = Promise.withResolvers();
  ctx.save = () => save.promise;
  ctx.skins.reload = () => reload.promise;
  const change = font('Second');
  assert.equal(ctx.settings.isChanging(), true);
  let settled = false;
  const wait = ctx.settings.settled().then(() => { settled = true; });
  save.resolve();
  await tick();
  assert.equal(settled, false);
  reload.resolve();
  await Promise.all([change, wait]);
  assert.equal(ctx.settings.isChanging(), false);
});
