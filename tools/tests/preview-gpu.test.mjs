import assert from 'node:assert/strict';
import test from 'node:test';
import { attachPreviewGpu, probeGpuBackend } from '../../src/js/core/preview-gpu.js';
import { localizeError } from '../../src/js/core/ipc.js';

test('old WebViews skip the device request with an unknown limit name', async t => {
  const adapter = { limits: { maxBindGroupsPlusVertexBuffers: 24 } };
  Object.defineProperty(globalThis, 'navigator', {
    configurable: true, value: { gpu: { requestAdapter: async () => adapter } },
  });
  let gl = {};
  globalThis.document = { createElement: () => ({ getContext: type => type === 'webgl2' && gl }) };
  t.mock.method(console, 'warn', () => {});
  assert.equal(await probeGpuBackend(), 'WebGPU');
  delete adapter.limits.maxBindGroupsPlusVertexBuffers;
  assert.equal(await probeGpuBackend(), 'WebGL2');
  gl = null;
  assert.equal(await probeGpuBackend(), null);
});

test('a rejected WebGPU device uses a fresh WebGL2 canvas and records the reason', async t => {
  const next = {};
  const first = { cloneNode: () => next };
  const warning = t.mock.method(console, 'warn', () => {});
  const attempts = [];
  const result = await attachPreviewGpu(first, 'WebGPU', async (canvas, webglOnly) => {
    attempts.push([canvas, webglOnly]);
    if (canvas === first) throw 'request_device: The limit "maxBindGroupsPlusVertexBuffers" is not recognized.';
    return 'WebGL2';
  });
  assert.deepEqual(attempts, [[first, false], [next, true]]);
  assert.match(warning.mock.calls[0].arguments.join(' '), /maxBindGroupsPlusVertexBuffers/);
  assert.equal(result.canvas, next);
  assert.equal(result.backend, 'WebGL2');
});

test('working backends do not change canvas; both failures propagate to the CPU path', async t => {
  const canvas = {};
  for (const backend of ['WebGPU', 'WebGL2']) {
    const result = await attachPreviewGpu(canvas, backend, async (target, gl) => {
      assert.equal(target, canvas);
      assert.equal(gl, backend === 'WebGL2');
      return backend;
    });
    assert.deepEqual(result, { canvas, backend });
  }
  t.mock.method(console, 'warn', () => {});
  await assert.rejects(attachPreviewGpu({ cloneNode: () => ({}) }, 'WebGPU', async (_, gl) => {
    throw new Error(gl ? 'no WebGL2' : 'no WebGPU');
  }), /no WebGL2/);
});

test('GPU initialization and encoder failures have separate user messages', () => {
  globalThis.window = { I18N: { t: key => key } };
  assert.equal(localizeError('export GPU initialization failed: GPU device: error'), 'error.exportGpu');
  assert.equal(localizeError('no usable H.264 encoder'), 'error.noEncoder');
  assert.equal(localizeError('GPU readback: error'), 'GPU readback: error');
});
