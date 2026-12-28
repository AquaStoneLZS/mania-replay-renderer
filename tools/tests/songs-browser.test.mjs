import assert from 'node:assert/strict';
import test from 'node:test';
import { createSongs } from '../../src/js/features/recent/songs.js';
import { chartQuery, createFilters } from '../../src/js/features/recent/filters.js';

function element(value = '') {
  return {
    value, children: [], classList: { add() {}, remove() {} }, style: { setProperty() {} },
    addEventListener(name, fn) { this[name] = fn; },
    setAttribute(key, value) { this[key] = value; },
    append(...items) { this.children.push(...items); },
    replaceChildren(...items) { this.children = items; },
    get firstElementChild() { return this.children[0]; },
    focus() { this.focused = true; },
    scrollIntoView() { this.visible = true; },
  };
}

function setup() {
  const controls = Object.fromEntries(['tools', 'source', 'sort', 'refresh', 'prev', 'next', 'page'].map(key =>
    [key, element({ source: 'all', sort: 'title' }[key])]));
  controls.tools.hidden = true;
  const calls = [];
  const ui = {
    controls, calls, list: element(), notes: element(), count: element(),
    thumbObserver: { disconnect() {} }, clearThumbs() {}, background: element, foldAway() {},
    open(path) { ui.path = path; },
    reply(cmd, { query }) {
      if (cmd === 'song_diffs') {
        return { diffs: [{ keys: 4, version: 'Easy', sources: ['imported'], chart_path: 'easy.osu' }] };
      }
      return {
        total: 101, offset: query.focusMd5 ? 100 : query.offset, errors: [],
        focusFolder: query.focusMd5 ? 'group' : null,
        sets: [{ folder: 'group', md5: 'id', keys: [4, 7], sources: ['imported'], count: 2 }],
      };
    },
  };
  globalThis.document = { getElementById: id => controls[id.slice('songs-'.length)], createElement: element };
  globalThis.window = {
    I18N: { t: key => key }, matchMedia: () => ({ matches: true }),
    __TAURI__: { core: { async invoke(cmd, args) {
      calls.push({ cmd, ...args });
      return { data: await ui.reply(cmd, args) };
    } } },
  };
  ui.songs = createSongs(ui);
  return ui;
}

test('panel conditions compose with free text and preserve a zero rating', () => {
  assert.equal(chartQuery({ text: ' 10 ', keys: '4', min: '0', max: '5.51', unknown: true }),
    '10 keys=4 stars>=0 stars<=5.51 stars=?');
  assert.equal(chartQuery({ text: ' SR>5 ', unknown: true }), 'SR>5');
  assert.equal(chartQuery({ text: '', min: '5' }), 'stars>=5');
});

test('each tab retains its own filters, and import clears only the beatmap tab', () => {
  const controls = new Map();
  const get = id => {
    if (!controls.has(id)) controls.set(id, element());
    return controls.get(id);
  };
  globalThis.document = { getElementById: get, createElement: element };
  globalThis.window = { I18N: { t: key => key } };
  const input = element('Reform');
  const panel = get('chart-filters');
  const min = get('chart-min');
  const max = get('chart-max');
  const keys = get('chart-keys');
  min.validity = max.validity = { valid: true };
  const filters = createFilters(input, () => {});
  keys.value = '4';
  min.value = '5';
  min.valueAsNumber = 5;
  panel.input();
  assert.equal(filters.query(), 'Reform keys=4 stars>=5');
  max.value = '3';
  max.valueAsNumber = 3;
  panel.input();
  assert.equal(get('chart-range-error').hidden, false);
  assert.equal(filters.query(), 'Reform keys=4 stars>=5');
  filters.switchTo(true);
  assert.equal(filters.query(), '');
  input.value = 'Regular';
  keys.value = '7';
  min.valueAsNumber = max.valueAsNumber = NaN;
  panel.input();
  assert.equal(filters.query(), 'Regular keys=7');
  filters.switchTo(true, true);
  assert.equal(filters.query(), '');
  filters.switchTo(false);
  assert.equal(filters.query(), 'Reform keys=4 stars>=5');
  get('chart-reset').click();
  assert.equal(filters.query(), 'Reform');
});

test('the library is lazy and requests only a page, filtering from page one', async () => {
  const { songs, controls, calls } = setup();
  songs.invalidate();
  assert.equal(calls.length, 0);
  await songs.show();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].query.refresh, true);
  assert.equal(controls.prev.disabled, true);
  await controls.next.click();
  assert.equal(calls.at(-1).query.offset, 50);
  assert.equal(controls.page.textContent, '2 / 3');
  controls.source.value = 'external';
  controls.sort.value = 'creator';
  await songs.setSearch(chartQuery({ text: 'wip', keys: '7' }));
  const { source, sort, search, offset, limit, refresh } = calls.at(-1).query;
  assert.deepEqual([source, sort, search, offset, limit, refresh], ['external', 'creator', 'wip keys=7', 0, 50, false]);
  assert.ok(calls.every(c => c.cmd === 'songs_list'));
});

test('import clears unrelated filters, jumps to the correct page and opens the chosen difficulty', async () => {
  const ui = setup();
  const { songs, controls, calls, list } = ui;
  await songs.show();
  controls.source.value = 'lazer';
  await songs.setSearch('other keys=9 stars>=6');
  await songs.show('new');
  const { source, search, focusMd5, refresh } = calls.at(-2).query;
  assert.deepEqual([source, search, focusMd5, refresh], ['imported', '', 'new', true]);
  assert.equal(controls.page.textContent, '3 / 3');
  assert.equal(controls.next.disabled, true);
  assert.equal(calls.at(-1).cmd, 'song_diffs');
  assert.equal(calls.at(-1).folder, 'group');
  assert.equal(calls.at(-1).query.refresh, false);
  const [card, rows] = list.firstElementChild.children;
  assert.equal(card['aria-expanded'], 'true');
  assert.equal(card.focused, true);
  assert.equal(ui.path, undefined);
  rows.firstElementChild.click();
  assert.equal(ui.path, 'easy.osu');
});

test('slow results cannot replace a newer search or the recent replay tab', async () => {
  const ui = setup();
  const { songs, list } = ui;
  let finish;
  const normal = ui.reply;
  ui.reply = (cmd, args) => args.query.search === 'slow'
    ? new Promise(resolve => { finish = () => resolve({ sets: [], offset: 0, total: 0, errors: [] }); })
    : normal(cmd, args);
  await songs.show();
  const first = songs.setSearch('slow');
  await songs.setSearch('new');
  const results = list.firstElementChild;
  finish();
  await first;
  assert.equal(list.firstElementChild, results);
  const second = songs.setSearch('slow');
  songs.hide();
  list.replaceChildren('recent');
  finish();
  await second;
  assert.equal(list.firstElementChild, 'recent');
});

test('a source error still allows browsing readable sets and a collapsed group stays closed', async () => {
  const ui = setup();
  const { songs, notes, list } = ui;
  const normal = ui.reply;
  let finish;
  ui.reply = (cmd, args) => cmd === 'song_diffs'
    ? new Promise(resolve => { finish = () => resolve(normal(cmd, args)); })
    : { ...normal(cmd, args), errors: ['external'] };
  await songs.show();
  assert.equal(notes.firstElementChild.textContent, 'songs.failed');
  const card = list.firstElementChild.firstElementChild;
  const opened = card.click();
  await card.click();
  finish();
  await opened;
  assert.equal(card['aria-expanded'], 'false');
});
