// Update status and startup preference (docs/dev/frontend.md §9).
import { $ } from '../../core/dom.js';
import store from '../../core/store.js';
import { appVersion, errorMessage, openUrl } from '../../core/ipc.js';
import { createUpdateChecker, isNewer, normalizeVersion } from './check.js';

const AUTO_KEY = 'mrr.update.auto.v1';
let checker;
let current = null;
let readingVersion = false;
let request = null;
let preferenceError = null;
let lastLocale = null;

function readPreference() {
  try {
    const value = localStorage.getItem(AUTO_KEY);
    if (value === null || value === 'true') return true;
    if (value === 'false') return false;
  } catch {
    // An unreadable preference may hide an explicit opt-out.
  }
  preferenceError = 'readError';
  return false;
}

function statusKey(result, available) {
  if (readingVersion) return 'reading';
  if (request) return 'checking';
  if (!current) return 'versionError';
  if (result.error) return result.error;
  if (available) return 'available';
  if (!result.fresh) return 'unchecked';
  return isNewer(current, result.latest) ? 'ahead' : 'upToDate';
}

function render() {
  const t = window.I18N.t;
  const result = checker.read();
  const available = isNewer(result.latest, current);
  $('update-current').textContent = current ?? '—';
  $('update-latest').textContent = result.latest ?? '—';
  $('update-version').textContent = available ? result.latest : '';
  $('update-notice').hidden = !available;

  const key = statusKey(result, available);
  const status = $('update-status');
  const failed = key === 'versionError' || key === 'limited' || key === 'failed';
  status.dataset.state = failed ? 'error' : key;
  const message = t('update.' + key);
  status.textContent = failed && available ? t('update.available') + ' · ' + message : message;
  $('update-check').disabled = readingVersion || !!request;
  $('update-storage-error').hidden = !preferenceError;
  $('update-storage-error').textContent = preferenceError ? t('update.' + preferenceError) : '';
}

async function check(automatic) {
  if (readingVersion || request) return;
  const enabledAtStart = $('update-auto').checked;
  if (!current) {
    readingVersion = true;
    render();
    try {
      current = normalizeVersion(await appVersion());
    } catch {
      current = null;
    }
    readingVersion = false;
  }
  if (!current || (automatic && (!enabledAtStart || !$('update-auto').checked || checker.read().fresh))) {
    render();
    return;
  }

  const task = request = { automatic };
  render();
  await checker.check();
  // A cancelled startup check can finish after the next manual one starts.
  if (request !== task) return;
  request = null;
  render();
}

function changePreference(event) {
  const enabled = event.currentTarget.checked;
  if (!enabled && request?.automatic) {
    request = null;
    checker.cancel();
  }
  try {
    localStorage.setItem(AUTO_KEY, String(enabled));
    preferenceError = null;
  } catch {
    preferenceError = 'saveError';
  }
  render();
}

export default {
  id: 'update',
  init() {
    checker = createUpdateChecker();
    const toggle = $('update-auto');
    toggle.checked = readPreference();
    toggle.addEventListener('change', changePreference);
    $('update-check').addEventListener('click', () => void check(false));
    const project = $('update-project');
    project.addEventListener('click', async event => {
      event.preventDefault();
      try {
        await openUrl(project.href);
      } catch (e) {
        store.setStatus(errorMessage(e));
      }
    });
    void check(true);
  },
  onState(s) {
    if (s.locale === lastLocale) return;
    lastLocale = s.locale;
    render();
  },
};
