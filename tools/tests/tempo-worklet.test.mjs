import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

// A source-labelled sample stream makes the cut observable within a
// single output block, independently of the decoder or the pitch mode.
const memory = { buffer: new ArrayBuffer(128 * 8) };
const calls = [];
class Tempo {
  reset(source, rate, outputRate, frequency) {
    calls.push([source, rate, outputRate, frequency]);
    this.next = source;
  }
  outputPtr() { return 0; }
  position() { return this.next; }
  render(count) {
    const samples = new Float32Array(memory.buffer);
    for (let i = 0; i < count; i++) samples[i * 2] = samples[i * 2 + 1] = this.next++;
    return count;
  }
}

let Processor;
globalThis.sampleRate = 48000;
globalThis.AudioWorkletProcessor = class { port = { postMessage() {} }; };
globalThis.registerProcessor = (_, ctor) => { Processor = ctor; };
const hooks = registerHooks({
  resolve(name, context, next) {
    if (name !== '../../wasm/preview.js') return next(name, context);
    return { shortCircuit: true, url: 'data:text/javascript,export const initSync=()=>({}),WasmTempo=null' };
  },
});
await import('../../src/js/core/tempo-worklet.js');
hooks.deregister();

test('the worklet cuts at the requested output sample even mid-block or on the first sample', () => {
  for (const cut of [null, 0, 13, 109, 129]) {
    const processor = new Processor({ processorOptions: {} });
    processor.song = new Tempo();
    processor.wasm = { memory };
    calls.length = 0;
    const jump = cut == null ? null : { source: 9000, afterFrames: cut };
    processor.command({ type: 'start', frame: 19, source: 500, rate: 1.25, frequency: 1.25, jump });
    for (let frame = 0; frame < 256; frame += 128) {
      globalThis.currentFrame = frame;
      const left = new Float32Array(128);
      const right = new Float32Array(128);
      processor.process([], [[left, right]]);
      assert.deepEqual(left, right);
      left.forEach((v, index) => {
        const t = frame + index - 19;
        assert.equal(v, t < 0 ? 0 : cut == null || t < cut ? 500 + t : 9000 + t - cut);
      });
    }
    const sources = cut == null ? [500] : [500, 9000];
    assert.deepEqual(calls, sources.map(source => [source, 1.25, 48000, 1.25]));
  }
});
