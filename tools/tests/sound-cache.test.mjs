import assert from 'node:assert/strict';
import test from 'node:test';
import { createSoundCache } from '../../src/js/core/sound-cache.js';

function sound(length, numberOfChannels = 1) {
  return Object.freeze({ length, numberOfChannels });
}

test('a hot hit refreshes recency and eviction leaves playback references intact', async () => {
  const load = createSoundCache({ maxEntries: 2 });
  const hot = await load('hot', () => sound(1));
  const playing = { buffer: await load('playing', () => sound(2)) };
  assert.equal(await load('hot', () => sound(3)), hot);
  await load('other', () => sound(4));
  assert.equal(await load('hot', () => sound(5)), hot);
  assert.notEqual(await load('playing', () => sound(6)), playing.buffer);
  assert.deepEqual(playing.buffer, sound(2));
});

test('PCM budget counts float32 frames in all channels and evicts enough old sounds', async () => {
  const load = createSoundCache({ maxBytes: 16 });
  const a = await load('a', () => sound(1));
  const b = await load('b', () => sound(1));
  const c = await load('c', () => sound(1, 2));
  assert.equal(await load('a', () => sound(1)), a);
  const d = await load('d', () => sound(3));
  assert.equal(await load('a', () => sound(1)), a);
  assert.equal(await load('d', () => sound(3)), d);
  assert.notEqual(await load('b', () => sound(1)), b);
  assert.notEqual(await load('c', () => sound(1, 2)), c);
});

test('an oversize sound plays once without displacing cached sounds', async () => {
  const load = createSoundCache({ maxBytes: 8 });
  const hot = await load('hot', () => sound(1, 2));
  const long = await load('long', () => sound(2, 2));
  assert.deepEqual(long, sound(2, 2));
  assert.notEqual(await load('long', () => sound(2, 2)), long);
  assert.equal(await load('hot', () => sound(1, 2)), hot);
});

test('concurrent callers share one decode even under eviction pressure', async () => {
  const load = createSoundCache({ maxEntries: 1 });
  const { promise, resolve } = Promise.withResolvers();
  let calls = 0;
  const decode = () => { calls++; return promise; };
  const first = load('pending', decode);
  await load('a', () => sound(1));
  await load('b', () => sound(2));
  assert.equal(load('pending', decode), first);
  const buffer = sound(3);
  resolve(buffer);
  assert.equal(await first, buffer);
  assert.equal(await load('pending', decode), buffer);
  assert.equal(calls, 1);
});

test('missing files count toward the entry limit and hits never extend their retry time', async () => {
  let now = 100;
  const load = createSoundCache({ maxEntries: 1, now: () => now });
  assert.equal(await load('missing', () => null), null);
  now += 29_999;
  assert.equal(await load('missing', () => sound(1)), null);
  now++;
  const found = sound(2);
  assert.equal(await load('missing', () => found), found);
  now += 60_000;
  assert.equal(await load('missing', () => null), found);
  await load('another', () => null);
  assert.equal(await load('missing', () => null), null);
  assert.equal(await load('another', () => found), found);
});

test('failed reads and decodes stay silent and can be retried immediately', async () => {
  const load = createSoundCache();
  assert.equal(await load('key', () => { throw new Error('read'); }), null);
  const failed = load('key', async () => { throw new Error('decode'); });
  assert.equal(load('key', () => sound(1)), failed);
  assert.equal(await failed, null);
  const recovered = sound(2);
  assert.equal(await load('key', () => recovered), recovered);
});
