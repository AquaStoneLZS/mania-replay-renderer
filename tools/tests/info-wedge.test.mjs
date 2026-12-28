import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import chrome from '../../src/js/features/chrome/index.js';

const html = readFileSync(new URL('../../src/index.html', import.meta.url), 'utf8');

function element() {
  return Object.assign(new EventTarget(), {
    classList: { toggle() {} },
    setAttribute(key, value) { this[key] = value; },
    querySelector() { return null; },
    replaceChildren() {}, append() {},
  });
}

test('beatmap details follow the open chart and fold when changing sessions or opening settings', async t => {
  const nodes = Object.fromEntries([...html.matchAll(/\bid="([\w-]+)"/g)].map(([, id]) => [id, element()]));
  globalThis.document = { documentElement: element(), getElementById: id => nodes[id], createElement: element };
  globalThis.window = Object.assign(new EventTarget(), { __TAURI__: { core: {} } });
  await import('../../src/js/locales.js');
  await import('../../src/js/i18n.js');
  const { default: info } = await import('../../src/js/features/info/index.js');
  t.mock.method(globalThis, 'setInterval', () => {});
  let saves = 0;
  chrome.init({ store, import: { saveBeatmap() { saves++; } } });
  info.init({ store });
  function update(patch) {
    store.set(patch);
    chrome.onState(store.get());
    info.onState(store.get());
  }
  const toggle = nodes['info-toggle'];
  const counts = () => ['taps', 'holds', 'total'].map(key => nodes['info-' + key].textContent);
  const expanded = value => {
    assert.equal(toggle['aria-expanded'], String(value));
    assert.equal(nodes['info-objects'].hidden, !value);
  };
  update({ open: false });
  assert.equal(nodes['info-wedge'].inert, true);
  update({ open: true, sessionKind: 'replay', taps: 81, holds: 19 });
  assert.equal(nodes['info-wedge'].inert, false);
  expanded(false);
  toggle.dispatchEvent(new Event('click'));
  expanded(true);
  assert.deepEqual(counts(), ['81', '19', '100']);
  assert.equal(nodes['info-pack'].hidden, true);
  update({ tempId: 'pack' });
  expanded(false);
  toggle.dispatchEvent(new Event('click'));
  assert.equal(nodes['info-pack'].hidden, false);
  assert.equal(nodes['info-save'].hidden, false);
  nodes['info-save'].dispatchEvent(new Event('click'));
  assert.equal(saves, 1);
  update({ tempSaved: true });
  assert.equal(nodes['info-save'].hidden, true);
  assert.equal(nodes['info-saved'].hidden, false);
  update({ nowMs: 300 });
  expanded(true);
  update({ sessionKind: 'auto', taps: 0, holds: 7 });
  expanded(false);
  assert.deepEqual(counts(), ['0', '7', '7']);
  toggle.dispatchEvent(new Event('click'));
  update({ drawerOpen: true });
  expanded(false);
  assert.equal(nodes['info-wedge'].inert, true);
  update({ drawerOpen: false, taps: null, holds: null });
  assert.deepEqual(counts(), ['—', '—', '—']);
});
