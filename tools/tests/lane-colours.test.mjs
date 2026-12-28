import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import store from '../../src/js/core/store.js';

class Control extends EventTarget {
  children = [];
  style = { setProperty() {} };
  setAttribute() {}
  replaceChildren(...nodes) { this.children = nodes; }
  get valueAsNumber() { return Number(this.value); }
  fire(name) { this.dispatchEvent(new Event(name)); }
}

const controls = new Map();
function control(id) {
  if (!controls.has(id)) controls.set(id, new Control());
  return controls.get(id);
}
const saves = [];
const previews = [];
globalThis.document = { getElementById: control, createElement: () => new Control(), addEventListener() {} };
globalThis.window = { __TAURI__: { core: {
  async invoke(name, { patch }) {
    assert.equal(name, 'config_save');
    saves.push(patch.lane_colours);
    return { success: true };
  },
} } };
globalThis.requestAnimationFrame = () => 1;
await import('../../src/js/locales.js');
await import('../../src/js/i18n.js');
const { default: loop, setSession } = await import('../../src/js/core/loop.js');
const { default: editor } = await import('../../src/js/features/drawer/lane-colours.js');

let lazerColour = [21, 14, 7, 204];
function load(keys, colour) {
  setSession({
    skinLaneColours: lazer => Uint8Array.from(Array(keys).fill(lazer ? lazerColour : colour).flat()),
    setLaneColours: json => previews.push(JSON.parse(json)),
    setBgBrightness() {}, free() {},
  });
  store.set({ open: true, keys });
}

function change(id, value) {
  const input = control('lane-' + id);
  input.value = value;
  input.fire('input');
  input.fire('change');
}

test('lane colours are grouped with lane position in Display', () => {
  const html = readFileSync(new URL('../../src/index.html', import.meta.url), 'utf8');
  const display = html.split('id="settings-display"')[1].split('</section>')[0];
  assert.match(display, /id="stage-pan-block"[\s\S]*id="lane-colours"/);
  assert.equal(html.match(/id="lane-mode"/g).length, 1);
});

test('palettes follow each mode’s active skin and share manual colours by key count', t => {
  control('perf-hud').hidden = true;
  loop.init({});
  editor.init();
  t.after(store.subscribe(editor.onState));
  store.set({ bgBrightness: 1 });
  assert.equal(control('lane-editor').hidden, true);
  change('mode', 'individual');
  assert.equal(control('lane-editor').hidden, true);
  assert.ok(control('lane-hint').textContent);
  load(4, [10, 20, 30, 0]);
  const buttons = control('lane-buttons');
  assert.equal(buttons.children.length, 4);
  buttons.children[1].fire('click');
  change('picker', '#224466');
  change('opacity', '128');
  const queued = saves.at(-1);
  assert.deepEqual(queued.individual[4], [null, [34, 68, 102, 128], null, null]);
  assert.deepEqual(previews.at(-1), queued);
  change('mode', 'uniform');
  change('a', '300');
  change('r', '72');
  assert.deepEqual(saves.at(-1).uniform, [72, 0, 0, 255]);
  change('mode', 'individual');
  load(7, [60, 70, 80, 90]);
  assert.equal(buttons.children.length, 7);
  assert.equal(control('lane-a').valueAsNumber, 90);
  change('a', '42');
  load(4, [1, 2, 3, 4]);
  assert.equal(control('lane-a').valueAsNumber, 4);
  buttons.children[1].fire('click');
  assert.equal(control('lane-a').valueAsNumber, 128);
  control('lane-reset').fire('click');
  assert.equal(control('lane-a').valueAsNumber, 4);
  assert.equal(previews.at(-1).individual[4][1], null);
  assert.equal(previews.at(-1).individual[7][0][3], 42);
  assert.equal(queued.individual[4][1][3], 128);
  store.set({ renderMode: 'lazer', lazerDimLevel: 1 });
  assert.equal(control('lane-editor').hidden, false);
  assert.equal(control('lane-a').valueAsNumber, 204);
  assert.equal(control('lane-hint').hidden, false);
  change('r', '117');
  lazerColour = [38, 22, 8, 255];
  store.set({ lazerSceneRevision: 1, lazerBgBrightness: 0.5 });
  assert.equal(control('lane-hint').hidden, true);
  assert.equal(control('lane-r').valueAsNumber, 117);
  buttons.children[3].fire('click');
  assert.equal(control('lane-r').valueAsNumber, 38);
  store.set({ renderMode: 'stable', bgBrightness: 0 });
  assert.equal(control('lane-r').valueAsNumber, 1);
  buttons.children[1].fire('click');
  assert.equal(control('lane-r').valueAsNumber, 117);
  assert.equal(control('lane-mode').value, 'individual');
  assert.equal(control('lane-hint').hidden, false);
  change('mode', 'skin');
  assert.equal(previews.at(-1).mode, 'skin');
  assert.equal(control('lane-editor').hidden, true);
});
