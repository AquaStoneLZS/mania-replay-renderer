import assert from 'node:assert/strict';
import test from 'node:test';
import { createUpdateChecker, isNewer, normalizeVersion } from '../../src/js/features/update/check.js';

const api = 'https://api.github.com/repos/AquaStoneLZS/mania-replay-renderer/releases/latest';
const manifestUrl = 'https://raw.githubusercontent.com/AquaStoneLZS/mania-replay-renderer/main/version.json';
const key = 'mrr.update.check.v1';
const empty = { latest: null, error: null, fresh: false };
const success = { latest: 'v1.3.1', error: null, fresh: true };
const flush = () => new Promise(resolve => setImmediate(resolve));
const release = tag_name => Response.json({ tag_name, draft: false, prerelease: false });
const manifest = version => Response.json({ version });
const status = (status, headers) => new Response(null, { status, headers });

function fixture(t, ...responses) {
  const calls = [];
  const storage = new Map();
  const original = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: { getItem: k => storage.get(k) ?? null, setItem: (k, v) => storage.set(k, v) },
  });
  t.after(() => {
    if (original) Object.defineProperty(globalThis, 'localStorage', original);
    else delete globalThis.localStorage;
  });
  t.mock.method(globalThis, 'fetch', async (url, options) => {
    calls.push({ url, options });
    const next = responses.shift();
    if (next instanceof Error) throw next;
    return next;
  });
  return { checker: createUpdateChecker(), calls, storage };
}

test('only full three-part versions compare, by numeric component', () => {
  assert.equal(normalizeVersion('1.2.3'), 'v1.2.3');
  assert.equal(normalizeVersion('v1.2.3'), 'v1.2.3');
  assert.equal(isNewer('v1.10.0', '1.9.99'), true);
  assert.equal(isNewer('2.0.0', 'v1.10.0'), true);
  assert.equal(isNewer('1.2.3', 'v1.2.3'), false);
  assert.equal(isNewer('v1.2.3', '1.2.4'), false);
  for (const bad of [null, 3, ['3.2.1'], '3.2', '3.2.1.0', '3.2.1-beta', 'v3.2.1+dev', ' 3.2.1', 'V3.2.1',
    '9007199254740992.2.1']) {
    assert.equal(normalizeVersion(bad), null);
    assert.equal(isNewer(bad, '1.0.0'), false);
    assert.equal(isNewer('9.0.0', bad), false);
  }
});

test('a valid manifest is sufficient, concurrent calls share it, and manual checks revalidate', async t => {
  t.mock.timers.enable({ apis: ['Date'], now: 1000 });
  const { checker, calls, storage } = fixture(t, manifest('1.3.1'), manifest('v1.3.2'));
  assert.deepEqual(checker.read(), empty);
  const pending = checker.check();
  assert.equal(checker.check(), pending);
  assert.deepEqual(await pending, success);
  assert.deepEqual(calls.map(c => c.url), [manifestUrl]);
  assert.equal(calls[0].options.cache, 'no-cache');
  assert.deepEqual([...storage.keys()], [key]);
  const restored = createUpdateChecker();
  assert.equal((await checker.check()).latest, 'v1.3.2');
  assert.equal(calls.length, 2);
  t.mock.timers.tick(12 * 3600000 - 1);
  assert.deepEqual(restored.read(), success);
  t.mock.timers.tick(1);
  assert.deepEqual(restored.read(), { ...success, fresh: false });
});

test('an unavailable or invalid manifest falls back to the fixed releases endpoint', async t => {
  const invalid = [status(404), status(500), new Error('offline'), new Response('{'), manifest('v3.0.0-rc'),
    Response.json({ version: '3.0.0', draft: true }), release('3.0.0')];
  const { checker, calls } = fixture(t, ...invalid.flatMap(r => [r, release('1.3.1')]));
  for (const _ of invalid) assert.deepEqual(await checker.check(), success);
  assert.deepEqual(calls.map(c => c.url), invalid.flatMap(() => [manifestUrl, api]));
  for (const { url, options } of calls) {
    assert.equal(options.credentials, 'omit');
    assert.equal(options.redirect, 'error');
    assert.equal(options.cache, url === manifestUrl ? 'no-cache' : 'no-store');
  }
});

test('failed checks preserve the previous version and the API resolves a lagging manifest', async t => {
  t.mock.timers.enable({ apis: ['Date'], now: 1000 });
  const { checker, calls } = fixture(t, manifest('1.3.1'), status(503), status(503), manifest('1.2.0'), release('1.3.1'));
  assert.deepEqual(await checker.check(), success);
  const failed = { ...success, error: 'failed' };
  assert.deepEqual(await checker.check(), failed);
  t.mock.timers.tick(30 * 60000 - 1);
  assert.deepEqual(createUpdateChecker().read(), failed);
  t.mock.timers.tick(1);
  assert.deepEqual(checker.read(), { ...failed, fresh: false });
  assert.deepEqual(await checker.check(), success);
  assert.deepEqual(calls.map(c => c.url), [manifestUrl, manifestUrl, api, manifestUrl, api]);
});

test('a corrected manifest can replace a cached higher version only after confirmation', async t => {
  t.mock.timers.enable({ apis: ['Date'], now: 1000 });
  const { checker, calls } = fixture(t, manifest('1.5.0'), manifest('1.3.1'), status(429, { 'Retry-After': '60' }),
    manifest('1.3.1'), manifest('1.3.1'), release('1.3.1'));
  await checker.check();
  const limited = { latest: 'v1.5.0', error: 'limited', fresh: true };
  assert.deepEqual(await checker.check(), limited);
  assert.deepEqual(await createUpdateChecker().check(), limited);
  t.mock.timers.tick(60_000);
  assert.deepEqual(await createUpdateChecker().check(), success);
  assert.deepEqual(createUpdateChecker().read(), success);
  assert.deepEqual(calls.map(c => c.url), [manifestUrl, manifestUrl, api, manifestUrl, manifestUrl, api]);
});

for (const [statusCode, headers, wait] of [
  [429, { 'Retry-After': '60' }, 60_000],
  [429, { 'Retry-After': new Date(91_000).toUTCString() }, 90_000],
  [403, { 'X-RateLimit-Remaining': '0', 'X-RateLimit-Reset': '121' }, 120_000],
  [403, {}, 30 * 60_000],
]) {
  test(`API cooldown is persistent and leaves manifest checks available (${statusCode}/${wait})`, async t => {
    t.mock.timers.enable({ apis: ['Date'], now: 1000 });
    const { checker, calls } = fixture(t, status(503), status(statusCode, headers), manifest('1.3.1'),
      status(503), status(503), release('1.3.1'));
    assert.deepEqual(await checker.check(), { latest: null, error: 'limited', fresh: true });
    assert.deepEqual(await createUpdateChecker().check(), success);
    t.mock.timers.tick(wait - 1);
    assert.deepEqual(await createUpdateChecker().check(), { ...success, error: 'limited' });
    t.mock.timers.tick(1);
    assert.deepEqual(await createUpdateChecker().check(), success);
    assert.deepEqual(calls.map(c => c.url), [manifestUrl, api, manifestUrl, manifestUrl, manifestUrl, api]);
  });
}

test('64 KiB limit counts streamed bytes even with a misleading Content-Length', async t => {
  const data = new TextEncoder().encode(JSON.stringify({ version: '1.3.1', padding: '测试' }));
  const exact = new Uint8Array(65536).fill(32);
  exact.set(data);
  const oversized = new Response(new ReadableStream({ start(c) {
    c.enqueue(exact);
    c.enqueue(Uint8Array.of(32));
    c.close();
  } }), { headers: { 'Content-Length': '12' } });
  const { checker, calls } = fixture(t, oversized, release('1.3.0'), new Response(exact));
  assert.equal((await checker.check()).latest, 'v1.3.0');
  assert.deepEqual(await checker.check(), success);
  assert.deepEqual(calls.map(c => c.url), [manifestUrl, api, manifestUrl]);
});

test('declared oversize skips a stalled body and the API fallback rejects drafts and prereleases', async t => {
  const oversized = new Response(new ReadableStream(), { headers: { 'Content-Length': '65537' } });
  const { checker } = fixture(t, oversized, release('1.3.1'), status(502), manifest('2.0.0'),
    status(502), Response.json({ tag_name: '2.0.0', draft: true }),
    status(502), Response.json({ tag_name: '2.0.0', prerelease: true }));
  assert.deepEqual(await checker.check(), success);
  for (let i = 0; i < 3; i++) {
    assert.deepEqual(await checker.check(), { ...success, error: 'failed' });
  }
});

test('each source gets five seconds including its response body', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const { checker, calls } = fixture(t, new Response(new ReadableStream()), new Promise(() => {}));
  const pending = checker.check();
  await flush();
  t.mock.timers.tick(4999);
  assert.equal(calls.length, 1);
  t.mock.timers.tick(1);
  await flush();
  assert.equal(calls[0].options.signal.aborted, true);
  assert.equal(calls.length, 2);
  t.mock.timers.tick(5000);
  assert.deepEqual(await pending, { latest: null, error: 'failed', fresh: true });
  assert.equal(calls[1].options.signal.aborted, true);
});

test('cancellation prevents fallback and a late reply cannot replace a newer check', async t => {
  const late = Promise.withResolvers();
  const { checker, calls, storage } = fixture(t, late.promise, manifest('1.3.1'));
  const pending = checker.check();
  checker.cancel();
  assert.equal(calls[0].options.signal.aborted, true);
  const next = checker.check();
  assert.equal(await pending, null);
  assert.deepEqual(await next, success);
  late.resolve(manifest('v9.9.9'));
  await flush();
  assert.equal(storage.size, 1);
  assert.deepEqual(createUpdateChecker().read(), success);
  assert.deepEqual(calls.map(c => c.url), [manifestUrl, manifestUrl]);
});

test('cancelling a fallback body preserves the previous success without recording an error', async t => {
  const { checker, calls, storage } = fixture(t, manifest('1.3.1'), status(503), new Response(new ReadableStream()));
  await checker.check();
  const previous = storage.get(key);
  const pending = checker.check();
  await flush();
  assert.equal(calls.length, 3);
  checker.cancel();
  assert.equal(await pending, null);
  assert.equal(storage.get(key), previous);
  assert.deepEqual(checker.read(), success);
});

test('invalid and future caches are ignored, blocked storage still allows a session cache', async t => {
  const { checker, storage } = fixture(t, manifest('1.3.1'), manifest('1.3.1'));
  await checker.check();
  const saved = JSON.parse(storage.get(key));
  for (const invalid of ['{', 'null', '{}', JSON.stringify({ ...saved, checkedAt: Date.now() + 60000 }),
    JSON.stringify({ ...saved, latest: 'v2.0.0-dev' }), JSON.stringify({ ...saved, error: 'unknown' })]) {
    storage.set(key, invalid);
    assert.deepEqual(createUpdateChecker().read(), empty);
  }
  Object.defineProperty(globalThis, 'localStorage', { get() { throw new Error('blocked'); } });
  const blocked = createUpdateChecker();
  assert.deepEqual(blocked.read(), empty);
  assert.deepEqual(await blocked.check(), success);
  assert.deepEqual(blocked.read(), success);
});
