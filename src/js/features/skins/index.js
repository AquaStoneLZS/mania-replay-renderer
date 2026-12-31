// Skin stack (drawer 皮肤 tab), resource-pack style: the "enabled" list is
// the stack — the top skin wins, each element a skin lacks comes from the
// next one down, then the selected default source fills the remaining gaps.
// Below it, the searchable list of available skins: click (or ↑/↓ + Enter)
// puts a skin on top of the stack; Esc closes the drawer. Enabled rows
// reorder by drag or the ↑/↓ buttons and leave with ✕.
//
// Draft / apply model (like a resource-pack screen): the applied stacks
// (`stack` for stable, `lazerStack` for lazer) are what is loaded; every
// edit on this page touches only a DRAFT (`draft` / `lazerDraft`, null =
// no edit) and re-renders. The apply bar shows while the shown mode has a
// draft; Apply (or closing the settings panel, via `applyDraft()`) commits
// it, Revert drops it. The quick picker replaces the applied top skin.
//
// Applying a stable draft rebuilds the session while keeping the playhead
// and decoded song running. Changes made during a rebuild coalesce into one
// more rebuild afterwards. The available list offers every skins_list
// folder without filtering on has_skin_ini.
//
// lazer render mode keeps its own stack (config `lazer_skin_stack`; unset
// = follow the skin lazer itself uses) over lazer_skins_list: built-ins,
// lazer's skins, skins imported here, and traditional skin folders, which are
// imported by lazer's rules when first enabled (the import is a real
// filesystem action and runs at once; the copy only enters the draft).
// lazer fills Classic and Triangles in below the stack. The lazer stack
// does not rebuild the session: it goes to the store (`lazerSkinStack`) and
// the loop resets the session's lazer gameplay scene; `currentStack()` stays
// the stable stack.

import { el, $ } from '../../core/dom.js';
import { createQuickPicker, replaceTop, skinLabel } from './quick.js';
import { unwrap, invoke, errorMessage, saveConfig } from '../../core/ipc.js';
import store, { chartOffset } from '../../core/store.js';
import { requestedTextureMode } from '../../core/aspect.js';
import {
  beginSessionRebuild,
  endSessionRebuild,
  sessionRebuildActive,
  waitSessionIdle,
} from '../../core/session-gate.js';
import { startLoading, stepLoading, finishLoading, failLoading } from '../../core/loading.js';
import {
  createReplayPreview,
  setRebuiltSession,
  kickDeferredLoad,
  setBufferBackground,
  applyLazerScene,
  createAutoPreview,
  loadPreviewData,
  lazerSceneReady,
} from '../../core/loop.js';

const ICONS = {
  up: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 15 12 9 18 15"/></svg>',
  down: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>',
  remove: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="6" y1="6" x2="18" y2="18"/><line x1="18" y1="6" x2="6" y2="18"/></svg>',
};

let ctx = null;
let search = null;       // #skin-search
let listEl = null;       // #skin-list (available skins)
let stackEl = null;      // #skin-stack (enabled skins + default row)
let updatePicker = null;
let applyBarEl = null;   // #skin-apply-bar

let skinEntries = [];    // last skins_list payload
let stack = [];          // applied ids (stable folder names or local:<folder>), top first
let draft = null;        // edited stable stack awaiting Apply; null = no edit
let activeIndex = -1;    // keyboard-active row index (into `rows`)
let rows = [];           // available rows currently rendered: [id]
const imported = new Set(); // folder ids highlighted until the drawer closes or search changes
let lastAppliedStack = null;
let lastLazerStack = null;
let lastFallback = null;
let lastLocale = null;
let dragFrom = -1;       // stack index being dragged
let rebuilding = false;
let queuedRebuild = null;

let mode = 'stable';     // store.renderMode last rendered
let noteEl = null;       // #skin-mode-note
let lazerEntries = [];   // last lazer_skins_list payload: [{ id, name, group }]
let lazerCurrent = null; // the skin lazer itself starts with
let lazerInstalled = true;
let lazerLoaded = false;
let lazerStack = null;   // applied lazer stack; null = follow lazer's skin
let lazerDraft = null;   // edited lazer stack awaiting Apply; null = no edit
let importing = false;

function currentStack() {
  return [...stack];
}

const isLazer = () => mode === 'lazer';
const sameList = (a, b) => JSON.stringify(a) === JSON.stringify(b);

function lazerShown() {
  return lazerStack ?? (lazerCurrent ? [lazerCurrent] : []);
}

// Combined drops choose the replay's mode before opening it. The caller
// owns the session gate and publishes these ids only after construction.
function stackForOpen(targetMode, id) {
  return replaceTop(targetMode === 'lazer' ? lazerShown() : stack, id);
}

// Only the shown mode owns the visible controls and their recents.
function appliedShown() {
  return isLazer() ? lazerShown() : stack;
}

// The stack the page lists and edits: the draft, else the applied stack.
function shownStack() {
  return (isLazer() ? lazerDraft : draft) ?? appliedShown();
}

// A draft equal to its applied stack is no draft (a fresh page is never dirty).
function setDraftFor(lazer, next) {
  const applied = lazer ? lazerShown() : stack;
  const value = sameList(next, applied) ? null : next;
  if (lazer) lazerDraft = value;
  else draft = value;
}

const t = (key) => window.I18N.t(key);

function fallbackKey(s) {
  if (isLazer()) return 'skins.lazerFallback';
  if (s.open) return s.stableDefaults ? 'skins.stableDefault' : 'skins.builtin';
  return s.stableSkinSource === 'auto' ? 'skins.autoDefault' : 'skins.builtin';
}

function actButton(kind, disabled, onClick) {
  return el('button', {
    type: 'button',
    class: 'skin-act',
    title: t(`skins.${kind}`),
    'aria-label': t(`skins.${kind}`),
    disabled,
    html: ICONS[kind],
    onclick: (e) => {
      e.stopPropagation();
      onClick();
    },
  });
}

function clearDropMarks() {
  stackEl.querySelectorAll('.is-drop-before, .is-drop-after')
    .forEach((n) => n.classList.remove('is-drop-before', 'is-drop-after'));
}

function rowClass(id) {
  return imported.has(id) ? 'skin-item is-imported' : 'skin-item';
}

function renderStack() {
  lastFallback = fallbackKey(ctx.store.get());
  const shown = shownStack();
  const applied = appliedShown();
  const nodes = shown.map((id, i) => {
    const name = skinLabel(entries(), id);
    const row = el('li', {
      class: rowClass(id) + (applied.includes(id) ? '' : ' is-pending'),
      draggable: 'true',
    }, [
      el('span', { class: 'skin-order', text: String(i + 1) }),
      el('span', { class: 'skin-item-name', text: name, title: name }),
      actButton('up', i === 0, () => move(i, i - 1)),
      actButton('down', i === shown.length - 1, () => move(i, i + 1)),
      actButton('remove', false, () => editShown(shown.filter((_, j) => j !== i))),
    ]);
    row.addEventListener('dragstart', (e) => {
      dragFrom = i;
      row.classList.add('is-dragging');
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', name);
    });
    row.addEventListener('dragend', () => {
      dragFrom = -1;
      row.classList.remove('is-dragging');
      clearDropMarks();
    });
    row.addEventListener('dragover', (e) => {
      if (dragFrom < 0) return;
      e.preventDefault();
      const after = e.offsetY > row.clientHeight / 2;
      clearDropMarks();
      row.classList.add(after ? 'is-drop-after' : 'is-drop-before');
    });
    row.addEventListener('drop', (e) => {
      if (dragFrom < 0) return;
      e.preventDefault();
      const after = e.offsetY > row.clientHeight / 2;
      let to = i + (after ? 1 : 0);
      if (dragFrom < to) to -= 1;
      move(dragFrom, to);
    });
    return row;
  });
  nodes.push(el('li', { class: 'skin-item is-builtin' }, [
    el('span', { class: 'skin-order', text: String(shown.length + 1) }),
    el('span', { class: 'skin-item-name', text: t(lastFallback) }),
  ]));
  stackEl.replaceChildren(...nodes);
  noteEl.hidden = !isLazer() || lazerInstalled;
  if (!noteEl.hidden) noteEl.textContent = t('skins.lazerMissing');
  applyBarEl.hidden = (isLazer() ? lazerDraft : draft) === null;
}

function entries() {
  return isLazer() ? lazerEntries : skinEntries;
}

// Available skins: every folder not already in the stack, filtered by the
// case-insensitive search text.
function renderRows() {
  const q = search.value.trim().toLowerCase();
  const shown = shownStack();
  const available = entries()
    .filter((e) => !shown.includes(e.id) && e.name.toLowerCase().includes(q));
  // Only reorder the filtered list. The quick picker and stack keep their order.
  if (imported.size) available.sort((a, b) => imported.has(b.id) - imported.has(a.id));
  rows = available.map((e) => e.id);
  activeIndex = rows.length ? 0 : -1;
  const nodes = available.map((entry, i) => el('li', {
    class: rowClass(entry.id) + (i === activeIndex ? ' is-active' : ''),
    role: 'option',
    title: t('skins.add'),
    onmousedown: (e) => {
      // mousedown (not click) so focus never leaves the search input.
      e.preventDefault();
      add(entry.id);
    },
  }, [
    el('span', { class: 'skin-item-name', text: entry.name }),
    ...(entry.group ? [el('span', { class: 'skin-item-meta', text: t(`skins.group.${entry.group}`) })] : []),
  ]));
  if (!rows.length) {
    nodes.push(el('li', { class: 'skin-empty', text: t('skins.noMatch') }));
  }
  listEl.replaceChildren(...nodes);
}

function showImported(ids) {
  imported.clear();
  for (const id of ids) {
    imported.add(id);
    imported.add('stable:' + id);
  }
  search.value = '';
  renderStack();
  renderRows();
  ctx.drawer.openTab('skins');
  listEl.scrollTop = 0;
  search.focus({ preventScroll: true });
}

function clearImported() {
  if (!imported.size) return;
  imported.clear();
  renderStack();
  renderRows();
}

function renderQuick() {
  const applied = appliedShown();
  const fallback = t(lastFallback);
  updatePicker(mode, applied, applied.length ? skinLabel(entries(), applied[0]) : fallback, fallback);
}

function chooseQuick(id) {
  if (isLazer() && id.startsWith('stable:')) {
    void importStableFolder(id.slice('stable:'.length), true);
    return;
  }
  setDraftFor(isLazer(), replaceTop(appliedShown(), id));
  applyShownDraft();
}

function renderAll() {
  renderStack();
  renderRows();
  renderQuick();
}

// Move the keyboard highlight to `index` and keep it scrolled into view.
function setActive(index) {
  activeIndex = index;
  Array.from(listEl.children).forEach((node, i) => {
    if (i < rows.length) node.classList.toggle('is-active', i === activeIndex);
  });
  listEl.children[activeIndex]?.scrollIntoView({ block: 'nearest' });
}

function moveActive(delta) {
  if (!rows.length) return;
  setActive((activeIndex + delta + rows.length) % rows.length);
}

function move(from, to) {
  const shown = shownStack();
  if (to < 0 || to >= shown.length || from === to) return;
  const next = [...shown];
  const [name] = next.splice(from, 1);
  next.splice(to, 0, name);
  editShown(next);
}

// Every list edit lands in the shown mode's draft; nothing is loaded yet.
function editShown(next) {
  const animate = !window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const ids = [...shownStack(), null];
  const before = new Map();
  if (animate) {
    ids.forEach((id, i) => before.set(id, stackEl.children[i].getBoundingClientRect().top));
  }
  const focused = document.activeElement;
  const row = focused?.closest('#skin-stack .skin-item');
  const index = row ? [...stackEl.children].indexOf(row) : -1;
  const action = row ? [...row.children].indexOf(focused) : -1;
  setDraftFor(isLazer(), next);
  renderAll();
  if (animate) {
    const easing = getComputedStyle(stackEl).getPropertyValue('--ease-out');
    const rows = [...stackEl.children];
    const tops = rows.map(node => node.getBoundingClientRect().top);
    rows.forEach((node, i) => {
      const id = next[i] ?? null;
      const dy = before.get(id) - tops[i];
      if (!before.has(id) || dy) {
        const start = before.has(id) ? { translate: '0 ' + dy + 'px' } : { opacity: 0, translate: '-12px 0' };
        node.animate([start, { opacity: 1, translate: '0 0' }], { duration: 220, easing });
      }
    });
  }
  if (action >= 0) {
    const to = next.indexOf(ids[index]);
    const target = stackEl.children[to >= 0 ? to : Math.min(index, next.length - 1)];
    const button = target?.children[action];
    (button && !button.disabled ? button : target?.querySelector('button:enabled') || search).focus();
  }
}

// Put an available skin on top of the shown draft.
function add(id) {
  if (isLazer() && id.startsWith('stable:')) {
    void importStableFolder(id.slice('stable:'.length));
    return;
  }
  editShown([id, ...shownStack().filter((x) => x !== id)]);
}

// Commit the shown mode's draft (the Apply button).
function applyShownDraft() {
  if (isLazer()) commitLazerDraft();
  else commitDraft();
}

function commitDraft() {
  if (draft === null) return;
  const next = draft;
  draft = null;
  setStack(next);
  renderAll();
}

function commitLazerDraft() {
  if (lazerDraft === null) return;
  const next = lazerDraft;
  lazerDraft = null;
  setLazerStack(next);
  renderAll();
}

// Commit every pending draft (settings panel closing); no-op when clean.
// Returns whether anything was pending.
function applyDraft() {
  const pending = draft !== null || lazerDraft !== null;
  commitDraft();
  commitLazerDraft();
  return pending;
}

function revertDraft() {
  if (isLazer()) lazerDraft = null;
  else draft = null;
  renderAll();
}

function setLazerStack(next) {
  if (lazerStack && sameList(next, lazerStack)) return;
  lazerStack = next;
  renderAll();
  publishLazerStack();
  void saveConfig({ lazer_skin_stack: next }).catch((e) => ctx.store.setStatus(errorMessage(e)));
}

// The lazer stack the preview and export draw with (null = lazer's own skin).
function publishLazerStack() {
  const next = lazerStack ? [...lazerStack] : null;
  if (JSON.stringify(next) === JSON.stringify(ctx.store.get().lazerSkinStack)) return;
  ctx.store.set({ lazerSkinStack: next });
  void applyLazerScene();
}

// The drawer adds a layer. A quick pick replaces the applied top instead.
async function importStableFolder(folder, quick = false) {
  if (importing) return;
  importing = true;
  const previous = lazerShown();
  const name = lazerEntries.find(entry => entry.id === 'stable:' + folder)?.name ?? folder;
  ctx.store.setStatus(t('skins.importingFolder').replace('{name}', () => name));
  try {
    const done = unwrap(await invoke('lazer_skin_import_folder', { osuPath: ctx.store.get().osuPath || '', folder }));
    await refreshLazerSkins();
    if (imported.has('stable:' + folder)) imported.add(done.id);
    if (quick) {
      // A newer selection wins while the copy is in flight.
      if (sameList(previous, lazerShown())) {
        setLazerStack(replaceTop(previous, done.id));
        if (lazerDraft) setDraftFor(true, lazerDraft);
      }
    } else {
      const base = lazerDraft ?? lazerShown();
      setDraftFor(true, [done.id, ...base.filter((x) => x !== done.id)]);
      // Auto-apply already ran if the drawer closed while importing.
      if (!ctx.store.get().drawerOpen) commitLazerDraft();
    }
    renderAll();
    ctx.store.setStatus(t('status.ready'));
  } catch (e) {
    ctx.store.setStatus(errorMessage(e));
  } finally {
    importing = false;
  }
}

// A skin imported in lazer mode becomes the top layer at once (an explicit
// import action, as lazer selects what it imports); a pending lazer draft
// keeps its other edits and gains the new skin on top.
function useLazerSkin(id) {
  const pending = lazerDraft;
  setLazerStack([id, ...lazerShown().filter((x) => x !== id)]);
  if (pending) setDraftFor(true, [id, ...pending.filter((x) => x !== id)]);
  renderAll();
}

// A successful import also replaces the pending top, even if the same
// skin was already active. Closing settings must not undo the import.
function syncDraftTop(targetMode, id) {
  const lazer = targetMode === 'lazer';
  const pending = lazer ? lazerDraft : draft;
  if (!pending) return;
  setDraftFor(lazer, replaceTop(pending, id));
  renderAll();
}

function useStableSkin(id) {
  setStack(stackForOpen('stable', id));
  syncDraftTop('stable', id);
}

async function refreshLazerSkins() {
  const data = unwrap(await invoke('lazer_skins_list', { osuPath: ctx.store.get().osuPath || '' }));
  lazerEntries = data.skins || [];
  lazerCurrent = data.current || null;
  lazerInstalled = data.installed !== false;
  lazerLoaded = true;
  // Skins that vanished leave the stack (stable folders are never in it).
  const exists = (id) => lazerEntries.some((e) => e.id === id);
  if (lazerStack) lazerStack = lazerStack.filter(exists);
  if (lazerDraft) setDraftFor(true, lazerDraft.filter(exists));
  renderAll();
  publishLazerStack();
}

function setStack(next) {
  if (sameList(next, stack)) return;
  stack = next;
  renderAll();
  void requestRebuild();
}

// One rebuild at a time; stack edits made meanwhile trigger one more pass.
// `settled()` resolves when the current pass (and any queued one) is done.
let rebuildDone = Promise.resolve();

function requestRebuild(reason = 'skin') {
  // Folder and stack changes must run even when a loading session has
  // already picked up the new preferences. Only stack edits need saving.
  if (!queuedRebuild || queuedRebuild === 'preferences' || reason === 'skin') queuedRebuild = reason;
  if (rebuilding) return rebuildDone;
  rebuilding = true;
  rebuildDone = (async () => {
    try {
      do {
        const next = queuedRebuild;
        queuedRebuild = null;
        await changeSkin(next);
      } while (queuedRebuild);
    } finally {
      rebuilding = false;
    }
  })();
  return rebuildDone;
}

// The loaded session remains authoritative until its replacement is ready.
function preferencesChanged(s) {
  return s.textureMode !== requestedTextureMode(s) || s.activePreviewHeight !== s.previewHeight
    || s.activeStableSkinSource !== s.stableSkinSource;
}

function refreshPreferences() {
  const s = ctx.store.get();
  if (s.open && preferencesChanged(s)) void requestRebuild('preferences');
}

function settled() {
  return rebuildDone;
}

async function refreshSkins(targetMode = mode) {
  const s = ctx.store.get();
  if (targetMode === 'lazer' || isLazer() || lazerLoaded) await refreshLazerSkins();
  skinEntries = unwrap(await invoke('skins_list', { osuPath: s.osuPath || '' })).skins || [];
  // Skins that vanished from disk leave the stack.
  const exists = (id) => skinEntries.some((x) => x.id === id);
  stack = stack.filter(exists);
  if (draft) setDraftFor(false, draft.filter(exists));
  renderAll();
}

// The replacement keeps the current song clock and advances judgement
// to the playhead on the next frame.
async function changeSkin(reason) {
  if (reason === 'skin') {
    // Keep the in-memory change if persistence fails.
    try {
      await saveConfig({ skin_stack: currentStack() });
    } catch (e) {
      ctx.store.setStatus(errorMessage(e));
    }
  }
  // A session opening (e.g. a replay dropped meanwhile) holds the gate:
  // wait for it instead of dropping the applied stack, then rebuild that
  // session with it. Nothing may await between the wait and the claim.
  while (sessionRebuildActive()) await waitSessionIdle();
  // A newer stack has its own save and reload queued. Let that pass
  // read the latest stack once, even if the picks happened in one turn.
  if (queuedRebuild === 'skin') return;
  const skinStack = currentStack();
  const s = ctx.store.get();
  if (!s.open || (reason === 'preferences' && !preferencesChanged(s))) return;
  if (!s.chartPath && !s.osrPath) return;
  if (!beginSessionRebuild()) return;
  try {
    startLoading('load.skin');
    stepLoading(0.1, 'load.stage.read');
    const source = s.chartPath
      ? { chartPath: s.chartPath, rate: s.rate, tempId: s.tempId }
      : { osrPath: s.osrPath, replayChartPath: s.replayChartPath, tempId: s.tempId };
    const { data, loadedSkin } = await loadPreviewData(ctx, source, skinStack);
    // A pick during the read supersedes this result before the expensive
    // WASM constructor, first repaint and GPU transfer.
    if (queuedRebuild === 'skin') {
      finishLoading();
      return;
    }
    stepLoading(0.6, 'load.stage.session');
    // Auto loads are timestamped on read. A rebuild keeps the original play date used by export.
    const next = source.chartPath
      ? createAutoPreview({ ...data, date_text: s.dateText }, source.rate, s.introActions)
      : createReplayPreview(data, s.introActions);
    const wasGpu = s.pipeline === 'gpu';
    setRebuiltSession(next, {
      pipeline: 'cpu', ...loadedSkin, skinStack,
      osuLocalOffsetMs: source.chartPath ? s.osuLocalOffsetMs : chartOffset(data.local_offset_ms),
    });
    // 分批加载：缓冲门背景 + 结算/选曲家族后台分片热更新。
    setBufferBackground(`data:image/png;base64,${data.images['__bg__.png'] || ''}`);
    void kickDeferredLoad(data);
    ctx.transport.render(ctx.store.get().nowMs);
    stepLoading(0.8, 'load.stage.gpu');
    await ctx.gpu.reattachAfterReload(wasGpu);
    // As in features/drop: in lazer mode the card waits for the scene.
    if (ctx.store.get().renderMode === 'lazer') {
      stepLoading(0.9, 'load.stage.scene');
      await lazerSceneReady();
    }
    finishLoading();
  } catch (e) {
    failLoading();
    ctx.store.setStatus(errorMessage(e));
  } finally {
    endSessionRebuild();
  }
}

// Startup shell init: load config, auto-detect the osu! path when unset
// (persisting a hit), fill the skin list, restore the saved stack (a saved
// single-skin `last_skin` becomes a one-skin stack).
async function initShell() {
  const cfg = unwrap(await invoke('config_load'));
  // The lazer stack needs no stable install.
  lazerStack = Array.isArray(cfg.lazer_skin_stack) ? cfg.lazer_skin_stack : null;
  ctx.store.set({ lazerSkinStack: lazerStack ? [...lazerStack] : null });
  let osuPath = cfg.osu_path;
  if (!osuPath) {
    const detected = unwrap(await invoke('osu_detect_path'))?.path;
    if (detected) {
      osuPath = detected;
    }
  }
  if (osuPath) ctx.store.set({ osuPath });
  const migrated = !Array.isArray(cfg.skin_stack);
  stack = migrated ? (cfg.last_skin ? [cfg.last_skin] : []) : cfg.skin_stack;
  // refreshSkins drops skins that no longer exist (renamed/deleted).
  await refreshSkins();
  ctx.store.set({ skinStack: currentStack() });
  ctx.store.setStatus(t('status.ready'));
  if (migrated && osuPath) await saveConfig({ skin_stack: currentStack(), last_skin: null });
  if (!cfg.osu_path && osuPath) await saveConfig({ osu_path: osuPath });
}

function refreshLabels() {
  const searchHint = t('skins.search');
  search.placeholder = searchHint;
  search.setAttribute('aria-label', searchHint);
}

export default {
  id: 'skins',
  init(ctxRef) {
    ctx = ctxRef;
    search = $('skin-search');
    listEl = $('skin-list');
    stackEl = $('skin-stack');
    noteEl = $('skin-mode-note');
    applyBarEl = $('skin-apply-bar');
    updatePicker = createQuickPicker({
      entries, choose: chooseQuick, manage: () => ctx.drawer.openTab('skins'),
    });
    $('skin-apply').addEventListener('click', (e) => {
      applyShownDraft();
      e.currentTarget.blur(); // keep Space = play/pause
    });
    $('skin-revert').addEventListener('click', (e) => {
      revertDraft();
      e.currentTarget.blur();
    });
    ctx.skins = {
      initShell, refreshSkins, currentStack, refreshPreferences, reload: requestRebuild,
      stackForOpen, syncDraftTop, useStableSkin, useLazerSkin, showImported, applyDraft, settled, lazerSceneReady,
    };
    renderAll();

    search.addEventListener('input', () => {
      if (imported.size) clearImported();
      else renderRows();
    });
    $('settings-search').addEventListener('input', clearImported);
    search.addEventListener('keydown', (e) => {
      // Candidate selection belongs to the IME, including arrows and Enter.
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        moveActive(1);
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        moveActive(-1);
      } else if (e.key === 'Enter') {
        e.preventDefault();
        if (activeIndex >= 0 && rows[activeIndex]) add(rows[activeIndex]);
      }
    });
  },
  onState(s) {
    let redraw = false;
    if (!s.drawerOpen) clearImported();
    if (s.renderMode !== mode) {
      mode = s.renderMode;
      if (isLazer() && !lazerLoaded) {
        void refreshLazerSkins().catch((e) => ctx.store.setStatus(errorMessage(e)));
      }
      redraw = true;
    }
    // A fresh session can publish the previous ids after a quick change
    // with no preview. Detect the new array, then compare to the live stack.
    if (s.skinStack !== lastAppliedStack) {
      lastAppliedStack = s.skinStack;
      if (!rebuilding && !sameList(s.skinStack || [], stack)) {
        stack = [...(s.skinStack || [])];
        if (draft) setDraftFor(false, draft);
        redraw = true;
      }
    }
    // setSession schedules the scene load. Just reflect its stack here,
    // without publishing another change or starting a second scene load.
    if (s.lazerSkinStack !== lastLazerStack) {
      lastLazerStack = s.lazerSkinStack;
      if (!sameList(s.lazerSkinStack ?? null, lazerStack)) {
        lazerStack = s.lazerSkinStack ? [...s.lazerSkinStack] : null;
        if (lazerDraft) setDraftFor(true, lazerDraft);
        redraw = true;
      }
    }
    if (s.locale !== lastLocale) {
      lastLocale = s.locale;
      refreshLabels();
      redraw = true;
    }
    if (redraw) renderAll();
    else if (fallbackKey(s) !== lastFallback) {
      renderStack();
      renderQuick();
    }
  },
};
