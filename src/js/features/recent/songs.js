// The beatmap tab shares its list, search box and thumbnail cache with
// recent replays. Only the active page is mounted, including after an
// import jumps directly to a page near the end of a large library.
import { $, el } from '../../core/dom.js';
import { invoke, unwrap, localizeError } from '../../core/ipc.js';
import { play as playSound } from '../../core/sfx.js';
import store from '../../core/store.js';

const PAGE = 50;
const t = (key, vars) => window.I18N.t(key, vars);

function sourceTags(sources) {
  return el('span', { class: 'songs-source-line' }, sources.map(src =>
    el('span', { class: 'recent-source', 'data-source': src, text: t(`recent.filter.${src}`) })));
}

function message(text) {
  return el('div', { class: 'recent-empty' }, el('p', { text }));
}

export function createSongs({ list, notes, count, background, clearThumbs, thumbObserver, foldAway, open }) {
  const tools = $('songs-tools');
  const source = $('songs-source');
  const keys = $('songs-keys');
  const sort = $('songs-sort');
  const prev = $('songs-prev');
  const next = $('songs-next');
  const page = $('songs-page');
  const reload = $('songs-refresh');
  const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

  let search = '';
  let offset = 0;
  let epoch = 0;
  let expanded = null;
  let dirty = false;

  for (let k = 1; k <= 16; k++) keys.append(el('option', { value: k, text: `${k}K` }));
  for (const control of [source, keys, sort]) control.addEventListener('change', () => load());
  prev.addEventListener('click', () => load(offset - PAGE));
  next.addEventListener('click', () => load(offset + PAGE));
  reload.addEventListener('click', () => invalidate());

  function labels() {
    for (const name of ['source', 'keys', 'sort', 'refresh', 'prev', 'next']) {
      const node = $(`songs-${name}`);
      node.title = t(`songs.${name}`);
      node.setAttribute('aria-label', node.title);
    }
    if (!tools.hidden) void load(offset);
  }

  function request() {
    return {
      osuPath: store.get().osuPath || '', search, source: source.value,
      sort: sort.value, keys: Number(keys.value), offset, limit: PAGE, refresh: false,
    };
  }

  function row(diff, index) {
    const name = diff.version || t('songs.untitled');
    const button = el('button', {
      type: 'button', class: 'recent-row', title: name, 'data-sfx': 'silent',
      onclick: () => {
        playSound('SongSelect/confirm-selection');
        void open(diff.chart_path);
      },
    }, [
      el('span', { class: 'keys-pill', text: `${diff.keys}K` }),
      el('span', { class: 'songs-version', text: name }),
      el('span', { class: 'recent-row-spacer' }),
      sourceTags(diff.sources),
      el('span', { class: 'songs-auto', text: t('songs.auto') }),
    ]);
    button.style.setProperty('--i', String(Math.min(index, 12)));
    return button;
  }

  // The user can collapse a set, open another or change pages before a
  // reply lands. Keep the rows tied to the original expansion.
  async function toggle(node, set, focused = false) {
    const closing = expanded?.node === node;
    if (!focused) playSound(closing ? 'UI/default-select' : 'SongSelect/select-expand');
    if (expanded) {
      const previous = expanded.node;
      previous.classList.remove('is-expanded');
      previous.firstElementChild.setAttribute('aria-expanded', 'false');
      foldAway(expanded.rows);
      expanded = null;
    }
    if (closing) return;

    const rows = el('div', { class: 'recent-rows' }, message(t('songs.loading')));
    expanded = { node, rows };
    node.classList.add('is-expanded');
    node.firstElementChild.setAttribute('aria-expanded', 'true');
    node.append(rows);
    if (focused) {
      node.firstElementChild.focus({ preventScroll: true });
      node.scrollIntoView({ block: 'start' });
    }
    try {
      const { diffs } = unwrap(await invoke('song_diffs', { folder: set.folder, query: request() }));
      if (expanded?.rows !== rows) return;
      if (!diffs.length) {
        rows.replaceChildren(message(t('songs.missing')));
        return;
      }
      rows.replaceChildren(...diffs.map(row));
      const animate = !focused && !reducedMotion.matches;
      const reveal = () => {
        if (expanded?.rows !== rows) return;
        const block = focused || node.offsetHeight > list.clientHeight ? 'start' : 'nearest';
        node.scrollIntoView({ block, behavior: animate ? 'smooth' : 'auto' });
      };
      if (animate) {
        rows.classList.add('is-opening');
        rows.addEventListener('animationend', e => { if (e.target === rows) reveal(); });
      }
      reveal();
    } catch (error) {
      if (expanded?.rows === rows) rows.replaceChildren(message(localizeError(error.message || error)));
    }
  }

  function group(set, index) {
    const title = [set.artist, set.title].filter(Boolean).join(' - ') || t('songs.untitled');
    const keyText = set.keys.map(k => `${k}K`).join(' · ');
    const node = el('div', { class: 'recent-group' });
    if (index < 12) {
      node.classList.add('recent-enter');
      node.style.setProperty('--i', String(index));
    }
    node.append(el('button', {
      type: 'button', class: 'recent-card', 'aria-expanded': 'false', 'data-sfx': 'silent',
      onclick: () => toggle(node, set),
    }, [
      background(`set:${set.folder}`, null, set.folder),
      el('div', { class: 'recent-card-body' }, [
        el('div', { class: 'recent-card-title', text: title, title }),
        set.creator ? el('div', { class: 'recent-card-version', text: set.creator }) : null,
        el('div', { class: 'recent-card-meta' }, [
          el('span', { class: 'songs-keys', text: keyText, title: keyText }),
          sourceTags(set.sources),
          el('span', { class: 'recent-row-spacer' }),
          el('span', { class: 'recent-count', text: t(set.count === 1 ? 'songs.one' : 'songs.diffs', { n: set.count }) }),
        ]),
      ]),
    ]));
    return node;
  }

  async function load(start = 0, focusMd5) {
    const current = ++epoch;
    offset = start;
    expanded = null;
    count.textContent = page.textContent = '';
    prev.disabled = next.disabled = reload.disabled = true;
    thumbObserver.disconnect();
    list.replaceChildren(message(t('songs.loading')));
    notes.replaceChildren();
    list.scrollTop = 0;
    try {
      const query = { ...request(), refresh: dirty, focusMd5 };
      // The backend serializes snapshot rebuilds. Searches queued while a
      // refresh is running should reuse it, not rescan every external folder.
      dirty = false;
      const result = unwrap(await invoke('songs_list', { query }));
      if (current !== epoch) return;
      const { sets, total, focusFolder, errors } = result;
      offset = result.offset;
      prev.disabled = !offset;
      next.disabled = offset + PAGE >= total;
      if (total) {
        count.textContent = t(total === 1 ? 'songs.oneSet' : 'songs.sets', { n: total });
        page.textContent = `${Math.floor(offset / PAGE) + 1} / ${Math.ceil(total / PAGE)}`;
      }
      for (const src of errors) {
        notes.append(el('div', { class: 'recent-note',
          text: t('songs.failed', { source: t(`recent.filter.${src}`) }) }));
      }
      if (!sets.length) {
        const filtered = search || query.keys || query.source !== 'all';
        list.replaceChildren(message(t(filtered ? 'songs.noMatch' : 'songs.empty')));
        return;
      }
      const cards = sets.map(group);
      list.replaceChildren(...cards);
      const hit = sets.findIndex(set => set.folder === focusFolder);
      if (hit >= 0) await toggle(cards[hit], sets[hit], true);
    } catch (error) {
      if (current !== epoch) return;
      list.replaceChildren(message(localizeError(error.message || error)));
    } finally {
      if (current === epoch) reload.disabled = false;
    }
  }

  function invalidate() {
    dirty = true;
    offset = 0;
    clearThumbs();
    if (!tools.hidden) return load();
  }

  return {
    labels, invalidate,
    get search() { return search; },
    setSearch(value) {
      if (search === value) return;
      search = value;
      return load();
    },
    show(focusMd5) {
      tools.hidden = false;
      if (focusMd5) {
        dirty = true;
        clearThumbs();
        search = '';
        source.value = 'imported';
        keys.value = '0';
        return load(0, focusMd5);
      }
      return load(offset);
    },
    hide() {
      epoch++;
      expanded = null;
      tools.hidden = true;
    },
  };
}
