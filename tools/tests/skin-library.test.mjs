import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { beginSessionRebuild, endSessionRebuild, sessionRebuildActive } from '../../src/js/core/session-gate.js';
import { replaceSession } from '../../src/js/core/preview-session.js';

function element() {
  return {
    hidden: true, value: '', children: [], classList: { add() {}, remove() {} },
    setAttribute(key, value) { this[key] = value; }, removeAttribute() {},
    addEventListener(event, fn) { this[event] = fn; },
    append(node) { this.children.push(node); },
    replaceChildren(...nodes) { this.children = nodes; },
    contains: () => false, focus() {}, scrollIntoView() {},
  };
}
const nodes = new Map();
function $(id) {
  if (!nodes.has(id)) nodes.set(id, element());
  return nodes.get(id);
}
globalThis.document = { getElementById: $, createElement: element, addEventListener() {} };
globalThis.window = { matchMedia: () => ({ matches: true }), I18N: { t: key => key }, __TAURI__: { core: {} } };
const flush = () => new Promise(resolve => setImmediate(resolve));

async function setup(skins) {
  nodes.clear();
  store.set({ renderMode: 'stable', skinStack: [], lazerSkinStack: null, chartPath: null, drawerOpen: false });
  const ctx = { store, drawer: { openTab(tab) { ctx.tab = tab; store.set({ drawerOpen: true }); } } };
  const calls = [];
  const local = ['Blue', 'Base', 'Red', 'Yellow'].map(name => ({ id: 'local:' + name, name, group: 'local' }));
  const stacks = { skin_stack: ['local:Blue', 'gone', 'local:Base'], lazer_skin_stack: ['lazer:old', 'lazer:lower'] };
  window.__TAURI__.core.invoke = async (cmd, args) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case 'config_load': return { data: stacks };
      case 'config_save': return { data: {} };
      case 'osu_detect_path': return { data: {} };
      case 'skins_list': return { data: { skins: local } };
      case 'lazer_skins_list': return { data: { skins: [
        ...['lazer:old', 'lazer:lower', 'import:copy'].map(id => ({ id, name: id, group: 'lazer' })),
        { id: 'stable:local:Blue', name: 'Blue', group: 'localFolder' },
        { id: 'stable:Green', name: 'Green', group: 'stable' },
      ] } };
      case 'lazer_skin_import_folder': return { data: { id: 'import:copy' } };
      default: throw new Error(cmd);
    }
  };
  skins.init(ctx);
  const unsubscribe = store.subscribe(skins.onState);
  await ctx.skins.initShell();
  return { ctx, calls, unsubscribe };
}

test('no stable: restore local layers, quick switch and import a local folder into the separate lazer stack', async () => {
  const { default: skins } = await import('../../src/js/features/skins/index.js');
  const { ctx, calls, unsubscribe } = await setup(skins);
  try {
    assert.deepEqual(calls.find(c => c.cmd === 'skins_list').args, { osuPath: '' });
    assert.deepEqual(ctx.skins.currentStack(), ['local:Blue', 'local:Base']);
    assert.equal($('skin-quick-name').textContent, 'Blue');
    $('skin-quick').click();
    $('skin-quick-list').children[0].click();
    await ctx.skins.settled();
    assert.deepEqual(ctx.skins.currentStack(), ['local:Red', 'local:Base']);
    assert.deepEqual(calls.at(-1).args.patch.skin_stack, ['local:Red', 'local:Base']);
    store.set({ renderMode: 'lazer' });
    await flush();
    $('skin-quick').click();
    const folder = $('skin-quick-list').children.find(row => row.children[0]?.textContent === 'Blue');
    assert.equal(folder.children[1].textContent, 'skins.group.localFolder');
    folder.click();
    await flush();
    assert.deepEqual(calls.find(c => c.cmd === 'lazer_skin_import_folder').args, { osuPath: '', folder: 'local:Blue' });
    assert.deepEqual(store.get().lazerSkinStack, ['import:copy', 'lazer:lower']);
    assert.deepEqual(ctx.skins.currentStack(), ['local:Red', 'local:Base']);
  } finally {
    unsubscribe();
  }
});

test('batch import highlights only this batch, without changing the stack or quick selection', async () => {
  const { default: skins } = await import('../../src/js/features/skins/index.js?batch');
  const { ctx, calls, unsubscribe } = await setup(skins);
  const available = $('skin-list');
  const enabled = $('skin-stack');
  const search = $('skin-search');
  const names = () => available.children.map(row => row.children[0].textContent);
  const highlighted = row => row.className.includes('is-imported');
  try {
    calls.length = 0;
    search.value = 'red';
    search.input();
    available.scrollTop = 80;
    ctx.skins.showImported(['local:Yellow', 'local:Base']);
    assert.equal(ctx.tab, 'skins');
    assert.equal(search.value, '');
    assert.equal(available.scrollTop, 0);
    assert.deepEqual(names(), ['Yellow', 'Red']);
    assert.deepEqual(available.children.map(highlighted), [true, false]);
    assert.deepEqual(enabled.children.map(highlighted), [false, true, false]);
    assert.deepEqual(ctx.skins.currentStack(), ['local:Blue', 'local:Base']);
    assert.equal($('skin-quick-name').textContent, 'Blue');
    assert.deepEqual(calls, []);
    search.value = 'e';
    search.input();
    assert.deepEqual(names(), ['Red', 'Yellow']);
    assert.ok(![...available.children, ...enabled.children].some(highlighted));

    ctx.skins.showImported(['local:Yellow']);
    store.set({ drawerOpen: false });
    ctx.drawer.openTab('skins');
    assert.deepEqual(names(), ['Red', 'Yellow']);
    assert.ok(!available.children.some(highlighted));

    store.set({ renderMode: 'lazer' });
    await flush();
    ctx.skins.showImported(['local:Blue', 'Green']);
    assert.deepEqual(names(), ['Blue', 'Green', 'import:copy']);
    assert.deepEqual(available.children.map(highlighted), [true, true, false]);
    assert.deepEqual(store.get().lazerSkinStack, ['lazer:old', 'lazer:lower']);
    available.children[0].mousedown({ preventDefault() {} });
    await flush();
    assert.equal(enabled.children[0].children[1].textContent, 'import:copy');
    assert.ok(highlighted(enabled.children[0]));
    assert.deepEqual(store.get().lazerSkinStack, ['lazer:old', 'lazer:lower']);
    $('settings-search').input();
    assert.ok(!enabled.children.some(highlighted));
    $('skin-revert').click({ currentTarget: { blur() {} } });
    assert.deepEqual(names(), ['import:copy', 'Blue', 'Green']);
    assert.ok(!available.children.some(highlighted));
  } finally {
    unsubscribe();
  }
});

test('combined opens prepare the target stack without side effects and publish once after success', async () => {
  const { default: skins } = await import('../../src/js/features/skins/index.js?combined');
  const { ctx, calls, unsubscribe } = await setup(skins);
  try {
    await ctx.skins.refreshSkins('lazer');
    assert.equal(calls.filter(c => c.cmd === 'lazer_skins_list').length, 1);
    calls.length = 0;
    const next = ctx.skins.stackForOpen('lazer', 'import:copy');
    assert.deepEqual(next, ['import:copy', 'lazer:lower']);
    assert.deepEqual(store.get().lazerSkinStack, ['lazer:old', 'lazer:lower']);
    assert.equal($('skin-quick-name').textContent, 'Blue');
    replaceSession({ setBgBrightness() {} }, null);
    store.set({ chartPath: 'chart', renderMode: 'lazer', lazerSkinStack: next });
    await flush();
    assert.equal($('skin-quick-name').textContent, 'import:copy');
    assert.deepEqual(calls, []);
    store.set({ chartPath: null });
    ctx.skins.useLazerSkin('import:added');
    assert.deepEqual(store.get().lazerSkinStack, ['import:added', 'import:copy', 'lazer:lower']);
    assert.deepEqual(ctx.skins.currentStack(), ['local:Blue', 'local:Base']);

    // Standalone picks defer their rebuild while another opener holds the
    // gate. The caller must be able to return immediately and release it.
    assert.equal(beginSessionRebuild(), true);
    try {
      assert.equal(ctx.skins.useStableSkin('local:Red'), undefined);
      await flush();
      assert.equal(sessionRebuildActive(), true);
    } finally {
      endSessionRebuild();
    }
    await ctx.skins.settled();
    assert.deepEqual(ctx.skins.currentStack(), ['local:Red', 'local:Base']);
    const stable = ctx.skins.stackForOpen('stable', 'local:Blue');
    assert.deepEqual(stable, ['local:Blue', 'local:Base']);
    assert.deepEqual(ctx.skins.currentStack(), ['local:Red', 'local:Base']);
    // These match the last published ids, before the standalone pick.
    store.set({ renderMode: 'stable', skinStack: stable });
    assert.deepEqual(ctx.skins.currentStack(), stable);
    assert.equal($('skin-quick-name').textContent, 'Blue');
  } finally {
    unsubscribe();
  }
});

test('closing settings after a joint open cannot restore the old draft top', async () => {
  const { default: skins } = await import('../../src/js/features/skins/index.js?draft');
  const { ctx, unsubscribe } = await setup(skins);
  try {
    ctx.drawer.openTab('skins');
    $('skin-list').children[0].mousedown({ preventDefault() {} });
    assert.equal($('skin-stack').children[0].children[1].textContent, 'Red');
    store.set({ skinStack: ctx.skins.stackForOpen('stable', 'local:Yellow') });
    ctx.skins.syncDraftTop('stable', 'local:Yellow');
    ctx.skins.applyDraft();
    await ctx.skins.settled();
    assert.deepEqual(ctx.skins.currentStack(), ['local:Yellow', 'local:Blue', 'local:Base']);

    // The existing top can also be a re-import of the same .osk.
    $('skin-list').children[0].mousedown({ preventDefault() {} });
    ctx.skins.syncDraftTop('stable', 'local:Yellow');
    assert.equal(ctx.skins.applyDraft(), false);
    assert.deepEqual(ctx.skins.currentStack(), ['local:Yellow', 'local:Blue', 'local:Base']);

    store.set({ renderMode: 'lazer' });
    await flush();
    const copy = $('skin-list').children.find(row => row.children[0]?.textContent === 'import:copy');
    copy.mousedown({ preventDefault() {} });
    ctx.skins.syncDraftTop('lazer', 'lazer:old');
    assert.equal(ctx.skins.applyDraft(), false);
    assert.deepEqual(store.get().lazerSkinStack, ['lazer:old', 'lazer:lower']);
  } finally {
    unsubscribe();
  }
});
