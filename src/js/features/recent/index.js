// Recent replays: the right half of the start screen (left = the drop card).
// The backend scans the local osu!stable / lazer installs; this module lists
// what it found grouped by beatmap (newest play first), song-select style:
// one expanded group at a time, its replay rows open the replay.
//
// - Polls `recent_replays_poll` every POLL_MS (not while the window is
//   hidden); a changed generation re-lists with the current limit. Replays
//   absent from the previous list and newer than its newest entry are NEW:
//   tagged on the list, and announced by a bottom-right toast while a
//   session is open (informational only while an export job runs).
// - The dock button reopens the start screen as an overlay over the open
//   session (playback pauses); Esc / × / picking a replay hides it.
// - Thumbnails load lazily (IntersectionObserver) and are cached per beatmap.
// - Search (title / artist / difficulty / mapper) asks the backend
//   with a query, so every stored replay is searched, not only the loaded
//   page; the unfiltered list keeps polling underneath, so NEW detection
//   and the toast work the same while searching. Typing anywhere on the
//   start screen (or Ctrl+F) focuses the box; Esc clears it first.
// - Motion and sound: cards slide in on a fresh list (first load, filter,
//   search), rows stagger in / fold away on expand / collapse; lazer's
//   song-select samples on expand and open (core/sfx).
// - A replay opened from here is tagged (store.recentReplay, set by
//   features/drop) so features/export can name the video after it.

import store from '../../core/store.js';
import { $, el } from '../../core/dom.js';
import { invoke, unwrap, localizeError } from '../../core/ipc.js';
import { isLoading } from '../../core/loading.js';
import { MOD_TYPES } from '../info/index.js';
import { play as playSound } from '../../core/sfx.js';
import { createSongs } from './songs.js';
import { createFilters } from './filters.js';

const POLL_MS = 3000;
const PAGE = 200;
const TOAST_MS = 8000;
const TIME_REFRESH_MS = 60000;
const THUMB_CACHE_MAX = 300;
const SEARCH_DEBOUNCE_MS = 200;
const ENTER_STAGGER_MAX = 12; // cards animated in on a fresh list
const ENTER_WINDOW_MS = 700; // last card's delay + duration (motion.css), rounded up
const COLLAPSE_MS = 260; // fallback when animationend never fires

let ctx = null;
let dropHint = null;
let panel = null;
let listEl = null;
let notesEl = null;
let tabsEl = null;
let closeBtn = null;
let dockBtn = null;
let toast = null;
let toastTitle = null;
let toastDetail = null;
let searchInput = null;
let searchCount = null;
let searchClear = null;
let modes = null;
let songs = null;
let filters = null;
let browsing = false;

let data = null; // last recent_replays_list reply (replays normalised to an array)
let listError = null; // last list failure (text), null after a success
let limit = PAGE;
let fetching = false;
let refetch = false;
let polling = false;
let filter = 'all';
let expandedMd5 = null;
let overlayOpen = false;
let inerted = []; // elements made inert while the overlay is up
let skipAnnounce = false; // next list is a new baseline (osu! folder changed)
let listEpoch = 0; // bumped when the osu! folder changes
let growthFrom = null; // list length before a load-more request
let noGrowth = false; // load-more returned nothing new (until the list changes)
let query = ''; // applied search text (trimmed); '' = no search
let found = null; // last search reply (replays normalised), kept while the next one loads
let foundError = null;
let searchLimit = PAGE;
let searching = false;
let research = false;
let searchSeq = 0; // bumped when the query or folder changes: drops stale replies
let searchTimer = 0;
let searchGrowthFrom = null;
let searchNoGrowth = false;
let animateNext = false; // the next render slides its cards in
let enterStart = -Infinity; // when the current slide-in began
const newIds = new Set(); // NEW tags, kept for this run
const flashIds = new Set(); // highlighted once, on the next render
const groupsByMd5 = new Map(); // md5 -> group of the last render
const thumbUrls = new Map(); // md5 -> dataUrl | null (resolved)
let thumbPending = new Set(); // replaced on a library change
let thumbObserver = null;
let moreObserver = null;
let toastEntry = null;
let toastTimer = 0;
let lastLocale = null;
let lastOsuPath;
let lastLazerPath;
let folderBusy = false;
let folderError = '';
const dismissed = new Set();
let lastOpen = null;
let lastExporting = false;

const t = (key, vars) => window.I18N.t(key, vars);
const scoreFormat = new Intl.NumberFormat('en-US');

// --- formatting ----------------------------------------------------------------

function relTime(ms) {
  if (!Number.isFinite(ms)) return '';
  const min = Math.floor((Date.now() - ms) / 60000);
  if (min < 1) return t('recent.time.now');
  if (min < 60) return t('recent.time.minutes', { n: min });
  const hours = Math.floor(min / 60);
  if (hours < 24) return t('recent.time.hours', { n: hours });
  const days = Math.floor(hours / 24);
  if (days < 30) return t('recent.time.days', { n: days });
  if (days < 365) return t('recent.time.months', { n: Math.floor(days / 30) });
  return t('recent.time.years', { n: Math.floor(days / 365) });
}

function timeEl(ms, cls) {
  return el('span', { class: cls, 'data-played': String(ms), text: relTime(ms) });
}

// Rank string -> badge: X = SS, XH = silver SS, SH = silver S.
function gradeLabel(rank) {
  const r = String(rank || '').toUpperCase();
  if (r === 'X' || r === 'XH') return 'SS';
  if (r === 'SH') return 'S';
  return r || '?';
}

function songLine(map) {
  return [map.artist, map.title].filter(Boolean).join(' - ');
}

function shortTitle(entry) {
  const map = entry.beatmap;
  if (!map) return t('recent.unknownMap');
  return map.version ? `${map.title} [${map.version}]` : map.title;
}

// --- data ----------------------------------------------------------------------

// The search reply for the current query (a reply for the previous query
// stays on screen, dimmed, only while the new one loads).
function currentFound() {
  return found && found.query === query ? found : null;
}

// The list on screen: the search result while searching, else the list.
function shownList() {
  return query ? found : data;
}

// Source status to show: the search reply's while searching.
function statusSource() {
  return (query && currentFound()) || data;
}

function setBusy() {
  listEl.classList.toggle('is-busy', !browsing && searching && !!query);
}

const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

function visibleReplays() {
  const all = shownList()?.replays ?? [];
  return filter === 'all' ? all : all.filter((r) => r.source === filter);
}

// Groups by beatmap MD5 in list order (the list is newest first, so each
// group's first replay is its newest and the groups come out newest first).
function groupReplays(replays) {
  const groups = new Map();
  for (const r of replays) {
    let g = groups.get(r.beatmapMd5);
    if (!g) {
      g = { md5: r.beatmapMd5, beatmap: r.beatmap, replays: [], sources: new Set() };
      groups.set(r.beatmapMd5, g);
    }
    if (!g.beatmap && r.beatmap) g.beatmap = r.beatmap;
    g.replays.push(r);
    g.sources.add(r.source);
  }
  return [...groups.values()];
}

// A source read without error (its replays are a trustworthy baseline).
function sourceOk(reply, source) {
  return !!(reply?.[source]?.found && !reply[source].error);
}

function applyList(reply) {
  const prev = data;
  const replays = Array.isArray(reply.replays) ? reply.replays : [];
  // New = unseen id, newer than the previous newest (a bigger limit only
  // adds older entries), from a source that was read fine last time too (a
  // source coming back, or a new osu! folder, sets a baseline instead). The
  // first list announces nothing; an empty but successful one is a baseline.
  if (prev && !skipAnnounce) {
    const prevIds = new Set(prev.replays.map((r) => r.id));
    const prevNewest = prev.replays.reduce((m, r) => Math.max(m, Number(r.playedAtMs) || 0), -Infinity);
    const fresh = replays.filter((r) => !prevIds.has(r.id)
      && Number(r.playedAtMs) > prevNewest
      && sourceOk(prev, r.source) && sourceOk(reply, r.source));
    for (const r of fresh) {
      newIds.add(r.id);
      flashIds.add(r.id);
    }
    if (fresh.length > 0) announce(fresh[0]);
  }
  skipAnnounce = false;
  if (prev && reply.generation !== prev.generation) {
    noGrowth = false;
    // The library may have changed: ask again for maps that had no image.
    for (const [md5, url] of thumbUrls) if (!url) thumbUrls.delete(md5);
  }
  if (growthFrom !== null && replays.length <= growthFrom) noGrowth = true;
  growthFrom = null;
  if (!prev) animateNext = true; // the first list slides in
  data = { ...reply, replays };
  listError = null;
  render();
}

// Coalesced: a request during a fetch re-runs it once afterwards. A reply
// that started before the osu! folder changed is dropped (the re-run gets
// the new folder's list), so it cannot use up that folder's baseline.
async function fetchList() {
  if (fetching) {
    refetch = true;
    return;
  }
  fetching = true;
  try {
    do {
      refetch = false;
      const epoch = listEpoch;
      try {
        const reply = unwrap(await invoke('recent_replays_list', { limit }));
        if (epoch === listEpoch) applyList(reply);
      } catch (e) {
        if (epoch !== listEpoch) continue;
        // A failed load-more gives its page back, so scrolling (or the next
        // poll, which re-lists while there is an error) asks again.
        if (growthFrom !== null) {
          limit -= PAGE;
          growthFrom = null;
        }
        listError = localizeError(e?.message ?? e);
        render();
      }
    } while (refetch);
  } finally {
    fetching = false;
  }
}

async function poll() {
  if (document.hidden || polling) return;
  polling = true;
  try {
    const { generation } = unwrap(await invoke('recent_replays_poll'));
    if (!data || listError || generation !== data.generation) await fetchList();
    // A search reply with a source error is asked again on later polls (the
    // plain list's backoff covers the list itself).
    const cur = currentFound();
    const sourceError = !!(cur && (cur.stable?.error || cur.lazer?.error));
    if (query && (!cur || foundError || sourceError || generation !== cur.generation)) void fetchSearch();
  } catch (e) {
    /* backend not answering: the next tick retries */
  } finally {
    polling = false;
  }
}

function loadMore() {
  if (browsing) return;
  if (query) {
    if (!currentFound()?.hasMore || searchNoGrowth || searching) return;
    searchGrowthFrom = found.replays.length;
    searchLimit += PAGE;
    void fetchSearch();
    return;
  }
  if (!data?.hasMore || noGrowth || fetching) return;
  growthFrom = data.replays.length;
  limit += PAGE;
  void fetchList();
}

// --- search --------------------------------------------------------------------

// Coalesced like fetchList; a reply for an older query (or folder) is
// dropped and the loop asks again with the current one.
async function fetchSearch() {
  if (searching) {
    research = true;
    return;
  }
  searching = true;
  setBusy();
  try {
    do {
      research = false;
      const seq = searchSeq;
      const q = query;
      if (!q) break;
      try {
        const reply = unwrap(await invoke('recent_replays_list', { limit: searchLimit, query: q }));
        if (seq !== searchSeq) continue;
        const replays = Array.isArray(reply.replays) ? reply.replays : [];
        const fresh = !found || found.query !== q;
        if (found && reply.generation !== found.generation) searchNoGrowth = false;
        if (searchGrowthFrom !== null && replays.length <= searchGrowthFrom) searchNoGrowth = true;
        searchGrowthFrom = null;
        found = { ...reply, replays, query: q };
        foundError = null;
        animateNext ||= fresh;
      } catch (e) {
        if (seq !== searchSeq) continue;
        if (searchGrowthFrom !== null) {
          searchLimit -= PAGE;
          searchGrowthFrom = null;
        }
        foundError = localizeError(e?.message ?? e);
      }
      render();
    } while (research);
  } finally {
    searching = false;
    setBusy();
  }
}

function setQuery() {
  clearTimeout(searchTimer);
  const next = filters.query();
  if (browsing) return songs.setSearch(next);
  if (next === query) return;
  query = next;
  searchSeq += 1;
  searchLimit = PAGE;
  searchGrowthFrom = null;
  searchNoGrowth = false;
  foundError = null;
  if (!query) {
    found = null;
    animateNext = true;
  }
  setBusy();
  listEl.scrollTop = 0;
  render();
  if (query) void fetchSearch();
}

function clearSearch() {
  searchInput.value = '';
  searchClear.hidden = true;
  setQuery();
}

function onSearchInput() {
  searchClear.hidden = !searchInput.value;
  clearTimeout(searchTimer);
  searchTimer = setTimeout(setQuery, SEARCH_DEBOUNCE_MS);
}

// The start screen is on screen (no session, or the overlay over one).
function startScreenShown() {
  return overlayOpen || (!store.get().open && !isLoading());
}

function isField(node) {
  return node instanceof HTMLInputElement || node instanceof HTMLSelectElement || node instanceof HTMLTextAreaElement;
}

// Capture phase, before core/keys: on the start screen a printable key
// (or Ctrl+F) goes to the search box, Esc clears a search before it closes
// the overlay; while the overlay is up no other key reaches a shortcut.
function onKeyCapture(e) {
  if (document.querySelector('#library-dialog[open]')) return;
  // An input method composing (Esc cancels its candidates, Enter commits):
  // leave the key to it; the overlay still keeps it from shortcuts.
  if (e.isComposing || e.keyCode === 229) {
    if (overlayOpen) e.stopPropagation();
    return;
  }
  if (e.key === 'Enter' && e.target === searchInput) setQuery();
  const s = store.get();
  const shown = startScreenShown() && !s.drawerOpen && !s.exporting;
  if (shown) {
    const plain = !e.ctrlKey && !e.altKey && !e.metaKey;
    if (plain && (tabsEl.contains(e.target) || modes.contains(e.target)) && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
      // Handle this before the overlay swallows shortcuts or the player seeks.
      e.preventDefault();
      e.stopPropagation();
      const tabs = [...e.target.parentElement.children];
      const step = e.key === 'ArrowRight' ? 1 : -1;
      const next = tabs[(tabs.indexOf(e.target) + step + tabs.length) % tabs.length];
      next.click();
      next.focus();
      return;
    }
    if (e.key === 'f' && e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey) {
      e.preventDefault();
      e.stopPropagation();
      searchInput.focus();
      searchInput.select();
      return;
    }
    if (plain && e.key.length === 1 && e.key !== ' ' && !isField(e.target)) {
      // Focused now, the key's character lands in the box.
      e.stopPropagation();
      searchInput.focus();
      return;
    }
    if (e.key === 'Escape' && filters.close()) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    if (e.key === 'Escape' && searchInput.value) {
      e.preventDefault();
      e.stopPropagation();
      clearSearch();
      return;
    }
  }
  if (!overlayOpen) return;
  e.stopPropagation();
  if (e.key === 'Escape') {
    e.preventDefault();
    hideOverlay();
  }
}

// --- thumbnails ----------------------------------------------------------------

function paintThumb(node, url) {
  if (url) {
    node.style.backgroundImage = `url("${url}")`;
    node.classList.add('has-image');
  }
}

function clearThumbs() {
  thumbUrls.clear();
  thumbPending = new Set();
}

function background(md5, id, folder) {
  const bg = el('div', { class: 'recent-card-bg', 'data-md5': md5, 'data-id': id, 'data-folder': folder });
  if (thumbUrls.has(md5)) paintThumb(bg, thumbUrls.get(md5));
  else thumbObserver.observe(bg);
  return el('div', { class: 'recent-card-art', 'aria-hidden': 'true' }, bg);
}

async function loadThumb(md5, id, folder) {
  if (thumbUrls.has(md5) || thumbPending.has(md5)) return;
  const pending = thumbPending;
  pending.add(md5);
  const generation = data?.generation;
  try {
    const { dataUrl } = unwrap(await (folder
      ? invoke('song_thumb', { folder })
      : invoke('recent_replay_thumb', { id })));
    if (pending !== thumbPending) return;
    // A miss answered for an older list is not kept: that list change may
    // have brought the chart in.
    if (dataUrl || data?.generation === generation) thumbUrls.set(md5, dataUrl || null);
    // Oldest first out (Map keeps insertion order).
    while (thumbUrls.size > THUMB_CACHE_MAX) thumbUrls.delete(thumbUrls.keys().next().value);
  } catch (e) {
    /* not cached: a later scroll-in asks again */
  } finally {
    pending.delete(md5);
  }
  const url = thumbUrls.get(md5);
  if (!url) return;
  for (const node of listEl.querySelectorAll('.recent-card-bg')) {
    if (node.dataset.md5 === md5) paintThumb(node, url);
  }
}

function onThumbVisible(entries) {
  for (const entry of entries) {
    if (!entry.isIntersecting) continue;
    const node = entry.target;
    thumbObserver.unobserve(node);
    if (node.isConnected) void loadThumb(node.dataset.md5, node.dataset.id, node.dataset.folder);
  }
}

// --- rendering -----------------------------------------------------------------

function newTag() {
  return el('span', { class: 'recent-new', text: t('recent.new') });
}

function modTags(mods) {
  if (!Array.isArray(mods) || mods.length === 0) return null;
  return el('span', { class: 'recent-mods' }, mods.map((m) => el('span', {
    class: 'mod-tag recent-mod', 'data-type': MOD_TYPES[m] || null,
  }, el('span', { text: m }))));
}

function buildRow(r) {
  const rank = String(r.rank || '').toUpperCase();
  const acc = Number(r.accuracy);
  const row = el('button', {
    type: 'button',
    class: `recent-row${flashIds.has(r.id) ? ' is-flash' : ''}`,
    title: r.replayPath,
    'data-sfx': 'silent',
    onclick: () => {
      playSound('SongSelect/confirm-selection');
      void openEntry(r);
    },
  }, [
    el('span', { class: 'recent-grade', 'data-rank': rank, text: gradeLabel(rank) }),
    el('span', { class: 'recent-row-score', text: scoreFormat.format(Number(r.score) || 0) }),
    el('span', { class: 'recent-row-acc', text: Number.isFinite(acc) ? `${(acc * 100).toFixed(2)}%` : '' }),
    el('span', { class: 'recent-row-combo', text: `${Number(r.maxCombo) || 0}x` }),
    modTags(r.mods),
    el('span', { class: 'recent-row-spacer' }),
    el('span', { class: 'recent-row-player', text: r.player || '' }),
    newIds.has(r.id) ? newTag() : null,
    timeEl(r.playedAtMs, 'recent-row-time'),
  ]);
  return row;
}

function buildRows(group, opening = false) {
  const rows = group.replays.map(buildRow);
  if (opening) rows.forEach((row, i) => row.style.setProperty('--i', String(Math.min(i, ENTER_STAGGER_MAX))));
  return el('div', { class: `recent-rows${opening ? ' is-opening' : ''}` }, rows);
}

function buildGroup(group) {
  const newest = group.replays[0];
  const map = group.beatmap;
  const expanded = group.md5 === expandedMd5;
  const bg = background(group.md5, newest.id);
  const stars = map && Number.isFinite(map.stars) ? `${map.stars.toFixed(2)}★` : null;
  const count = group.replays.length;
  const isNew = group.replays.some((r) => newIds.has(r.id));
  const card = el('button', {
    type: 'button',
    class: `recent-card${group.replays.some((r) => flashIds.has(r.id)) ? ' is-flash' : ''}`,
    'aria-expanded': String(expanded),
    'data-sfx': 'silent',
    onclick: () => toggleGroup(group.md5),
  }, [
    bg,
    el('div', { class: 'recent-card-body' }, [
      el('div', { class: 'recent-card-title', text: map ? songLine(map) : t('recent.unknownMap') }),
      el('div', {
        class: 'recent-card-version',
        text: map ? `[${map.version}]${map.creator ? ` · ${map.creator}` : ''}` : `MD5 ${String(group.md5).slice(0, 8)}`,
      }),
      el('div', { class: 'recent-card-meta' }, [
        map && Number.isFinite(map.keys) ? el('span', { class: 'keys-pill', text: `${map.keys}K` }) : null,
        stars ? el('span', { class: 'recent-stars', text: stars }) : null,
        ...[...group.sources].sort().map((src) => el('span', {
          class: 'recent-source', 'data-source': src, text: t(`recent.filter.${src}`),
        })),
        isNew ? newTag() : null,
        el('span', { class: 'recent-row-spacer' }),
        el('span', { class: 'recent-count', text: count === 1 ? t('recent.countOne') : t('recent.count', { n: count }) }),
        timeEl(newest.playedAtMs, 'recent-card-time'),
      ]),
    ]),
  ]);
  const node = el('div', { class: `recent-group${expanded ? ' is-expanded' : ''}`, 'data-md5': group.md5 }, [card]);
  if (expanded) node.append(buildRows(group));
  return node;
}

function emptyState(textKey, vars) {
  return el('div', { class: 'recent-empty' }, el('p', { text: t(textKey, vars) }));
}

function refreshSources() {
  skipAnnounce = true;
  listEpoch += 1;
  noGrowth = searchNoGrowth = false;
  growthFrom = searchGrowthFrom = null;
  void songs.invalidate();
  void fetchList();
  if (query) {
    found = null;
    searchSeq += 1;
    void fetchSearch();
  }
}

async function locate(source, automatic) {
  if (folderBusy) return;
  folderBusy = true;
  folderError = '';
  renderNotes();
  try {
    const epoch = listEpoch;
    const selected = await ctx.settings.chooseDirectory(source, automatic);
    // A reconnected drive can have exactly the same configured path.
    if (selected && epoch === listEpoch) refreshSources();
  } catch (error) {
    folderError = localizeError(error.message || error);
  } finally {
    folderBusy = false;
    renderNotes();
  }
}

function sourceNote(source, error, compact) {
  const label = t('recent.choose', { source });
  const text = error ? t('recent.sourceError', { source, error }) : t('recent.sourceMissing', { source });
  const retry = error ? refreshSources : () => locate(source, true);
  return el('div', { class: 'recent-source-note' + (error ? ' has-error' : '') }, [
    el('div', { class: 'recent-source-info' }, [
      el('strong', { text }),
      !error ? el('span', { text: t('recent.hint.' + source) }) : null,
    ]),
    el('div', { class: 'recent-source-actions' }, [
      el('button', { type: 'button', class: 'qs-btn', text: label, disabled: folderBusy,
        onclick: () => locate(source, false) }),
      el('button', { type: 'button', class: 'link-btn', text: t(error ? 'recent.retry' : 'recent.detect'),
        disabled: folderBusy, onclick: retry }),
      compact && !error ? el('button', {
        type: 'button', class: 'icon-btn', text: '×', 'aria-label': t('recent.dismiss', { source }),
        onclick: () => { dismissed.add(source); renderNotes(); },
      }) : null,
    ]),
  ]);
}

function renderNotes() {
  if (browsing) return;
  notesEl.replaceChildren();
  if (listError) {
    notesEl.append(el('div', { class: 'recent-note' }, [
      t('recent.listFailed', { error: listError }),
      el('button', { type: 'button', class: 'link-btn', text: t('recent.retry'), onclick: refreshSources }),
    ]));
  }
  const status = statusSource();
  if (!status) return;
  for (const src of ['stable', 'lazer']) {
    if (filter !== 'all' && filter !== src) continue;
    const state = status[src];
    if (state?.found && !state.error) {
      dismissed.delete(src);
      continue;
    }
    const compact = filter === 'all' && sourceOk(status, src === 'stable' ? 'lazer' : 'stable');
    if (compact && !state?.error && dismissed.has(src)) continue;
    notesEl.append(sourceNote(src, state?.error, compact));
  }
  if (folderError || folderBusy) {
    notesEl.append(el('div', { class: folderError ? 'recent-note' : 'recent-checking',
      text: folderError || t('recent.checking') }));
  }
}

function render() {
  if (!listEl || browsing) return;
  renderNotes();
  searchCount.textContent = '';
  const scroll = listEl.scrollTop;
  thumbObserver.disconnect();
  moreObserver.disconnect();
  groupsByMd5.clear();
  const nodes = [];
  if (!data) {
    if (listError) nodes.push(emptyState('recent.unavailable'));
    else nodes.push(el('div', { class: 'recent-empty' }, el('p', { text: t('recent.loading') })));
  } else if (filter === 'all' ? !statusSource().stable?.found && !statusSource().lazer?.found
      : !statusSource()[filter]?.found) {
    nodes.push(emptyState('recent.dropInstead'));
  } else if (query && (!found || foundError)) {
    nodes.push(el('div', { class: 'recent-empty' }, el('p', {
      text: foundError ? t('recent.listFailed', { error: foundError }) : t('recent.searching'),
    })));
  } else {
    const view = shownList();
    const groups = groupReplays(visibleReplays());
    // A failed source must not page through the other client's entire library.
    const available = filter === 'all' ? ['stable', 'lazer'].some(src => sourceOk(view, src)) : sourceOk(view, filter);
    const more = available && (query ? !!currentFound()?.hasMore && !searchNoGrowth : data.hasMore && !noGrowth);
    if (groups.length === 0 && !more) {
      // Results of the previous query (still loading the new one) never
      // conclude "no match".
      if (!available) nodes.push(emptyState('recent.unavailable'));
      else if (!query) nodes.push(emptyState('recent.empty'));
      else if (currentFound()) nodes.push(emptyState(query === searchInput.value.trim() ? 'recent.noMatch' : 'recent.filteredEmpty', { query }));
      else nodes.push(el('div', { class: 'recent-empty' }, el('p', { text: t('recent.searching') })));
    }
    for (const group of groups) {
      groupsByMd5.set(group.md5, group);
      nodes.push(buildGroup(group));
    }
    if (query && currentFound() && (groups.length || more)) {
      searchCount.textContent = t(more ? 'recent.searchCountMore' : 'recent.searchCount', { n: groups.length });
    }
    if (more) {
      const sentinel = el('div', { class: 'recent-more', text: t('recent.loading') });
      nodes.push(sentinel);
      moreObserver.observe(sentinel);
    }
  }
  if (expandedMd5 && !groupsByMd5.has(expandedMd5)) expandedMd5 = null;
  // A fresh list (first load, filter, search) slides its first cards in;
  // other re-renders do not, except that one landing mid slide-in continues
  // it where it was (negative delay) instead of cutting it off.
  if (animateNext) {
    enterStart = performance.now();
    animateNext = false;
  }
  const elapsed = performance.now() - enterStart;
  if (elapsed < ENTER_WINDOW_MS) {
    nodes.filter((n) => n.classList.contains('recent-group')).slice(0, ENTER_STAGGER_MAX).forEach((n, i) => {
      n.classList.add('recent-enter');
      n.style.setProperty('--i', String(i));
      n.style.setProperty('--enter-shift', `${-Math.round(elapsed)}ms`);
    });
  }
  listEl.replaceChildren(...nodes);
  listEl.scrollTop = scroll;
  // Highlights are used up once shown; a new replay the current view does
  // not include yet (a search still loading) keeps its highlight.
  for (const r of visibleReplays()) flashIds.delete(r.id);
}

// One group expanded at a time (song select); a second click collapses it.
function toggleGroup(md5) {
  const next = expandedMd5 === md5 ? null : md5;
  playSound(next ? 'SongSelect/select-expand' : 'UI/default-select');
  for (const node of listEl.querySelectorAll('.recent-group')) {
    const md = node.dataset.md5;
    const open = md === next;
    if (node.classList.contains('is-expanded') === open) continue;
    node.classList.toggle('is-expanded', open);
    node.querySelector('.recent-card').setAttribute('aria-expanded', String(open));
    // One rows container per group: a collapse still playing is dropped.
    for (const closing of node.querySelectorAll('.recent-rows.is-closing')) closing.remove();
    const old = node.querySelector('.recent-rows');
    if (old) foldAway(old);
    if (open && groupsByMd5.has(md)) {
      const animate = !reducedMotion.matches;
      const rows = buildRows(groupsByMd5.get(md), animate);
      node.append(rows);
      const reveal = () => {
        if (node.isConnected && node.classList.contains('is-expanded')) {
          node.scrollIntoView({ block: 'nearest', behavior: animate ? 'smooth' : 'auto' });
        }
      };
      reveal();
      // Rows unfold from height 0: bring the grown group into view after.
      if (animate) rows.addEventListener('animationend', (e) => { if (e.target === rows) reveal(); });
    }
  }
  expandedMd5 = next;
}

// Collapse animation, then removal (at once without motion).
function foldAway(rows) {
  if (reducedMotion.matches) {
    rows.remove();
    return;
  }
  rows.classList.remove('is-opening');
  rows.classList.add('is-closing');
  rows.inert = true;
  const done = () => rows.remove();
  rows.addEventListener('animationend', (e) => { if (e.target === rows) done(); });
  setTimeout(done, COLLAPSE_MS);
}

function updateTimes() {
  for (const node of document.querySelectorAll('[data-played]')) {
    node.textContent = relTime(Number(node.dataset.played));
  }
}

function alignFilter() {
  const current = tabsEl.querySelector('.is-current');
  if (!current?.offsetWidth) return;
  tabsEl.style.setProperty('--tab-left', current.offsetLeft + 'px');
  tabsEl.style.setProperty('--tab-width', current.offsetWidth + 'px');
}

function setFilter(next) {
  if (next === filter) return;
  filter = next;
  folderError = '';
  for (const tab of tabsEl.querySelectorAll('.recent-tab')) {
    const on = tab.dataset.filter === next;
    tab.classList.toggle('is-current', on);
    tab.setAttribute('aria-selected', String(on));
    tab.tabIndex = on ? 0 : -1;
  }
  alignFilter();
  listEl.scrollTop = 0;
  animateNext = true;
  render();
}

// --- switching between recent replays and the beatmap library -------------------

function setMode(showSongs, focusMd5) {
  if (browsing === showSongs && !focusMd5) return;
  clearTimeout(searchTimer);
  browsing = showSongs;
  for (const tab of modes.children) {
    const active = (tab.id === 'songs-title') === browsing;
    tab.setAttribute('aria-selected', String(active));
    tab.tabIndex = active ? 0 : -1;
    if (active) listEl.setAttribute('aria-labelledby', tab.id);
  }
  tabsEl.hidden = browsing;
  filters.switchTo(browsing, !!focusMd5);
  searchClear.hidden = !searchInput.value;
  setBusy();
  if (browsing) {
    moreObserver.disconnect();
    return songs.show(focusMd5, filters.query());
  }
  songs.hide();
  listEl.scrollTop = 0;
  alignFilter();
  if (filters.query() !== query) return setQuery();
  render();
}

async function showImported(md5) {
  ctx.drawer.close();
  await ctx.skins.settled();
  // A skin change triggered by closing Settings can finish before its
  // loading card fades. The overlay cannot open until the card is gone.
  while (isLoading()) await new Promise(requestAnimationFrame);
  showOverlay();
  await setMode(true, md5);
}

async function openChart(path) {
  ctx.drawer.close();
  await ctx.skins.settled();
  if (store.get().exporting) {
    store.setStatus(t('export.busy'));
    return false;
  }
  hideOverlay();
  hideToast();
  return ctx.sessions.openAutoSession(path, false, 1.0);
}

// --- opening -------------------------------------------------------------------

async function openEntry(entry) {
  if (!ctx.sessions?.openRecentReplay) return;
  hideOverlay();
  hideToast();
  await ctx.sessions.openRecentReplay(entry.replayPath, {
    replayPath: entry.replayPath,
    playedAtMs: entry.playedAtMs,
    player: entry.player,
    beatmap: entry.beatmap,
  });
}

// --- overlay over an open session ----------------------------------------------

function showOverlay() {
  const s = store.get();
  if (overlayOpen || !s.open || isLoading()) return;
  ctx.transport.stop();
  ctx.drawer?.close?.();
  hideToast();
  overlayOpen = true;
  // Everything outside the start screen stops taking focus and clicks, so
  // Tab cannot reach the covered dock / panels.
  inerted = [...document.getElementById('app').children]
    .filter((node) => !node.contains(dropHint) && !node.inert);
  for (const node of inerted) node.inert = true;
  dropHint.classList.add('drop-hint--overlay');
  closeBtn.hidden = false;
  if (!browsing) listEl.scrollTop = 0; // newest first
  updateTimes();
  playSound('UI/overlay-pop-in');
  closeBtn.focus({ preventScroll: true });
}

function hideOverlay() {
  if (!overlayOpen) return;
  overlayOpen = false;
  for (const node of inerted) node.inert = false;
  inerted = [];
  dropHint.classList.remove('drop-hint--overlay');
  closeBtn.hidden = true;
  playSound('UI/overlay-pop-out');
  if (panel.contains(document.activeElement)) document.activeElement.blur();
}

// --- new-replay toast ----------------------------------------------------------

function exportRunning() {
  return !!ctx.exporter?.isRunning?.();
}

function announce(entry) {
  const s = store.get();
  if (s.open && !overlayOpen) showToast(entry);
}

function showToast(entry) {
  toastEntry = entry;
  const busy = exportRunning();
  toastTitle.textContent = t('recent.toastTitle', { title: shortTitle(entry) });
  const score = scoreFormat.format(Number(entry.score) || 0);
  toastDetail.textContent = busy ? `${score} · ${t('recent.toastBusy')}` : score;
  toast.classList.toggle('is-clickable', !busy);
  if (busy) {
    toast.removeAttribute('tabindex');
    toast.setAttribute('role', 'status');
    toast.title = '';
  } else {
    toast.tabIndex = 0;
    toast.setAttribute('role', 'button');
    toast.title = t('recent.toastOpen');
  }
  // Stack above the export cards when both are up (same corner).
  const lift = Math.max(0, $('export-cards').offsetHeight - 12);
  toast.style.setProperty('--recent-toast-lift', `${lift}px`);
  if (toast.hidden) playSound('UI/notification-default');
  toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(hideToast, TOAST_MS);
}

function hideToast() {
  clearTimeout(toastTimer);
  toastTimer = 0;
  toastEntry = null;
  toast.hidden = true;
}

function onToastActivate() {
  if (!toastEntry || exportRunning()) return;
  void openEntry(toastEntry);
}

function refreshLabels() {
  const label = t('recent.dock');
  dockBtn.title = label;
  dockBtn.setAttribute('aria-label', label);
  const close = t('recent.close');
  closeBtn.title = close;
  closeBtn.setAttribute('aria-label', close);
  tabsEl.setAttribute('aria-label', t('recent.filterLabel'));
  modes.setAttribute('aria-label', label);
  songs.labels();
  filters.labels();
  searchInput.placeholder = t('recent.searchPlaceholder');
  searchInput.setAttribute('aria-label', t('recent.searchPlaceholder'));
  const clear = t('recent.searchClear');
  searchClear.title = clear;
  searchClear.setAttribute('aria-label', clear);
}

export default {
  id: 'recent',
  init(ctxRef) {
    ctx = ctxRef;
    dropHint = $('drop-hint');
    panel = $('recent-panel');
    listEl = $('recent-list');
    notesEl = $('recent-notes');
    tabsEl = $('recent-tabs');
    modes = $('recent-modes');
    closeBtn = $('recent-close');
    dockBtn = $('dock-recent-btn');
    toast = $('recent-toast');
    toastTitle = $('recent-toast-title');
    toastDetail = $('recent-toast-detail');
    searchInput = $('recent-search');
    searchCount = $('recent-search-count');
    searchClear = $('recent-search-clear');
    filters = createFilters(searchInput, onSearchInput);
    thumbObserver = new IntersectionObserver(onThumbVisible, { root: listEl, rootMargin: '200px 0px' });
    songs = createSongs({
      list: listEl, notes: notesEl, count: searchCount, background, clearThumbs,
      thumbObserver, foldAway, open: openChart,
    });
    ctx.recent = { showImported, openChart, libraryChanged: refreshSources };
    $('recent-title').addEventListener('click', () => setMode(false));
    $('songs-title').addEventListener('click', () => setMode(true));
    moreObserver = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) loadMore();
    }, { root: listEl, rootMargin: '300px 0px' });

    const resize = new ResizeObserver(alignFilter);
    for (const tab of tabsEl.children) resize.observe(tab);
    tabsEl.addEventListener('click', (e) => {
      const tab = e.target.closest('.recent-tab');
      if (tab) setFilter(tab.dataset.filter);
    });
    closeBtn.addEventListener('click', hideOverlay);
    dockBtn.addEventListener('click', () => {
      dockBtn.blur();
      showOverlay();
    });
    toast.addEventListener('click', onToastActivate);
    toast.addEventListener('keydown', (e) => {
      if (e.target !== toast || (e.key !== 'Enter' && e.key !== ' ')) return;
      e.preventDefault();
      e.stopPropagation();
      onToastActivate();
    });
    // While the overlay is up it owns the keyboard: Esc closes it and no
    // shortcut reaches core/keys (capture phase, before its window listener);
    // native focus / button activation still work. See onKeyCapture.
    window.addEventListener('keydown', onKeyCapture, true);
    searchInput.addEventListener('input', onSearchInput);
    searchClear.addEventListener('click', () => {
      clearSearch();
      searchInput.focus();
    });
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden) void poll();
    });
    setInterval(() => void poll(), POLL_MS);
    setInterval(updateTimes, TIME_REFRESH_MS);
    refreshLabels();
    render();
    void fetchList();
  },
  onState(s) {
    // Any session load (drop, dock picker, a pick here) ends the overlay.
    if (overlayOpen && (!s.open || isLoading() || s.drawerOpen)) hideOverlay();
    if (s.open !== lastOpen) {
      lastOpen = s.open;
      dockBtn.disabled = !s.open;
    }
    if (s.osuPath !== lastOsuPath || s.lazerDataPath !== lastLazerPath) {
      const first = lastOsuPath === undefined;
      lastOsuPath = s.osuPath;
      lastLazerPath = s.lazerDataPath;
      folderError = '';
      if (!first) refreshSources();
    }
    // The export dialog opening (every export starts there) or closing:
    // drop the toast, so it never sits under the export card or offers a
    // stale click. A toast shown mid-job re-checks the job on click.
    if (!!s.exporting !== lastExporting) {
      lastExporting = !!s.exporting;
      hideToast();
    }
    if (s.locale !== lastLocale) {
      lastLocale = s.locale;
      refreshLabels();
      render();
    }
  },
};
