import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import store from '../../src/js/core/store.js';
import { sessionRebuildActive } from '../../src/js/core/session-gate.js';
import { routeFiles } from '../../src/js/features/drop/files.js';
import sfx from '../../src/js/core/sfx.js';
import importer from '../../src/js/features/import/index.js';

test('one replay claims all candidates regardless of order, standalone packages still import', () => {
  const paths = ['a.osu', 'b.OSZ', 'song.v2', 'c.zip'];
  for (const batch of [['x.OSR', ...paths], [...paths, 'x.OSR']]) {
    assert.deepEqual(routeFiles(batch), { replay: { osrPath: 'x.OSR', recent: null }, paths });
  }
  const pending = { osrPath: 'lazer-file' };
  assert.deepEqual(routeFiles(['folder'], pending), { replay: pending, paths: ['folder'] });
  assert.deepEqual(routeFiles(['x.osz'], pending), { replay: pending, paths: ['x.osz'] });
  assert.deepEqual(routeFiles(['x.osz']), { pkg: 'x.osz' });
  assert.deepEqual(routeFiles(['x.OSU']), { chart: 'x.OSU' });
  assert.equal(routeFiles(['a.osr', 'b.osr']).error, 'drop.multiReplay');
  const skins = ['b.osk', 'a.OSK'];
  const replay = { osrPath: 'a.osr', recent: null, skins };
  assert.deepEqual(routeFiles([...skins, 'a.osr', 'a.osz']), { replay, paths: ['a.osz'] });
  assert.deepEqual(routeFiles(['a.osu'], replay), { replay, paths: ['a.osu'] });
  assert.deepEqual(routeFiles(skins), { skins });
  assert.equal(routeFiles(['a.osu', 'b.osk']).error, 'drop.single');
  assert.equal(routeFiles(['x.7z'], pending).error, 'import.sevenz');
});

// Drive the real drop, gate, progress, IPC and store code. Only the native
// event sources and the renderer/audio boundary are replaced.
const elements = new Map();
function el(id) {
  if (!elements.has(id)) elements.set(id, {
    style: {}, classList: { add() {}, remove() {}, toggle() {} }, setAttribute() {},
    animate() { this.animations = (this.animations || 0) + 1; },
    addEventListener(name, handler) { this[name] = handler; },
    showModal() { this.open = true; }, close() { this.open = false; },
  });
  return elements.get(id);
}
const flush = () => new Promise(resolve => setImmediate(resolve));
const calls = [];
let drag, prepare, picked, load, reads;
globalThis.document = { getElementById: el };
globalThis.requestAnimationFrame = () => 1;
globalThis.cancelAnimationFrame = () => {};
globalThis.window = {
  I18N: { t: key => key }, addEventListener() {}, clearTimeout, matchMedia: () => ({}),
  __TAURI__: {
    webview: { getCurrentWebview: () => ({ onDragDropEvent: fn => { drag = fn; } }) },
    dialog: { open: options => picked(options) },
    core: { invoke(cmd, args) {
      calls.push({ cmd, args });
      return cmd === 'prepare_replay' ? prepare(args) : { success: true };
    } },
  },
};
globalThis.load = (_, source) => load(source);
globalThis.waitReads = id => reads?.(id);
globalThis.publishSession = store.set;
const hooks = registerHooks({
  load(url, context, next) {
    if (url.endsWith('/core/preview-audio.js')) {
      return { format: 'module', shortCircuit: true, source: 'export const waitSongReads = globalThis.waitReads;' };
    }
    if (!url.endsWith('/core/loop.js')) return next(url, context);
    return { format: 'module', shortCircuit: true, source: `
      export const loadPreviewData = globalThis.load;
      export const createAutoPreview = () => ({ meta: () => ({}), setRenderMode() {}, setBgBrightness() {} });
      export const createReplayPreview = createAutoPreview;
      export function ensureWasm() {}
      export function warmSceneFonts() {}
      export function getSession() {}
      export function setSession(next, patch) { globalThis.publishSession(patch); }
      export function setScoreMode() {}
      export function kickDeferredLoad() {}
      export function setBufferBackground() {}
      export function lazerSceneReady() {}
    ` };
  },
});
const { default: drop } = await import('../../src/js/features/drop/index.js');
hooks.deregister();
const ctx = {
  store, skins: { settled() {}, currentStack: () => [] },
  transport: { stop: () => store.set({ playing: false }), render() {} },
  gpu: { switchToGpu() {} },
  library: { isChanging: () => false },
  import: { isRunning: () => false, runFile: args => calls.push({ cmd: 'import', args }) },
};
drop.init(ctx);
const dialog = el('match-dialog');
const args = cmd => calls.filter(call => call.cmd === cmd).map(call => call.args);
const send = (...paths) => {
  drag({ payload: { type: 'drop', paths } });
  return flush();
};
const retry = code => ({ success: false, code, error: 'backend detail' });

test('a pending replay keeps the old preview paused, ignores stale pickers and can retry locally', async () => {
  store.set({ open: true, osrPath: 'old', nowMs: 4567, playing: true, tempId: 'old-pack' });
  prepare = () => retry('missing');
  await send('new.osr');
  assert.equal(dialog.open, true);
  assert.equal(sessionRebuildActive(), false);
  assert.equal(el('match-reason').textContent, 'match.missing');
  prepare = () => retry('mismatch');
  await send('wrong.osz');
  assert.equal(el('match-reason').textContent, 'match.mismatch');
  assert.deepEqual(args('import'), []);
  el('match-local').click();
  await flush();
  assert.deepEqual(args('prepare_replay').at(-1), { osrPath: 'new.osr', paths: [] });
  const stale = Promise.withResolvers();
  picked = () => stale.promise;
  el('match-files').click();
  el('match-cancel').click();
  stale.resolve(['stale.osz']);
  await flush();
  assert.equal(dialog.open, false);
  assert.equal(args('prepare_replay').length, 3);
  assert.deepEqual(args('import'), []);
  assert.deepEqual(args('release_beatmap'), []);
  const s = store.get();
  assert.deepEqual([s.osrPath, s.nowMs, s.playing, s.tempId], ['old', 4567, false, 'old-pack']);
});

test('a replacement replay wins over a stale folder pick and a damaged replay never prompts for a map', async () => {
  calls.length = 0;
  prepare = () => retry('unavailable');
  await send('first.osr');
  const stale = Promise.withResolvers();
  picked = () => stale.promise;
  el('match-folder').click();
  await send('second.osr');
  stale.resolve('stale-folder');
  await flush();
  assert.equal(el('match-replay').textContent, 'second.osr');
  assert.equal(args('prepare_replay').length, 2);
  dialog.cancel();
  prepare = () => ({ success: false, error: 'replay parse failed: EOF' });
  await send('invalid.osr');
  assert.equal(dialog.open, false);
  assert.match(store.get().status, /error.invalidReplay/);
});

test('multi-select and folder retry send all candidates; cancel invalidates a pending skin wait', async () => {
  calls.length = 0;
  prepare = () => retry('package');
  let options;
  picked = value => { options = value; return ['x.osz', 'x.osr', 'y.osu']; };
  el('open-replay-btn').click();
  await flush();
  assert.equal(options.multiple, true);
  assert.deepEqual(args('prepare_replay')[0], { osrPath: 'x.osr', paths: ['x.osz', 'y.osu'] });
  assert.equal(el('match-reason').textContent, 'match.package');
  prepare = () => retry('no_mania');
  picked = value => { options = value; return 'folder.osr'; };
  el('match-folder').click();
  await flush();
  assert.equal(options.directory, true);
  assert.deepEqual(args('prepare_replay')[1], { osrPath: 'x.osr', paths: ['folder.osr'] });
  assert.equal(el('match-reason').textContent, 'match.no_mania');
  const skin = Promise.withResolvers();
  ctx.skins.settled = () => skin.promise;
  await send('new.osz');
  dialog.cancel();
  skin.resolve();
  await flush();
  assert.equal(args('prepare_replay').length, 2);
  assert.deepEqual(args('import'), []);
  await send('standalone.osz');
  assert.deepEqual(args('import'), ['standalone.osz']);
});

test('candidate failure releases only the candidate, competing drops cannot open during a load', async () => {
  calls.length = 0;
  store.set({ osrPath: 'old', tempId: 'old-pack' });
  const wait = Promise.withResolvers();
  prepare = () => wait.promise;
  load = () => { throw new Error('preview failed'); };
  await send('new.osr', 'new.zip');
  await send('other.osr');
  assert.equal(args('prepare_replay').length, 1);
  wait.resolve({ success: true, data: { chartPath: 'one.osu', tempId: 'failed' } });
  await flush();
  assert.deepEqual(args('release_beatmap'), [{ tempId: 'failed' }]);
  assert.equal(store.get().osrPath, 'old');
  assert.equal(sessionRebuildActive(), false);
});

test('recent replay, Auto and back share the matched source; retirement waits for audio reads', async () => {
  calls.length = 0;
  store.set({ osrPath: 'old', tempId: 'old-pack' });
  const audio = Promise.withResolvers();
  reads = id => id === 'old-pack' ? audio.promise : undefined;
  const recent = { replayPath: 'no-extension', beatmap: { title: 'Song', version: 'Hard' } };
  prepare = () => retry('missing');
  await ctx.sessions.openRecentReplay(recent.replayPath, recent);
  assert.equal(el('match-replay').textContent, 'Song [Hard]');
  const sources = [];
  prepare = () => ({ success: true, data: { chartPath: 'exact.osu', tempId: 'live' } });
  load = source => {
    sources.push(source);
    if (sources.length === 3) store.set({ tempSaved: true });
    return { data: { images: {}, audio_missing: true, audio_path: 'missing' } };
  };
  await send('ok.osz');
  assert.equal(dialog.open, false);
  assert.equal(store.get().tempId, 'live');
  assert.equal(store.get().audioPath, null);
  assert.equal(store.get().audioMissing, true);
  assert.deepEqual(args('release_beatmap'), []);
  audio.resolve();
  await flush();
  await ctx.sessions.openAutoSession('exact.osu', false, 1, true);
  await ctx.sessions.openReplay('no-extension', true);
  assert.equal(store.get().recentReplay, recent);
  assert.equal(store.get().tempSaved, true);
  const replay = { osrPath: 'no-extension', replayChartPath: 'exact.osu', tempId: 'live' };
  assert.deepEqual(sources, [replay, { chartPath: 'exact.osu', rate: 1, tempId: 'live' }, replay]);
  assert.equal(args('prepare_replay').length, 2);
  assert.deepEqual(args('release_beatmap'), [{ tempId: 'old-pack' }]);
  await send('other.osu');
  assert.equal(store.get().tempId, null);
  assert.equal(store.get().tempSaved, false);
  assert.deepEqual(args('release_beatmap').at(-1), { tempId: 'live' });
});

test('skin import waits for a match, cancel retires the pack, and only a single skin replaces the top', async () => {
  calls.length = 0;
  store.set({ osrPath: 'old', tempId: 'old-pack', renderMode: 'stable', lazerInstalled: true });
  let result = null;
  ctx.import.runSkins = (paths, mode) => { calls.push({ cmd: 'skins', args: [paths, mode] }); return result; };
  ctx.skins.currentStack = () => ['top', 'lower'];
  ctx.skins.stackForOpen = (mode, id) => [id, 'lower'];
  ctx.skins.syncDraftTop = (...args) => calls.push({ cmd: 'draft', args });
  ctx.skins.showImported = ids => calls.push({ cmd: 'show', args: ids });
  prepare = () => retry('mismatch');
  await send('r.osr', 'case.osk', 'wrong.osu');
  assert.deepEqual(args('skins'), []);
  prepare = () => ({ data: { chartPath: 'match.osu', tempId: 'candidate', scoreMode: 'lazer' } });
  await send('ok.osz');
  assert.deepEqual(args('skins'), [[['case.osk'], 'lazer']]);
  assert.deepEqual(args('release_beatmap'), [{ tempId: 'candidate' }]);
  assert.equal(store.get().osrPath, 'old');
  assert.equal(store.get().tempId, 'old-pack');
  assert.equal(sessionRebuildActive(), false);
  load = () => ({ data: { images: {}, score_mode: 'lazer' } });
  result = { ids: ['local:blue'], selected: 'import:blue' };
  await send('r.osr', 'case.osk', 'ok.osz');
  assert.equal(store.get().renderMode, 'lazer');
  assert.deepEqual(store.get().lazerSkinStack, ['import:blue', 'lower']);
  assert.deepEqual(args('config_save').at(-1).patch.lazer_skin_stack, ['import:blue', 'lower']);
  store.set({ lazerInstalled: false });
  result.selected = 'local:blue';
  await send('r.osr', 'case.osk');
  assert.deepEqual(args('skins').at(-1), [['case.osk'], 'stable']);
  assert.deepEqual(store.get().skinStack, ['local:blue', 'lower']);
  result = { ids: ['local:blue', 'red'], selected: null };
  await send('r.osr', 'case.osk', 'red.osk');
  assert.deepEqual(store.get().skinStack, ['top', 'lower']);
  assert.deepEqual(args('show'), [result.ids]);
  assert.deepEqual(args('draft'), [['lazer', 'import:blue'], ['stable', 'local:blue']]);
});

test('drag, matching and save cues follow the sound and reduced motion settings', async () => {
  const played = [];
  const cues = ['UI/default-hover', 'UI/dialog-pop-in', 'UI/dialog-pop-out',
    'UI/notification-error', 'SongSelect/confirm-selection', 'UI/notification-done'];
  const samples = Object.fromEntries(cues.map(name => [name, btoa(name)]));
  globalThis.AudioContext = class {
    state = 'running';
    createGain() { return { gain: {}, connect() {} }; }
    decodeAudioData(bytes) { return new TextDecoder().decode(bytes); }
    createBufferSource() {
      return { playbackRate: {}, connect() {}, start() { played.push(this.buffer); } };
    }
  };
  document.addEventListener = () => {};
  let saveOK = false;
  const previous = window.__TAURI__.core.invoke;
  window.__TAURI__.core.invoke = (cmd, args) => {
    if (cmd === 'lazer_ui_samples') return { data: { samples } };
    if (cmd === 'save_beatmap') return { success: saveOK, error: 'library: io' };
    return previous(cmd, args);
  };
  sfx.init();
  await flush();
  store.set({ uiSounds: true, uiVolume: 0.25 });
  for (const type of ['enter', 'over', 'over']) drag({ payload: { type } });
  prepare = () => retry('missing');
  await send('new.osr');
  dialog.cancel();
  assert.deepEqual(played, cues.slice(0, 3));

  const reason = el('match-reason');
  const before = reason.animations || 0;
  prepare = () => retry('mismatch');
  await send('new.osr', 'wrong.osz');
  assert.equal(reason.animations, before + 1);
  window.matchMedia = () => ({ matches: true });
  await send('wrong.osz');
  assert.equal(reason.animations, before + 1);
  prepare = () => ({ data: { chartPath: 'match.osu', tempId: 'matched' } });
  load = () => ({ data: { images: {} } });
  await send('match.osz');
  assert.deepEqual(played.slice(3), [cues[3], cues[3], cues[4]]);

  const ui = { library: { isChanging: () => false, refresh() {} }, recent: { libraryChanged() {} } };
  importer.init(ui);
  await ui.import.saveBeatmap();
  saveOK = true;
  await ui.import.saveBeatmap();
  assert.deepEqual(played.slice(6), [cues[3], cues[5]]);

  played.length = 0;
  prepare = () => retry('missing');
  store.set({ uiSounds: false });
  await send('silent.osr');
  store.set({ uiSounds: true, uiVolume: 0 });
  dialog.cancel();
  assert.deepEqual(played, []);
});
