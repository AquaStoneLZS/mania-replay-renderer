import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const html = readFileSync(new URL('../../src/index.html', import.meta.url), 'utf8');
const autoKey = 'mrr.update.auto.v1';
const cacheKey = 'mrr.update.check.v1';
const flush = () => new Promise(resolve => setImmediate(resolve));
const manifest = version => Response.json({ version });

globalThis.window = { __TAURI__: { core: {} } };
await import('../../src/js/locales.js');
await import('../../src/js/i18n.js');

async function boot(t, { auto, cached, version = '1.2.3', unreadable = false } = {}) {
  const storage = new Map([[autoKey, auto], [cacheKey, JSON.stringify(cached)]]);
  const original = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  Object.defineProperty(globalThis, 'localStorage', {
    configurable: true,
    value: {
      getItem(key) {
        if (unreadable) throw new Error('storage disabled');
        return storage.get(key) ?? null;
      },
      setItem(key, value) { storage.set(key, value); },
    },
  });
  t.after(() => {
    if (original) Object.defineProperty(globalThis, 'localStorage', original);
    else delete globalThis.localStorage;
  });

  const elements = {};
  for (const [, id] of html.matchAll(/id="update-([\w-]+)"/g)) {
    elements[id] = Object.assign(new EventTarget(), { dataset: {} });
  }
  elements.project.href = html.match(/id="update-project"[^>]*href="([^"]+)"/)[1];
  globalThis.document = { getElementById: id => elements[id.slice('update-'.length)] };
  window.I18N.locale = 'zh-CN';
  window.__TAURI__.app = { getVersion: async () => version };
  const opened = [];
  window.__TAURI__.opener = { openUrl: async url => opened.push(url) };
  const requests = [];
  t.mock.method(globalThis, 'fetch', (_, { signal }) => new Promise(resolve => requests.push({ signal, resolve })));
  const { default: update } = await import('../../src/js/features/update/index.js?' + encodeURIComponent(t.name));
  update.init();
  await flush();
  const toggle = enabled => {
    elements.auto.checked = enabled;
    elements.auto.dispatchEvent(new Event('change'));
  };
  const check = () => elements.check.dispatchEvent(new Event('click'));
  return { elements, requests, storage, opened, toggle, check, update };
}

test('startup is opt-out, switching off cancels it without cancelling the next manual check', async t => {
  const { elements, requests, storage, toggle, check } = await boot(t);
  assert.equal(elements.auto.checked, true);
  assert.equal(elements.check.disabled, true);
  toggle(false);
  assert.equal(storage.get(autoKey), 'false');
  assert.equal(requests[0].signal.aborted, true);
  assert.equal(elements.check.disabled, false);
  check();
  check();
  assert.equal(requests.length, 2);
  requests[0].resolve(manifest('v9.9.9'));
  await flush();
  assert.equal(elements.check.disabled, true);
  requests[1].resolve(manifest('v1.2.3'));
  await flush();
  assert.equal(elements.status.dataset.state, 'upToDate');
  assert.equal(elements.notice.hidden, true);
});

test('cached update survives a failed manual check, language change and project navigation', async t => {
  const cached = { latest: 'v2.0.0', error: null, checkedAt: Date.now() };
  const { elements, requests, opened, check, update } = await boot(t, { auto: 'false', cached });
  assert.equal(requests.length, 0);
  assert.equal(elements.status.dataset.state, 'available');
  check();
  requests[0].resolve(new Response(null, { status: 503 }));
  await flush();
  requests[1].resolve(new Response(null, { status: 403 }));
  await flush();
  assert.equal(elements.notice.hidden, false);
  assert.equal(elements.version.textContent, cached.latest);
  assert.equal(elements.latest.textContent, cached.latest);
  assert.ok(elements.status.textContent.includes(window.I18N.t('update.limited')));
  window.I18N.locale = 'en';
  update.onState({ locale: 'en' });
  assert.ok(elements.status.textContent.includes(window.I18N.t('update.limited')));
  assert.match(html, /<span id="update-notice"[^>]*role="status"/);
  elements.notice.dispatchEvent(new Event('click'));
  assert.deepEqual(opened, []);
  const click = new Event('click', { cancelable: true });
  elements.project.dispatchEvent(click);
  assert.equal(click.defaultPrevented, true);
  assert.deepEqual(opened, ['https://github.com/AquaStoneLZS/mania-replay-renderer']);
});

test('opt-out suppresses a cold startup check and manual failure is visible', async t => {
  const { elements, requests, check } = await boot(t, { auto: 'false' });
  assert.equal(requests.length, 0);
  assert.equal(elements.status.dataset.state, 'unchecked');
  check();
  requests[0].resolve(new Response(null, { status: 503 }));
  await flush();
  requests[1].resolve(new Response(null, { status: 503 }));
  await flush();
  assert.equal(elements.status.textContent, window.I18N.t('update.failed'));
  assert.equal(elements.notice.hidden, true);
});

test('startup respects a fresh cache without polling on playback frames', async t => {
  const cached = { latest: 'v1.2.3', error: null, checkedAt: Date.now() };
  const { elements, requests, update } = await boot(t, { cached });
  update.onState({ locale: 'zh-CN' });
  assert.equal(elements.status.dataset.state, 'upToDate');
  t.mock.method(document, 'getElementById', () => assert.fail('unchanged locale repainted'));
  update.onState({ locale: 'zh-CN', nowMs: 1234 });
  assert.equal(requests.length, 0);
});

test('storage failure disables automatic checks, reports unsaved changes and permits manual checks', async t => {
  const { elements, requests, toggle, check } = await boot(t, { unreadable: true });
  assert.equal(elements.auto.checked, false);
  assert.equal(requests.length, 0);
  assert.equal(elements['storage-error'].textContent, window.I18N.t('update.readError'));
  localStorage.setItem = () => { throw new Error('quota exceeded'); };
  toggle(true);
  assert.equal(elements['storage-error'].textContent, window.I18N.t('update.saveError'));
  check();
  toggle(false);
  assert.equal(requests[0].signal.aborted, false);
  requests[0].resolve(manifest('v2.0.0'));
  await flush();
  assert.equal(elements.status.dataset.state, 'available');
});

test('an invalid local version blocks startup requests and a manual retry reads it again', async t => {
  const { elements, requests, check } = await boot(t, { version: '' });
  assert.equal(requests.length, 0);
  assert.equal(elements.status.textContent, window.I18N.t('update.versionError'));
  window.__TAURI__.app.getVersion = async () => '2.0.0';
  check();
  await flush();
  requests[0].resolve(manifest('v1.0.0'));
  await flush();
  assert.equal(elements.current.textContent, 'v2.0.0');
  assert.equal(elements.status.dataset.state, 'ahead');
});
