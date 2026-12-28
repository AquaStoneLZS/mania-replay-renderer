import { errorMessage, pickDirectory, pickFiles } from '../../core/ipc.js';
import { sessionRebuildActive } from '../../core/session-gate.js';
import { play as playSound } from '../../core/sfx.js';

const charts = ['osu', 'osz', 'zip'];
const all = ['osr', ...charts, 'osk'];

// Keep arbitrary directory names (including dots) for the backend to inspect.
export function routeFiles(paths, pending) {
  const replays = paths.filter(path => /\.osr$/i.test(path));
  if (replays.length > 1) return { error: 'drop.multiReplay' };
  if (paths.some(path => /\.7z$/i.test(path))) return { error: 'import.sevenz' };
  const replay = replays.length ? { osrPath: replays[0], recent: null } : pending;
  if (replay) {
    const skins = paths.filter(path => /\.osk$/i.test(path));
    return {
      replay: skins.length ? { ...replay, skins } : replay,
      paths: paths.filter(path => path !== replay.osrPath && !/\.osk$/i.test(path)),
    };
  }
  if (paths.length > 1 && paths.every(path => /\.osk$/i.test(path))) return { skins: paths };
  if (paths.length !== 1) return { error: 'drop.single' };
  const [path] = paths;
  if (/\.(osz|osk|zip)$/i.test(path)) return { pkg: path };
  if (/\.osu$/i.test(path)) return { chart: path };
  return { error: 'drop.unsupported' };
}

export function initFiles(ctx, openReplay, openAutoSession) {
  const $ = id => document.getElementById(id);
  const dialog = $('match-dialog');
  const reason = $('match-reason');
  const t = key => window.I18N.t(key);
  let pending = null;
  let generation = 0;
  let dragging = false;

  function explain(text, error) {
    reason.textContent = text;
    reason.classList.toggle('is-error', error);
    if (error && !window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      // A fast retry can return the same error before the dialog repaints.
      reason.animate({ translate: ['0', '-5px', '4px', '-2px', '0'] }, 240);
    }
  }

  function notify(text) {
    playSound('UI/notification-error');
    if (dialog.open) explain(text, true);
    else ctx.store.setStatus(text);
  }

  function clearPending() {
    ++generation;
    pending = null;
    if (dialog.open) dialog.close();
  }

  function cancel() {
    if (dialog.open) playSound('UI/dialog-pop-out');
    clearPending();
  }

  // A later drop or cancellation invalidates any outstanding picker and skin
  // wait. Once the session gate is claimed, reject competing opens instead.
  async function dispatch(route, request = ++generation) {
    if (route.error) return notify(t(route.error));
    await ctx.skins.settled();
    if (request !== generation || $('library-dialog').open) return;
    if (ctx.store.get().exporting) return notify(t('export.busy'));
    if (ctx.library.isChanging()) return notify(t('library.busy'));
    if (ctx.import.isRunning()) return notify(t('status.importing'));
    if (sessionRebuildActive()) return notify(t('drop.busy'));
    if (route.skins) return ctx.import.runSkins(route.skins);
    if (route.pkg) return ctx.import.runFile(route.pkg);
    if (route.chart) return openAutoSession(route.chart, false, 1.0);

    const retrying = dialog.open;
    clearPending();
    const { osrPath, recent, skins } = route.replay;
    const code = await openReplay(osrPath, false, recent, route.paths, skins);
    if (code === 'opened') {
      if (retrying || skins || route.paths.length) playSound('SongSelect/confirm-selection');
      return;
    }
    if (!code) return;
    ++generation;
    pending = route.replay;
    const map = recent?.beatmap;
    $('match-replay').textContent = map?.title
      ? map.title + (map.version ? ' [' + map.version + ']' : '')
      : osrPath.split(/[\\/]/).pop();
    const error = retrying || code !== 'missing';
    dialog.showModal();
    explain(t('match.' + code), error);
    playSound(error ? 'UI/notification-error' : 'UI/dialog-pop-in');
  }

  async function pick(folder = false) {
    const request = ++generation;
    try {
      if (folder) {
        const path = await pickDirectory();
        if (path && request === generation) await dispatch({ replay: pending, paths: [path] }, request);
        return;
      }
      const paths = await pickFiles([{ name: 'osu!', extensions: pending ? [...charts, 'osk'] : all }]);
      if (paths?.length && request === generation) await dispatch(routeFiles(paths, pending), request);
    } catch (e) {
      if (request === generation) notify(errorMessage(e));
    }
  }

  $('match-files').addEventListener('click', () => void pick());
  $('match-folder').addEventListener('click', () => void pick(true));
  $('match-local').addEventListener('click', () => void dispatch({ replay: pending, paths: [] }));
  $('match-cancel').addEventListener('click', cancel);
  dialog.addEventListener('cancel', cancel);
  dialog.addEventListener('mousedown', e => e.stopPropagation());
  // Let the native dialog handle Esc/Tab/Enter before app-wide shortcuts.
  window.addEventListener('keydown', e => {
    if (dialog.open || $('skin-destination').open) e.stopImmediatePropagation();
  }, true);

  $('open-replay-btn').addEventListener('click', () => void pick());
  $('dock-open-btn').addEventListener('click', e => {
    e.currentTarget.blur();
    void pick();
  });
  const webview = window.__TAURI__.webview.getCurrentWebview();
  webview.onDragDropEvent(({ payload }) => {
    if ($('skin-destination').open) return;
    const over = payload.type === 'enter' || payload.type === 'over';
    if (over && !dragging) playSound('UI/default-hover', 0.02);
    dragging = over;
    $('stage').classList.toggle('stage--drop-over', over && !dialog.open);
    dialog.classList.toggle('is-over', over && dialog.open);
    if (payload.type === 'drop' && payload.paths?.length) {
      void dispatch(routeFiles(payload.paths, pending));
    }
  });
  // A lazer replay from the recent list need not have an .osr extension.
  return (osrPath, recent) => dispatch({ replay: { osrPath, recent }, paths: [] });
}
