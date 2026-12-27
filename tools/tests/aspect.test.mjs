import assert from 'node:assert/strict';
import test from 'node:test';
import { ASPECTS, bitrateHeight, followGameAspect, frameWidth, normalizeAspect, selectPoint } from '../../src/js/core/aspect.js';
import store from '../../src/js/core/store.js';

test('missing preferences follow osu! and each aspect remembers a separate resolution', () => {
  for (const value of [undefined, null, 'auto', '5:4']) assert.equal(normalizeAspect(value, 'auto'), 'auto');
  for (const bad of [null, undefined, 4, '3:2', 'toString']) assert.equal(normalizeAspect(bad), '16:9');
  assert.equal(ASPECTS['16:9'].key, 'export_height');
  assert.equal(new Set(Object.values(ASPECTS).map(spec => spec.key)).size, 3);
  for (const [ratio, spec] of Object.entries(ASPECTS)) {
    assert.ok(spec.heights.includes(spec.initial));
    assert.equal(normalizeAspect(ratio), ratio);
    assert.equal(normalizeAspect(ratio, 'auto'), ratio);
    for (const h of spec.heights) {
      assert.equal(frameWidth(ratio, h) % 4, 0);
      assert.ok(ASPECTS['16:9'].heights.includes(bitrateHeight(ratio, h)));
      if (ratio === '16:9') assert.equal(bitrateHeight(ratio, h), h);
    }
  }
  assert.equal(frameWidth('4:3', 768), 1024);
  assert.equal(frameWidth('4:3', 1200), 1600);
  assert.equal(frameWidth('16:10', 800), 1280);
  assert.equal(frameWidth('16:10', 1200), 1920);
  assert.equal(bitrateHeight('4:3', 1200), 1080);
  assert.equal(bitrateHeight('16:10', 1600), 1440);
});

test('follow observes client, path, replay and drawer changes, never playback ticks or stale replies', async () => {
  const requests = [];
  globalThis.window = { __TAURI__: { core: { invoke(cmd, args) {
    assert.equal(cmd, 'game_aspect_ratio');
    return new Promise(resolve => requests.push({ ...args, resolve }));
  } } } };
  const reply = (i, aspect) => requests[i].resolve({ success: true, data: { aspect } });
  store.set({ aspectChoice: '16:10', osuPath: 'stable-root' });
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
