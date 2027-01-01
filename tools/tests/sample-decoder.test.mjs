import assert from 'node:assert/strict';
import test from 'node:test';
import { decodeSample, resetSampleDecoder } from '../../src/js/core/sample-decoder.js';

const wav = id => new TextEncoder().encode('RIFF....WAVE' + id);
const module = { compiled: true };

function fixture(t) {
  const workers = [];
  globalThis.Worker = class {
    packets = [];
    constructor(url, options) {
      workers.push(this);
      this.url = url;
      this.options = options;
    }
    postMessage(packet, transfer) {
      this.packets.push(structuredClone(packet, { transfer }));
    }
    reply(...channels) {
      const data = channels.map(c => Float32Array.from(c));
      this.onmessage?.({ data: data.length ? data : undefined });
    }
    terminate() { this.terminated = true; }
  };
  t.after(() => { resetSampleDecoder(); delete globalThis.Worker; });
  const ctx = {
    sampleRate: 48000,
    decodeAudioData(bytes) { return new TextDecoder().decode(bytes); },
    createBuffer(count, length, sampleRate) {
      return {
        sampleRate, length, channels: Array(count),
        copyToChannel(data, i) { this.channels[i] = Array.from(data); },
      };
    },
  };
  return { ctx, workers };
}

test('upsampled effects preserve channels and peaks, share the module and use the context rate', async t => {
  const { ctx, workers } = fixture(t);
  const mono = decodeSample(ctx, wav('mono'), module);
  const stereo = decodeSample(ctx, wav('stereo'), module);
  assert.equal(workers.length, 1);
  const [worker] = workers;
  assert.equal(worker.options.type, 'module');
  assert.ok(worker.url.pathname.endsWith('/wav-worker.js'));
  assert.deepEqual(worker.packets[0], { module, bytes: wav('mono'), rate: 48000 });
  assert.equal(worker.packets[1].module, undefined);
  worker.reply([1.125, -0.5]);
  worker.reply([0, 1], [-1, 0]);
  assert.deepEqual((await mono).channels, [[1.125, -0.5]]);
  const buffer = await stereo;
  assert.deepEqual(buffer.channels, [[0, 1], [-1, 0]]);
  assert.equal(buffer.sampleRate, 48000);
  assert.equal(buffer.length, 2);
});

test('non-WAV and missing modules bypass the worker, unsupported WAV and worker failures keep bytes', async t => {
  const { ctx, workers } = fixture(t);
  for (const text of ['x', 'OggS....WAVE', 'RIFF....WEBP']) {
    assert.equal(await decodeSample(ctx, new TextEncoder().encode(text), module), text);
  }
  assert.equal(await decodeSample(ctx, wav(0), null), 'RIFF....WAVE0');
  assert.equal(workers.length, 0);
  const pending = Array.from({ length: 10 }, (_, i) => decodeSample(ctx, wav(i), module));
  const [worker] = workers;
  assert.equal(worker.packets.length, 8);
  worker.reply();
  assert.equal(worker.packets.length, 9);
  worker.onerror();
  assert.equal(worker.terminated, true);
  assert.deepEqual(await Promise.all(pending), pending.map((_, i) => 'RIFF....WAVE' + i));
  assert.equal(await decodeSample(ctx, wav('retry'), module), 'RIFF....WAVEretry');
  assert.equal(workers.length, 1);
});

test('a new scene retires pending samples without caching a missing skin sound or consuming stale replies', async t => {
  const { ctx, workers } = fixture(t);
  const old = decodeSample(ctx, wav('old'), module);
  const cached = decodeSample(ctx, wav('skin'), module, true);
  resetSampleDecoder();
  const fresh = decodeSample(ctx, wav('new'), module);
  assert.equal(workers[0].terminated, true);
  workers[0].reply([1]);
  workers[1].reply([0.25]);
  assert.equal(await old, null);
  assert.equal(await cached, 'RIFF....WAVEskin');
  assert.deepEqual((await fresh).channels, [[0.25]]);
});
