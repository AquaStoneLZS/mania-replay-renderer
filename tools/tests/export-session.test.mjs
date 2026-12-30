import assert from 'node:assert/strict';
import test from 'node:test';
import store from '../../src/js/core/store.js';

const flush = () => new Promise(resolve => setImmediate(resolve));
class Element extends EventTarget {
  options = [];
  children = [];
  parts = {};
  dataset = {};
  style = {};
  disabled = false;
  open = false;
  get selectedIndex() { return this.options.findIndex(o => o.value === this.value); }
  replaceChildren(...options) { this.options = options; }
  querySelector(part) { return this.parts[part] ??= new Element(); }
  click() { if (!this.disabled) this.dispatchEvent(new Event('click')); }
  showModal() { this.open = true; }
  close() { this.open = false; }
  append(child) { this.children.push(child); }
  getAnimations() { return []; }
  setAttribute() {}
  scrollIntoView() {}
  remove() {}
  focus() {}
  blur() {}
}

globalThis.Option = class {
  constructor(text, value) { this.value = String(value); }
};
globalThis.fetch = async () => ({ json: async () => ({ '16:9': [1080] }) });

// Keep the store, export settings, request and Tauri bridge real. Control when
// the OS returns a path and when the queue acknowledges its hold on the pack.
async function setup(t) {
  const elements = {};
  const el = id => elements[id] ??= new Element();
  globalThis.document = { getElementById: el };
  el('export-card-template').content = { firstElementChild: { cloneNode: () => new Element() } };
  el('export-texture-mode').options = [{}];
  el('export-quality').options = [{}, {}];
  const ui = {
    start: el('export-start-btn'), cancel: el('export-dialog-cancel-btn'), modal: el('export-overlay'),
    error: el('export-settings-error'), cards: el('export-cards').children,
    picks: [], jobs: [], cancellations: [], skins: {}, settings: {},
    async open(pack) {
      store.set({ tempId: pack, osrPath: pack + '.osr', replayChartPath: pack + '.osu' });
      el('export-btn').click();
      await flush();
    },
    config: { success: true, data: { export_dir: 'videos' } },
    save: () => 'out.mp4',
    ack: { success: true },
  };
  globalThis.window = {
    I18N: { t: key => key },
    __TAURI__: {
      dialog: { save({ defaultPath }) { ui.picks.push(defaultPath); return ui.save(); } },
      core: {
        Channel: class {},
        async invoke(cmd, args) {
          if (cmd === 'config_load') return ui.config;
          if (cmd === 'export_start') { ui.jobs.push(args); return ui.ack; }
          if (cmd === 'export_cancel') {
            ui.cancellations.push(args.jobId);
            if (ui.cancelReply) return ui.cancelReply();
          }
          return { success: true };
        },
      },
    },
  };
  store.set({ exporting: false, open: true, sessionKind: 'replay', renderMode: 'stable' });
  const { default: feature } = await import('../../src/js/features/export/index.js?test=' + encodeURIComponent(t.name));
  feature.init({ store, skins: ui.skins, settings: ui.settings, transport: { stop() {} } });
  return ui;
}

test('closing settings while resolving a save path cannot export a released pack after reopening', async t => {
  const ui = await setup(t);
  await ui.open('first');
  const path = Promise.withResolvers();
  const config = ui.config;
  ui.config = path.promise;
  ui.start.click();
  ui.cancel.click();
  ui.config = config;
  await ui.open('second');
  path.resolve(config);
  await flush();
  assert.equal(ui.jobs.length, 0);
  assert.deepEqual(ui.picks, []);
  assert.equal(ui.modal.open, true);
  ui.start.click();
  await flush();
  assert.equal(ui.jobs[0].request.tempId, 'second');
});

test('a late picker error cannot overwrite or unlock a new picker', async t => {
  const ui = await setup(t);
  await ui.open('first');
  const first = Promise.withResolvers();
  ui.save = () => first.promise;
  ui.start.click();
  await flush();
  ui.cancel.click();
  await ui.open('second');
  const second = Promise.withResolvers();
  ui.save = () => second.promise;
  ui.start.click();
  await flush();
  first.reject(new Error('old picker error'));
  await flush();
  assert.equal(ui.error.textContent, '');
  assert.equal(ui.start.disabled, true);
  assert.equal(ui.picks.length, 2);
  second.resolve(null);
  await flush();
  assert.equal(ui.start.disabled, false);
  assert.equal(ui.modal.open, true);
  assert.equal(ui.jobs.length, 0);
  ui.save = () => 'retry.mp4';
  ui.start.click();
  await flush();
  assert.equal(ui.jobs[0].request.outPath, 'retry.mp4');
  assert.equal(ui.jobs[0].request.tempId, 'second');
});

test('Esc invalidates a picker even before the native close event arrives', async t => {
  const ui = await setup(t);
  await ui.open('first');
  const picker = Promise.withResolvers();
  ui.save = () => picker.promise;
  ui.start.click();
  await flush();
  ui.modal.close();
  picker.resolve('late.mp4');
  await flush();
  ui.modal.dispatchEvent(new Event('close'));
  assert.equal(ui.jobs.length, 0);
  assert.equal(store.get().exporting, false);
});

test('a failed enqueue can retry, holds the preview until acknowledged and cancels by job ID', async t => {
  const ui = await setup(t);
  await ui.open('first');
  ui.ack = { success: false, error: 'queue refused' };
  ui.start.click();
  await flush();
  assert.equal(ui.cards[0].dataset.phase, 'failed');
  assert.equal(store.get().exporting, false);
  await ui.open('first');
  const queued = Promise.withResolvers();
  ui.ack = queued.promise;
  ui.start.click();
  await flush();
  ui.cancel.click();
  assert.equal(ui.modal.dispatchEvent(new Event('cancel', { cancelable: true })), false);
  assert.equal(store.get().exporting, true);
  assert.equal(ui.modal.open, true);
  queued.resolve({ success: true });
  await flush();
  assert.equal(store.get().exporting, false);
  await ui.open('second');
  ui.start.click();
  await flush();
  const job = ui.jobs[1];
  assert.equal(job.request.tempId, 'first');
  assert.deepEqual(job.request.source, { kind: 'replay', osr: 'first.osr', chart: 'first.osu' });
  assert.equal(ui.jobs[2].request.tempId, 'second');
  ui.cards[1].querySelector('.export-x').click();
  assert.deepEqual(ui.cancellations, [job.jobId]);
  job.onEvent.onmessage({ kind: 'error', cancelled: true });
  assert.equal(ui.cards[1].hidden, true);
  assert.equal(ui.cards[2].dataset.phase, 'waiting');
});

test('a slower first presets read cannot reopen a dismissed second dialog', async t => {
  const ui = await setup(t);
  const first = Promise.withResolvers();
  const fetchPresets = fetch;
  t.mock.method(globalThis, 'fetch', () => first.promise, { times: 1 });
  await ui.open('first');
  await ui.open('first');
  assert.ok(ui.modal.open);
  ui.cancel.click();
  first.resolve(await fetchPresets());
  await flush();
  assert.equal(ui.modal.open, false);
  assert.equal(store.get().exporting, false);
});

test('font and directory writes settle before reading the new skin and scene', async t => {
  const ui = await setup(t);
  const config = Promise.withResolvers();
  const skin = Promise.withResolvers();
  ui.settings.settled = () => config.promise;
  await ui.open('first');
  assert.equal(ui.modal.open, false);
  ui.skins.settled = () => skin.promise;
  config.resolve();
  await flush();
  assert.equal(ui.modal.open, false);
  skin.resolve();
  await flush();
  assert.equal(ui.modal.open, true);
});

for (const phase of ['waiting', 'running']) {
  test(phase + ' cancellation can retry a rejected or unsuccessful command', async t => {
    const ui = await setup(t);
    await ui.open('first');
    ui.start.click();
    await flush();
    const job = ui.jobs[0];
    if (phase === 'running') job.onEvent.onmessage({ kind: 'preparing' });
    const button = ui.cards[0].querySelector('.export-x');
    ui.cancelReply = () => Promise.reject(new Error('IPC failed'));
    button.click();
    assert.equal(button.disabled, true);
    await flush();
    assert.equal(button.disabled, false);
    assert.match(store.get().status, /IPC failed/);
    ui.cancelReply = () => ({ success: false, error: 'refused' });
    button.click();
    await flush();
    assert.equal(button.disabled, false);
    assert.match(store.get().status, /refused/);
    ui.cancelReply = null;
    button.click();
    job.onEvent.onmessage({ kind: 'error', cancelled: true });
    await flush();
    assert.deepEqual(ui.cancellations, Array(3).fill(job.jobId));
    assert.equal(ui.cards[0].hidden, true);
  });
}

for (const event of [{ kind: 'finalizing' }, { kind: 'done', path: 'out.mp4', wall_s: 1 },
  { kind: 'error', message: 'failed' }, { kind: 'error', cancelled: true }]) {
  test('a late cancellation failure leaves ' + JSON.stringify(event) + ' alone', async t => {
    const ui = await setup(t);
    await ui.open('first');
    ui.start.click();
    await flush();
    const emit = ui.jobs[0].onEvent.onmessage;
    emit({ kind: 'preparing' });
    const pending = Promise.withResolvers();
    ui.cancelReply = () => pending.promise;
    const button = ui.cards[0].querySelector('.export-x');
    button.click();
    emit(event);
    const status = store.get().statusSeq;
    pending.reject(new Error('old failure'));
    await flush();
    assert.equal(store.get().statusSeq, status);
    if (event.cancelled) assert.equal(ui.cards[0].hidden, true);
    else assert.equal(button.disabled, event.kind === 'finalizing');
  });
}

test('lazer settings wait for the preview scene before freezing the export', async t => {
  const ui = await setup(t);
  store.set({ renderMode: 'lazer' });
  const ready = Promise.withResolvers();
  ui.skins.lazerSceneReady = () => ready.promise;
  await ui.open('first');
  assert.equal(ui.modal.open, false);
  assert.equal(store.get().exporting, false);
  ready.resolve();
  await flush();
  assert.equal(ui.modal.open, true);
  assert.equal(store.get().exporting, true);
});

test('a pack replaced during the lazer scene wait cannot open settings for its successor', async t => {
  const ui = await setup(t);
  store.set({ renderMode: 'lazer' });
  const ready = Promise.withResolvers();
  ui.skins.lazerSceneReady = () => ready.promise;
  await ui.open('first');
  store.set({ tempId: 'replacement' });
  ready.resolve();
  await flush();
  assert.equal(ui.modal.open, false);
  assert.equal(store.get().exporting, false);
});
