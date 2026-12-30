import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { ensureWasm, replaceSession } from '../../src/js/core/preview-session.js';

// Run the production GPU queue and fallback with a controllable device request.
const hooks = registerHooks({
  resolve(name, context, next) {
    if (name !== '/wasm/preview.js') return next(name, context);
    return { shortCircuit: true, url: 'data:text/javascript,' + encodeURIComponent(`
      export default () => ({ memory: { buffer: new ArrayBuffer(8) } });
      export const gpuInit = (...args) => globalThis.gpuInit(...args);
    `) };
  },
});
globalThis.fetch = async () => ({ ok: true, arrayBuffer: () => Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0) });
await ensureWasm();
hooks.deregister();
globalThis.ImageData = class {};
globalThis.requestAnimationFrame = () => 1;
globalThis.window = { I18N: { t: key => key } };

function session() {
  return {
    setBgBrightness() {}, setAspectRatio() {}, setGpuTier() {},
    gpuAttach(device) { this.device = device; return device.backend; },
    gpuAttached() { return !!this.device; },
    framePrepareGpu() {}, gpuSpriteCount: () => 1, gpuDraw() {},
    framePrepare() {}, framePtr: () => 4, frameLen: () => 4, frameWidth: () => 1, frameHeight: () => 1,
  };
}

let run = 0;
async function setup() {
  const app = { buffering: false, cpuDraws: 0, webgpu: true, webgl: false };
  Object.defineProperty(globalThis, 'navigator', {
    configurable: true, value: { gpu: { requestAdapter: async () =>
      app.webgpu ? { limits: { maxBindGroupsPlusVertexBuffers: 24 } } : null } },
  });
  const element = () => ({
    hidden: true, addEventListener() {}, cloneNode: element, replaceWith() {},
    classList: { toggle(_, visible) { app.buffering = visible; } },
    getContext(type) {
      if (type === 'webgl2') return app.webgl ? {} : null;
      return { canvas: this, putImageData() { app.cpuDraws++; } };
    },
  });
  globalThis.document = { getElementById: element, createElement: element };
  globalThis.gpuInit = async (canvas, gl) => ({ backend: gl ? 'WebGL2' : 'WebGPU' });
  const pipeline = await import('../../src/js/core/preview-pipeline.js?recovery=' + ++run);
  pipeline.initPipeline(app);
  store.set({ open: true, pipeline: 'cpu', gpuBackend: null, nowMs: 1000, playStartMs: 0, durationMs: 2000,
    selectReady: true, resultsReady: true });
  const current = session();
  replaceSession(current, null);
  return { app, pipeline, current };
}

test('a transient negative GPU probe does not disable the next manual retry', async () => {
  const { app } = await setup();
  app.webgpu = false;
  await app.gpu.toggle();
  assert.equal(store.get().status, 'gpu.unavailable');
  app.webgpu = true;
  await app.gpu.toggle();
  assert.equal(store.get().pipeline, 'gpu');
  assert.equal(store.get().gpuBackend, 'WebGPU');
});

test('a failed WebGL2 reattach can recover through WebGPU on a fresh canvas', async () => {
  const { app } = await setup();
  app.webgpu = false;
  app.webgl = true;
  let bound;
  globalThis.gpuInit = async (canvas, gl) => {
    if (!bound) { bound = canvas; return { backend: 'WebGL2' }; }
    if (gl || canvas === bound) throw new Error('lost WebGL2 context');
    return { backend: 'WebGPU' };
  };
  await app.gpu.toggle();
  assert.equal(store.get().gpuBackend, 'WebGL2');
  store.set({ pipeline: 'cpu' });
  replaceSession(session(), null);
  await app.gpu.reattachAfterReload(true);
  assert.equal(store.get().pipeline, 'cpu');
  assert.equal(app.cpuDraws, 1);
  assert.match(store.get().status, /lost WebGL2 context/);
  app.webgpu = true;
  await app.gpu.toggle();
  assert.equal(store.get().gpuBackend, 'WebGPU');
});

test('in-flight and queued GPU requests cannot attach to a replacement session', async () => {
  const { app } = await setup();
  const started = Promise.withResolvers();
  const request = Promise.withResolvers();
  globalThis.gpuInit = () => { started.resolve(); return request.promise; };
  const pending = app.gpu.toggle();
  await started.promise;
  const queued = app.gpu.toggle();
  const next = session();
  replaceSession(next, null);
  store.setStatus('replacement');
  let freed = false;
  request.resolve({ backend: 'WebGPU', free() { freed = true; } });
  await Promise.all([pending, queued]);
  assert.equal(next.device, undefined);
  assert.equal(store.get().pipeline, 'cpu');
  assert.equal(store.get().status, 'replacement');
  assert.equal(freed, true);
});

test('a transferred GPU renderer keeps its tier and can recover after a draw error', async () => {
  const { pipeline, current, app } = await setup();
  store.set({ gpuBackend: 'WebGPU', gpuTier: 2 });
  current.device = { backend: 'WebGPU' };
  current.setGpuTier = tier => { current.tier = tier; };
  const transferred = current.device;
  await app.gpu.reattachAfterReload(true);
  assert.equal(current.device, transferred);
  assert.equal(current.tier, 2);
  assert.equal(store.get().pipeline, 'gpu');
  current.gpuDraw = () => { throw new Error('lost device'); };
  pipeline.renderNow(1000);
  assert.equal(app.cpuDraws, 1);
  assert.equal(store.get().pipeline, 'cpu');
  assert.equal(store.get().gpuBackend, null);
  assert.match(store.get().status, /lost device/);
  current.gpuDraw = () => {};
  await app.gpu.toggle();
  assert.notEqual(current.device, transferred);
  assert.equal(store.get().pipeline, 'gpu');
});

test('a repaint failure between deferred batches cannot strand the results overlay', async () => {
  const { pipeline, current, app } = await setup();
  current.framePrepare = () => {
    current.framePrepare = () => {};
    throw new Error('CPU frame failed');
  };
  current.loadSkinElement = () => {
    store.set({ nowMs: 2400 });
    pipeline.renderNow(2400);
    return true;
  };
  const pending = pipeline.kickDeferredLoad({ deferred: { results: { panel: btoa('image') } } });
  await pipeline.selectReady;
  assert.match(store.get().status, /CPU frame failed/);
  assert.equal(app.buffering, true);
  await pending;
  assert.equal(store.get().resultsReady, true);
  assert.equal(app.buffering, false);
  assert.equal(app.cpuDraws, 1);
});
