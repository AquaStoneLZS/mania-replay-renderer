import './worklet-encoding.js';
import { initSync, WasmTempo } from '../../wasm/preview.js';

const BLOCK = 128;
const now = globalThis.performance ? () => performance.now() : () => Date.now();

class SongTempoProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    this.wasm = initSync({ module: options.processorOptions.module });
    this.song = null;
    this.pcm = null;
    this.pending = null;
    this.active = null;
    this.disposed = false;
    this.measure = null;
    this.measureCount = 0;
    this.port.onmessage = ({ data }) => this.command(data);
  }

  command(data) {
    switch (data.type) {
      case 'load':
        try {
          this.song = new WasmTempo(new Uint8Array(data.bytes));
          this.port.postMessage({
            type: 'ready', sourceRate: this.song.sampleRate(), frames: this.song.numFrames(),
          });
        } catch (error) {
          this.port.postMessage({ type: 'error', detail: String(error) });
        }
        break;
      case 'start':
        this.pending = data;
        this.active = null;
        break;
      case 'stop':
        if (this.pending?.id === data.id) this.pending = null;
        if (this.active?.id === data.id) this.active = null;
        break;
      case 'dispose':
        this.song?.free();
        this.song = null;
        this.disposed = true;
        break;
      case 'measure':
        this.measure = new Float64Array(4096);
        this.measureCount = 0;
        break;
      case 'metrics': {
        const samples = Array.from(this.measure?.subarray(0, this.measureCount) ?? []);
        samples.sort((a, b) => a - b);
        this.port.postMessage({
          type: 'metrics', samples: samples.length,
          p99Ms: samples[Math.max(0, Math.ceil(samples.length * 0.99) - 1)],
          maxMs: samples.at(-1),
        });
        break;
      }
    }
  }

  anchor(frame, source, rate) {
    this.port.postMessage({ type: 'anchor', id: this.active.id, frame, source, rate });
  }

  process(_inputs, outputs) {
    if (this.disposed) return false;
    const [left, right] = outputs[0];
    if (!this.song || (!this.active && !this.pending) || !left) return true;
    const begin = this.measure ? now() : 0;
    let cursor = 0;
    if (this.pending) {
      cursor = Math.max(0, this.pending.frame - currentFrame);
      if (cursor >= left.length) return true;
      this.active = this.pending;
      this.pending = null;
      const { source, rate, frequency } = this.active;
      this.song.reset(source, rate, sampleRate, frequency ?? 1);
      this.anchor(currentFrame + cursor, this.song.position(), rate);
    }

    let looped = false;
    while (cursor < left.length) {
      // Split the block at the click. The next sample already belongs
      // to the landing, without waiting for a main-thread animation frame.
      const { jump, rate, frequency } = this.active;
      if (jump?.afterFrames === 0) {
        this.song.reset(jump.source, rate, sampleRate, frequency ?? 1);
        this.active.jump = null;
        continue;
      }
      const wanted = Math.min(left.length - cursor, BLOCK, jump?.afterFrames ?? BLOCK);
      const count = this.song.render(wanted);
      if (jump) jump.afterFrames -= count;
      if (!this.pcm || this.pcm.buffer !== this.wasm.memory.buffer) {
        this.pcm = new Float32Array(this.wasm.memory.buffer, this.song.outputPtr(), BLOCK * 2);
      }
      for (let i = 0; i < count; i++, cursor++) {
        left[cursor] = this.pcm[i * 2];
        right[cursor] = this.pcm[i * 2 + 1];
      }
      if (count < wanted) {
        const { loopSource } = this.active;
        if (loopSource != null && (!looped || count > 0)) {
          this.song.reset(loopSource, rate, sampleRate, frequency ?? 1);
          looped = true;
          continue;
        }
        this.port.postMessage({
          type: 'ended', id: this.active.id, frame: currentFrame + cursor,
          source: this.song.position(),
        });
        this.active = null;
        break;
      }
    }
    if (this.measure && this.measureCount < this.measure.length) {
      this.measure[this.measureCount++] = now() - begin;
    }
    return true;
  }
}

registerProcessor('song-tempo', SongTempoProcessor);
