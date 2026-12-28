import assert from 'node:assert/strict';
import test from 'node:test';
import { createSongs } from '../../src/js/features/recent/songs.js';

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
  const controls = Object.fromEntries(['tools', 'source', 'keys', 'sort', 'refresh', 'prev', 'next', 'page'].map(key =>
    [key, element({ source: 'all', keys: '0', sort: 'title' }[key])]));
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
  controls.keys.value = '7';
  controls.sort.value = 'creator';
  await songs.setSearch('wip');
  const { source, keys, sort, search, offset, limit, refresh } = calls.at(-1).query;
  assert.deepEqual([source, keys, sort, search, offset, limit, refresh], ['external', 7, 'creator', 'wip', 0, 50, false]);
  assert.ok(calls.every(c => c.cmd === 'songs_list'));
});

test('import clears unrelated filters, jumps to the correct page and opens the chosen difficulty', async () => {
  const ui = setup();
  const { songs, controls, calls, list } = ui;
  await songs.show();
  controls.source.value = 'lazer';
  controls.keys.value = '9';
  await songs.setSearch('other');
  await songs.show('new');
  const { source, keys, search, focusMd5, refresh } = calls.at(-2).query;
  assert.deepEqual([source, keys, search, focusMd5, refresh], ['imported', 0, '', 'new', true]);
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
