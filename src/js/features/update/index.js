// Update notice (docs/dev/frontend.md §9): once per start, ask GitHub for the
// newest release. When it is newer than this program, a button at the top
// right of the start screen opens the release page in the browser; nothing is
// downloaded here. This is the app's only network request. A failed check
// (offline, rate limit) only goes to the log.

import { $ } from '../../core/dom.js';
import store from '../../core/store.js';
import { appVersion, errorMessage, openUrl } from '../../core/ipc.js';
import { logLine } from '../../core/log.js';

// `latest` leaves out drafts and pre-releases.
const LATEST_API = 'https://api.github.com/repos/AquaStoneLZS/mania-replay-renderer/releases/latest';
const LATEST_PAGE = 'https://github.com/AquaStoneLZS/mania-replay-renderer/releases/latest';

let button = null;
let lastLocale = null;

// 'v1.2.0' or '1.2.0' -> [1, 2, 0]; anything else -> null.
function parseVersion(text) {
  const m = /^v?(\d+)\.(\d+)\.(\d+)$/.exec(text);
  return m && m.slice(1).map(Number);
}

function isNewer(latest, current) {
  const a = parseVersion(latest);
  const b = parseVersion(current);
  if (!a || !b) return false;
  const i = a.findIndex((n, k) => n !== b[k]);
  return i >= 0 && a[i] > b[i];
}

async function check() {
  try {
    const res = await fetch(LATEST_API, { cache: 'no-store' });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const { tag_name: tag } = await res.json();
    if (!isNewer(tag, await appVersion())) return;
    $('update-version').textContent = tag;
    button.hidden = false;
  } catch (e) {
    logLine('warn', `update check failed: ${e?.message ?? e}`);
  }
}

export default {
  id: 'update',
  init() {
    button = $('update-btn');
    button.addEventListener('click', () => {
      openUrl(LATEST_PAGE).catch((e) => store.setStatus(errorMessage(e)));
    });
    void check();
  },
  onState(s) {
    if (s.locale === lastLocale) return;
    lastLocale = s.locale;
    button.title = window.I18N.t('update.open');
  },
};
