const MANIFEST = 'https://raw.githubusercontent.com/AquaStoneLZS/mania-replay-renderer/main/version.json';
const RELEASE = 'https://api.github.com/repos/AquaStoneLZS/mania-replay-renderer/releases/latest';
const CACHE_KEY = 'mrr.update.check.v1';
const MAX_BYTES = 64 * 1024;
const SUCCESS_MS = 12 * 60 * 60 * 1000;
const RETRY_MS = 30 * 60 * 1000;

function parts(value) {
  const match = typeof value === 'string' && /^v?(\d+)\.(\d+)\.(\d+)$/.exec(value);
  if (!match) return null;
  const numbers = match.slice(1).map(Number);
  return numbers.every(Number.isSafeInteger) ? numbers : null;
}

export function normalizeVersion(value) {
  const version = parts(value);
  return version ? 'v' + version.join('.') : null;
}

export function isNewer(latest, current) {
  const a = parts(latest), b = parts(current);
  if (!a || !b) return false;
  const i = a.findIndex((n, k) => n !== b[k]);
  return i >= 0 && a[i] > b[i];
}

function load() {
  try {
    const text = localStorage.getItem(CACHE_KEY);
    if (!text || text.length > MAX_BYTES) return null;
    const record = JSON.parse(text);
    const { latest, checkedAt, error, releaseRetryAt } = record;
    if (!Number.isSafeInteger(checkedAt) || checkedAt < 0 || checkedAt > Date.now()) return null;
    if (![null, 'limited', 'failed'].includes(error)) return null;
    if (latest === null && !error) return null;
    if (normalizeVersion(latest) !== latest) return null;
    return { latest, error, checkedAt, releaseRetryAt: Number.isSafeInteger(releaseRetryAt) ? releaseRetryAt : 0 };
  } catch {
    return null;
  }
}

function releaseRetryAt(headers, now) {
  const retryAfter = headers.get('retry-after');
  if (retryAfter) {
    const at = /^\d+$/.test(retryAfter) ? now + Number(retryAfter) * 1000 : Date.parse(retryAfter);
    if (Number.isSafeInteger(at) && at >= now) return at;
  }
  if (headers.get('x-ratelimit-remaining') === '0') {
    const at = Number(headers.get('x-ratelimit-reset')) * 1000;
    if (Number.isSafeInteger(at) && at > now) return at;
  }
  return now + RETRY_MS;
}

async function fetchVersion(url, task, signal) {
  const cache = url === MANIFEST ? 'no-cache' : 'no-store';
  const response = await fetch(url, { signal, cache, credentials: 'omit', redirect: 'error' });
  if (signal.aborted) return null;
  if (!response.ok) {
    if (response.status === 403 || response.status === 429) {
      task.limited = true;
      if (url === RELEASE) task.releaseRetryAt = releaseRetryAt(response.headers, Date.now());
    }
    return null;
  }
  if (Number(response.headers.get('content-length')) > MAX_BYTES) return null;

  // Content-Length can be missing or refer to compressed bytes.
  const reader = response.body.getReader();
  const bytes = new Uint8Array(MAX_BYTES);
  let used = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (signal.aborted) return null;
    if (done) break;
    if (value.byteLength > MAX_BYTES - used) return null;
    bytes.set(value, used);
    used += value.byteLength;
  }
  const data = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(bytes.subarray(0, used)));
  if (data.draft || data.prerelease) return null;
  return normalizeVersion(url === RELEASE ? data.tag_name : data.version);
}

async function request(url, task) {
  const controller = new AbortController();
  task.controller = controller;
  const { signal } = controller;
  const stopped = new Promise(resolve => signal.addEventListener('abort', () => resolve(null), { once: true }));
  const timer = setTimeout(() => controller.abort(), 5000);
  try {
    return await Promise.race([fetchVersion(url, task, signal), stopped]);
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
    controller.abort();
  }
}

export function createUpdateChecker() {
  let cached = load();
  let active = null;

  function read() {
    const now = Date.now();
    if (!cached || cached.checkedAt > now) return { latest: null, error: null, fresh: false };
    const { latest, error, checkedAt } = cached;
    return { latest, error, fresh: now - checkedAt < (error ? RETRY_MS : SUCCESS_MS) };
  }

  async function run(task) {
    let latest = await request(MANIFEST, task);
    if (active !== task) return null;
    const previous = read().latest;
    const retryAt = cached?.releaseRetryAt ?? 0;
    const coolingDown = retryAt > Date.now();
    // A stale CDN response and a withdrawn release both look like a downgrade.
    // Only the Releases endpoint can confirm it. Keep the cache if unavailable.
    if (isNewer(previous, latest)) latest = null;
    if (!latest && !coolingDown) {
      latest = await request(RELEASE, task);
      if (active !== task) return null;
    }
    const error = latest ? null : (task.limited || coolingDown) ? 'limited' : 'failed';
    cached = {
      checkedAt: Date.now(), latest: latest ?? previous, error,
      releaseRetryAt: coolingDown ? retryAt : (task.releaseRetryAt ?? 0),
    };
    try {
      localStorage.setItem(CACHE_KEY, JSON.stringify(cached));
    } catch {
      // The in-memory record still works with storage disabled.
    }
    return read();
  }

  function check() {
    if (active) return active.promise;
    const task = {};
    active = task;
    task.promise = run(task).finally(() => {
      if (active === task) active = null;
    });
    return task.promise;
  }

  function cancel() {
    const task = active;
    active = null;
    task?.controller.abort();
  }

  return { read, check, cancel };
}
