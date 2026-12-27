import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import { ASPECTS, PREVIEW_HEIGHTS, bitrateHeight, followGameAspect, frameWidth, normalizeAspect,
  normalizePreviewHeight, normalizeTextureChoice, requestedTextureMode, selectPoint } from '../../src/js/core/aspect.js';
import store from '../../src/js/core/store.js';

const presets = JSON.parse(readFileSync(new URL('../../src/video-presets.json', import.meta.url), 'utf8'));

test('missing preferences follow osu! and each aspect remembers a separate resolution', () => {
  for (const value of [undefined, null, 'auto', '5:4']) assert.equal(normalizeAspect(value, 'auto'), 'auto');
  for (const bad of [null, undefined, 4, '3:2', 'toString']) assert.equal(normalizeAspect(bad), '16:9');
  assert.deepEqual(Object.keys(presets).sort(), Object.keys(ASPECTS).sort());
  assert.equal(ASPECTS['16:9'].key, 'export_height');
  assert.equal(new Set(Object.values(ASPECTS).map(spec => spec.key)).size, 3);
  for (const [ratio, spec] of Object.entries(ASPECTS)) {
    assert.ok(presets[ratio].includes(spec.initial));
    assert.equal(normalizeAspect(ratio), ratio);
    assert.equal(normalizeAspect(ratio, 'auto'), ratio);
    for (const h of presets[ratio]) {
      assert.equal(frameWidth(ratio, h) % 4, 0);
      assert.ok(presets['16:9'].includes(bitrateHeight(ratio, h, presets)));
      if (ratio === '16:9') assert.equal(bitrateHeight(ratio, h, presets), h);
    }
  }
  assert.equal(frameWidth('4:3', 768), 1024);
  assert.equal(frameWidth('4:3', 1200), 1600);
  assert.equal(frameWidth('16:10', 800), 1280);
  assert.equal(frameWidth('16:10', 1200), 1920);
  assert.equal(bitrateHeight('4:3', 1200, presets), 1080);
  assert.equal(bitrateHeight('16:10', 1600, presets), 1440);
});

test('follow observes client, path, replay and drawer changes, never playback ticks or stale replies', async () => {
  const requests = [];
  globalThis.window = { __TAURI__: { core: { invoke(cmd, args) {
    assert.equal(cmd, 'game_aspect_ratio');
    return new Promise(resolve => requests.push({ ...args, resolve }));
  } } } };
  const reply = (i, aspect) => requests[i].resolve({ success: true, data: { aspect } });
  store.set({ aspectChoice: '16:10', textureChoice: 'hd', osuPath: 'stable-root' });
  const settled = followGameAspect(store);
  assert.equal(requests.length, 0);
  assert.equal(store.get().aspectRatio, '16:10');
  store.set({ aspectChoice: 'auto' });
  assert.equal(requests[0].osuPath, 'stable-root');
  store.set({ renderMode: 'lazer' });
  assert.equal(requests[1].renderMode, 'lazer');
  reply(1, '4:3');
  await settled();
  reply(0, '16:10');
  await settled();
  assert.equal(store.get().aspectRatio, '4:3');
  store.set({ nowMs: 1234 });
  store.set({ drawerOpen: true });
  store.set({ drawerOpen: false });
  assert.equal(requests.length, 3);
  requests[2].resolve({ success: false });
  await settled();
  assert.equal(store.get().aspectRatio, '16:9');
  store.set({ osrPath: 'other.osr' });
  reply(3, '16:10');
  await settled();
  assert.equal(store.get().aspectRatio, '16:10');
  store.set({ renderMode: 'stable' });
  store.set({ osuPath: 'other-root' });
  assert.equal(requests[5].osuPath, 'other-root');
  store.set({ aspectChoice: '4:3' });
  reply(4, '16:9');
  reply(5, '16:10');
  await settled();
  assert.equal(store.get().aspectRatio, '4:3');
  store.set({ chartPath: 'auto.osu', drawerOpen: true });
  assert.equal(requests.length, 6);
  delete globalThis.window;
});

test('song select ignores both types of letterbox and maps the visible frame to 768 units', () => {
  const wide = { left: 10, top: 20, width: 1920, height: 1080 };
  assert.equal(selectPoint('4:3', wide, 249, 560), null);
  assert.equal(selectPoint('4:3', wide, 1691, 560), null);
  assert.deepEqual(selectPoint('4:3', wide, 250, 560), [0, 384]);
  assert.deepEqual(selectPoint('4:3', wide, 1690, 560), [1024, 384]);
  const tall = { left: 0, top: 0, width: 1280, height: 960 };
  assert.equal(selectPoint('16:10', tall, 640, 79), null);
  assert.equal(selectPoint('16:10', tall, 640, 881), null);
  assert.deepEqual(selectPoint('16:10', tall, 640, 480), [614.4, 384]);
  assert.deepEqual(selectPoint('16:9', wide, 970, 560), [768 * 8 / 9, 384]);
});

test('preview resolution and texture selection are independent of export size', () => {
  assert.deepEqual(PREVIEW_HEIGHTS, [540, 720, 1080, 1440, 2160]);
  for (const value of [null, undefined, 0, 30, 768, '1440', 4320]) {
    assert.equal(normalizePreviewHeight(value), 1080);
  }
  assert.equal(normalizeTextureChoice('sd-strict'), 'auto');
  assert.equal(normalizeTextureChoice('hd'), 'hd');
  assert.equal(normalizeTextureChoice('sd'), 'sd');
  for (const previewHeight of PREVIEW_HEIGHTS) {
    assert.equal(normalizePreviewHeight(previewHeight), previewHeight);
    for (const aspect of Object.keys(ASPECTS)) assert.ok(Number.isInteger(frameWidth(aspect, previewHeight)));
    const auto = { previewHeight, textureChoice: 'auto', detectedTextureMode: 'sd-strict', renderMode: 'stable' };
    assert.equal(requestedTextureMode(auto), 'sd-strict');
    assert.equal(requestedTextureMode({ ...auto, renderMode: 'lazer' }), 'hd');
    assert.equal(requestedTextureMode({ ...auto, textureChoice: 'hd' }), 'hd');
    assert.equal(requestedTextureMode({ ...auto, textureChoice: 'sd' }), 'sd');
  }
});

test('a fixed aspect still follows the stable texture setting and ignores late results', async t => {
  const requests = [];
  const updates = [];
  const local = (await import('../../src/js/core/store.js?fixed-aspect')).default;
  globalThis.window = { __TAURI__: { core: { invoke: () => new Promise(resolve => requests.push(resolve)) } } };
  t.after(() => { delete globalThis.window; });
  local.set({ aspectChoice: '4:3', textureChoice: 'auto' });
  const settled = followGameAspect(local, () => updates.push(requestedTextureMode(local.get())));
  const low = { success: true, data: { aspect: '16:9', textureMode: 'sd-strict' } };
  requests[0](low);
  await settled();
  assert.equal(local.get().aspectRatio, '4:3');
  assert.deepEqual(updates, ['sd-strict']);
  local.set({ previewHeight: 540 });
  assert.equal(requests.length, 1);
  local.set({ drawerOpen: true });
  local.set({ textureChoice: 'hd' });
  requests[1](low);
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(updates, ['sd-strict', 'hd']);
  local.set({ textureChoice: 'auto' });
  requests[2]({ success: false });
  await settled();
  assert.equal(requestedTextureMode(local.get()), 'hd');
});
