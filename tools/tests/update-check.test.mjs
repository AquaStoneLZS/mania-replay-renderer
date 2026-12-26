import assert from 'node:assert/strict';
import test from 'node:test';
import { createUpdateChecker, isNewer, normalizeVersion } from '../../src/js/features/update/check.js';

const api = 'https://api.github.com/repos/AquaStoneLZS/mania-replay-renderer/releases/latest';
const fallback = 'https://raw.githubusercontent.com/AquaStoneLZS/mania-replay-renderer/main/version.json';
const key = 'mrr.update.check.v1';
const empty = { latest: null, error: null, fresh: false };
const success = { latest: 'v1.3.1', error: null, fresh: true };
const flush = () => new Promise(resolve => setImmediate(resolve));
const release = tag_name => Response.json({ tag_name, draft: false, prerelease: false });
const status = status => new Response(null, { status });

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

test('concurrent callers share a request, manual checks bypass a fresh cache', async t => {
  t.mock.timers.enable({ apis: ['Date'], now: 1000 });
  const { checker, calls, storage } = fixture(t, release('1.3.1'), release('v1.3.2'));
  assert.deepEqual(checker.read(), empty);
  const pending = checker.check();
  assert.equal(checker.check(), pending);
  assert.deepEqual(await pending, success);
  assert.deepEqual(calls.map(c => c.url), [api]);
  assert.deepEqual([...storage.keys()], [key]);
  const restored = createUpdateChecker();
  assert.equal((await checker.check()).latest, 'v1.3.2');
  assert.equal(calls.length, 2);
  t.mock.timers.tick(12 * 3600000 - 1);
  assert.deepEqual(restored.read(), success);
  t.mock.timers.tick(1);
  assert.deepEqual(restored.read(), { ...success, fresh: false });
});

test('HTTP, network, malformed, draft and prerelease responses use only the fixed fallback', async t => {
  const invalid = [status(403), status(500), new Error('offline'), new Response('{'), release('v3.0.0-rc'),
    Response.json({ tag_name: '3.0.0', draft: true }), Response.json({ tag_name: '3.0.0', prerelease: true })];
  const { checker, calls } = fixture(t, ...invalid.flatMap(r => [r, Response.json({ version: '1.3.1' })]));
  for (const _ of invalid) assert.deepEqual(await checker.check(), success);
  assert.deepEqual(calls.map(c => c.url), invalid.flatMap(() => [api, fallback]));
  for (const { options } of calls) {
    assert.equal(options.credentials, 'omit');
    assert.equal(options.redirect, 'error');
    assert.equal(options.cache, 'no-store');
  }
});

test('failures retain the latest version, expire after 30 minutes and distinguish rate limits', async t => {
  t.mock.timers.enable({ apis: ['Date'], now: 1000 });
  const { checker } = fixture(t, release('1.3.1'), status(429), status(503), status(403), new Error('offline'),
    status(500), Response.json({ version: '2.0.0-beta' }), status(404), Response.json({ version: '1.2.0' }));
  assert.deepEqual(await checker.check(), success);
  for (let i = 0; i < 2; i++) {
    assert.deepEqual(await checker.check(), { ...success, error: 'limited' });
  }
  const failed = { ...success, error: 'failed' };
  assert.deepEqual(await checker.check(), failed);
  t.mock.timers.tick(30 * 60000 - 1);
  assert.deepEqual(createUpdateChecker().read(), failed);
  t.mock.timers.tick(1);
  assert.deepEqual(checker.read(), { ...failed, fresh: false });
  assert.deepEqual(await checker.check(), success);
});

test('64 KiB limit counts streamed bytes even with a misleading Content-Length', async t => {
  const data = new TextEncoder().encode(JSON.stringify({ tag_name: '1.3.1', body: '测试' }));
  const exact = new Uint8Array(65536).fill(32);
  exact.set(data);
  const oversized = new Response(new ReadableStream({ start(c) {
    c.enqueue(exact);
    c.enqueue(Uint8Array.of(32));
    c.close();
  } }), { headers: { 'Content-Length': '12' } });
  const { checker, calls } = fixture(t, oversized, Response.json({ version: '1.3.0' }), new Response(exact));
  assert.equal((await checker.check()).latest, 'v1.3.0');
  assert.deepEqual(await checker.check(), success);
  assert.deepEqual(calls.map(c => c.url), [api, fallback, api]);
});

test('declared oversize skips a stalled body and fallback rejects release fields and drafts', async t => {
  const oversized = new Response(new ReadableStream(), { headers: { 'Content-Length': '65537' } });
  const { checker } = fixture(t, oversized, Response.json({ version: '1.3.1' }), status(502), release('2.0.0'),
    status(502), Response.json({ version: '2.0.0', draft: true }), status(502), status(429));
  assert.deepEqual(await checker.check(), success);
  for (const error of ['failed', 'failed', 'limited']) {
    assert.deepEqual(await checker.check(), { ...success, error });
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
  const { checker, calls, storage } = fixture(t, late.promise, release('1.3.1'));
  const pending = checker.check();
  checker.cancel();
  assert.equal(calls[0].options.signal.aborted, true);
  const next = checker.check();
  assert.equal(await pending, null);
  assert.deepEqual(await next, success);
  late.resolve(release('v9.9.9'));
  await flush();
  assert.equal(storage.size, 1);
  assert.deepEqual(createUpdateChecker().read(), success);
  assert.deepEqual(calls.map(c => c.url), [api, api]);
});

test('cancelling a fallback body preserves the previous success without recording an error', async t => {
  const { checker, calls, storage } = fixture(t, release('1.3.1'), status(403), new Response(new ReadableStream()));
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
  const { checker, storage } = fixture(t, release('1.3.1'), release('1.3.1'));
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
