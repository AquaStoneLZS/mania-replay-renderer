import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import store from '../../src/js/core/store.js';

const html = readFileSync(new URL('../../src/index.html', import.meta.url), 'utf8');
function element() {
  return Object.assign(new EventTarget(), {
    disabled: false, classList: { toggle() {} }, blur() {}, replaceChildren() {},
    getAttribute(key) { return this[key]; },
    setAttribute(key, value) { this[key] = value; },
  });
}
const nodes = Object.fromEntries([...html.matchAll(/\bid="([\w-]+)"/g)].map(([, id]) => [id, element()]));
const saved = [];
globalThis.document = { getElementById: id => nodes[id], createElement: element };
globalThis.window = new EventTarget();
window.__TAURI__ = { core: { invoke(cmd, args) {
  if (cmd === 'config_save') saved.push(args.patch);
  return { success: true };
} } };
globalThis.requestAnimationFrame = () => {};
await import('../../src/js/locales.js');
await import('../../src/js/i18n.js');
const { default: settings } = await import('../../src/js/features/settings/index.js');
const { default: background } = await import('../../src/js/features/settings/background.js');
for (const module of [settings, background]) {
  module.init({ store });
  store.subscribe(s => module.onState(s));
}

function fire(id, event, value) {
  if (value !== undefined) nodes[id].value = value;
  nodes[id].dispatchEvent(new Event(event));
}

test('both render mode pickers respect installation, save once and leave scoring alone', () => {
  saved.length = 0;
  store.set({ renderMode: 'stable', scoreMode: 'v2', lazerInstalled: false });
  const lazer = nodes['quick-render-lazer'];
  assert.equal(lazer.disabled, true);
  assert.equal(nodes['quick-render-hint'].hidden, false);
  assert.match(lazer.title, /未安装/);
  fire('quick-render-lazer', 'click');
  assert.equal(store.get().renderMode, 'stable');
  store.set({ lazerInstalled: true });
  assert.equal(lazer.disabled, false);
  assert.equal(nodes['quick-render-hint'].hidden, true);
  fire('quick-render-lazer', 'click');
  fire('quick-render-lazer', 'click');
  assert.equal(nodes['render-mode-select'].value, 'lazer');
  assert.equal(lazer['aria-pressed'], 'true');
  fire('render-mode-select', 'change', 'stable');
  assert.equal(nodes['quick-render-stable']['aria-pressed'], 'true');
  assert.equal(lazer['aria-pressed'], 'false');
  assert.equal(store.get().scoreMode, 'v2');
  assert.deepEqual(saved, [{ render_mode: 'lazer' }, { render_mode: 'stable' }]);
});

test('both local offsets mirror drags, commit on release and reset to the active client', () => {
  saved.length = 0;
  store.set({ open: false, renderMode: 'stable', osuLocalOffsetMs: 5, lazerOffsets: { localMs: -8 } });
  assert.equal(nodes['quick-local-offset'].disabled, true);
  store.set({ open: true });
  assert.equal(nodes['quick-local-offset'].disabled, false);
  assert.equal(nodes['quick-local-offset-value'].textContent, '+5 ms');
  fire('quick-local-offset', 'input', '22');
  store.set({ nowMs: 10 });
  assert.equal(nodes['local-offset'].value, '22');
  assert.equal(store.get().localOffsetOverride, null);
  fire('quick-local-offset', 'change');
  assert.equal(store.get().localOffsetOverride, 22);
  store.set({ renderMode: 'lazer' });
  assert.equal(nodes['local-offset-value'].textContent, '+22 ms');
  fire('local-offset-reset', 'click');
  assert.equal(nodes['quick-local-offset-reset'].disabled, true);
  assert.equal(nodes['quick-local-offset'].value, '-8');
  fire('local-offset', 'change', '0');
  assert.equal(nodes['quick-local-offset'].value, '0');
  fire('quick-local-offset-reset', 'click');
  assert.equal(nodes['local-offset-value'].textContent, '-8 ms');
  assert.deepEqual(saved, []);
});

test('background controls share the stable throttle, cancel it on switch and reset per client', t => {
  saved.length = 0;
  t.mock.timers.enable({ apis: ['setTimeout'] });
  store.set({ renderMode: 'stable', bgBrightness: 0.25, lazerDimLevel: 0.4, lazerBgBrightness: null });
  fire('settings-bg-dim-slider', 'input', '35');
  assert.equal(nodes['bg-dim-value'].textContent, '35%');
  assert.equal(store.get().bgBrightness, 0.25);
  t.mock.timers.tick(100);
  assert.equal(store.get().bgBrightness, 0.65);
  fire('settings-bg-dim-slider', 'change');
  fire('bg-dim-reset', 'click');
  assert.equal(nodes['settings-bg-dim-slider'].value, '100');
  assert.equal(nodes['settings-bg-dim-reset'].disabled, true);
  fire('bg-dim-slider', 'input', '42');
  store.set({ renderMode: 'lazer' });
  t.mock.timers.tick(101);
  assert.equal(store.get().lazerBgBrightness, null);
  assert.equal(nodes['settings-bg-dim-slider'].value, '40');
  fire('bg-dim-slider', 'input', '75');
  assert.equal(store.get().lazerBgBrightness, 0.25);
  fire('bg-dim-slider', 'change');
  fire('settings-bg-dim-reset', 'click');
  assert.equal(nodes['bg-dim-slider'].value, '40');
  assert.deepEqual(saved, [
    { bg_brightness: 0.65 }, { bg_brightness: 0 },
    { lazer_bg_brightness: 0.25 }, { lazer_bg_brightness: null },
  ]);
});

test('compact reset buttons keep their localized names and scroll reset uses the session default', async t => {
  const { default: info } = await import('../../src/js/features/info/index.js');
  const { replaceSession } = await import('../../src/js/core/preview-session.js');
  const scroll = [];
  replaceSession({ setBgBrightness() {}, setScrollSetting(value) { scroll.push(value); } }, null);
  info.init({ store });
  t.after(store.subscribe(s => info.onState(s)));
  window.I18N.locale = 'en';
  store.set({ locale: 'en', renderMode: 'lazer', scrollSetting: 21.3, scrollOverride: null });
  assert.equal(nodes['scroll-reset']['aria-label'], window.I18N.t('scroll.reset'));
  assert.equal(nodes['quick-local-offset-reset'].title, window.I18N.t('offset.resetLocal'));
  assert.equal(nodes['bg-dim-reset'].title, window.I18N.t('background.reset'));
  fire('scroll-slider', 'input', '32.5');
  assert.equal(nodes['scroll-reset'].disabled, false);
  fire('scroll-reset', 'click');
  assert.deepEqual(scroll, [32.5, null]);
  assert.equal(nodes['scroll-value'].value, '21.3');
  assert.equal(nodes['scroll-reset'].disabled, true);
});
