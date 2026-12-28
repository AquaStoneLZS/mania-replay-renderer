// The dialog owns focus throughout a move, including the final config write.
import { el, $ } from '../../core/dom.js';
import { invoke, unwrap, pickDirectory, errorMessage } from '../../core/ipc.js';
import { waitSessionIdle } from '../../core/session-gate.js';

export function movedPaths(state, oldRoot, newRoot) {
  const normal = path => path.replaceAll('\\', '/').replace(/\/+$/, '');
  const prefix = normal(oldRoot) + '/';
  const changes = {};
  for (const key of ['chartPath', 'replayChartPath', 'audioPath']) {
    const path = state[key] && normal(state[key]);
    if (path && path.toLowerCase().startsWith(prefix.toLowerCase())) {
      const suffix = path.slice(prefix.length);
      changes[key] = newRoot.includes('\\')
        ? normal(newRoot + '/' + suffix).replaceAll('/', '\\')
        : normal(newRoot + '/' + suffix);
    }
  }
  return changes;
}

export function initLibrary(ctx) {
  const dialog = $('library-dialog');
  const status = $('library-status');
  const t = (key, vars) => window.I18N.t('library.' + key, vars);
  let data, locale, wasOpen, busy = false, generation = 0;

  function show(text) {
    status.textContent = text;
    status.hidden = !text;
  }

  function paint() {
    if (!data) return;
    $('library-path').textContent = data.root;
    $('library-measure').disabled = !data.available;
    let count = data.available ? t('count', { n: data.charts }) : t('unavailable');
    if (data.bytes != null) {
      const gb = data.bytes >= 1024 ** 3;
      const size = data.bytes / 1024 ** (gb ? 3 : 2);
      count += ' · ' + size.toLocaleString(locale, { maximumFractionDigits: 2 }) + (gb ? ' GiB' : ' MiB');
    }
    $('library-count').textContent = count;
    $('library-folders').replaceChildren(...data.external.map(path =>
      el('div', { class: 'library-line' }, [
        el('span', { text: path }),
        el('button', {
          type: 'button', class: 'link-btn', text: t('remove'), 'aria-label': t('remove') + ' ' + path,
          onclick: () => change('remove', path),
        }),
      ])));
  }

  async function refresh(measure = false) {
    const request = ++generation;
    try {
      const result = unwrap(await invoke('library_info', { measure }));
      if (request !== generation) return;
      data = result;
      paint();
    } catch (e) {
      if (request === generation) show(errorMessage(e));
    }
  }

  async function change(action, path) {
    if (busy) return;
    if (ctx.import.isRunning()) {
      show(window.I18N.t('status.importing'));
      return;
    }
    busy = true;
    show('');
    try {
      if (!path) path = await pickDirectory();
      if (!path) return;
      if (action === 'choose') {
        if (!data) await refresh();
        if (!data) return;
        $('library-target').textContent = path;
        dialog.returnValue = '';
        dialog.showModal();
        action = await new Promise(resolve => {
          dialog.addEventListener('close', () => resolve(dialog.returnValue), { once: true });
        });
        if (!action) return;
        $('library-progress').hidden = false;
        dialog.querySelector('form').hidden = true;
        dialog.showModal();
        await ctx.skins.settled();
        await waitSessionIdle();
        if (action === 'migrate' && (ctx.exporter.isRunning() || ctx.store.get().exporting)) {
          throw new Error(t('exporting'));
        }
      }
      show(t('busy'));
      ++generation;
      const old = data?.root;
      const result = unwrap(await invoke('library_change', { action, path }));
      if (old && action === 'migrate') {
        ctx.store.set(movedPaths(ctx.store.get(), old, result.root));
      }
      data = result;
      paint();
      ctx.recent.libraryChanged();
      show(t(data.cleanupPending ? 'pending' : 'done'));
    } catch (e) {
      show(errorMessage(e));
    } finally {
      if (dialog.open) dialog.close();
      $('library-progress').hidden = true;
      dialog.querySelector('form').hidden = false;
      busy = false;
    }
  }

  dialog.addEventListener('keydown', e => e.stopPropagation());
  dialog.addEventListener('cancel', e => {
    if (!$('library-progress').hidden) e.preventDefault();
  });
  $('library-change').addEventListener('click', () => change('choose'));
  $('library-add').addEventListener('click', () => change('add'));
  $('library-measure').addEventListener('click', async e => {
    e.currentTarget.disabled = true;
    show(t('busy'));
    await refresh(true);
    if (status.textContent === t('busy')) show('');
    $('library-measure').disabled = !data?.available;
  });

  return {
    refresh,
    isChanging: () => busy,
    render(state) {
      if (locale !== state.locale) {
        locale = state.locale;
        paint();
      }
      if (state.drawerOpen && !wasOpen && !busy) void refresh();
      wasOpen = state.drawerOpen;
    },
  };
}
