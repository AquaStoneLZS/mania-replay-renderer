// wgpu 30 serializes every WebGPU limit, even when requesting defaults.
// Older WebViews reject unknown names before a device can be created.
export async function probeGpuBackend() {
  try {
    const adapter = await navigator.gpu?.requestAdapter();
    if (adapter) {
      if ('maxBindGroupsPlusVertexBuffers' in adapter.limits) return 'WebGPU';
      console.warn('WebGPU missing maxBindGroupsPlusVertexBuffers; trying WebGL2');
    }
  } catch (error) {
    console.warn('WebGPU probe failed', String(error));
  }
  try {
    if (document.createElement('canvas').getContext('webgl2')) return 'WebGL2';
  } catch { /* Neither backend is available. */ }
  return null;
}

export async function attachPreviewGpu(canvas, backend, attach) {
  if (backend === 'WebGPU') {
    try {
      return { backend: await attach(canvas, false), canvas };
    } catch (error) {
      console.warn('WebGPU init failed; trying WebGL2', String(error));
      // Canvas context types are permanent, even after a rejected requestDevice.
      // Only replace the live node once the second device is ready.
      canvas = canvas.cloneNode(false);
    }
  }
  return { backend: await attach(canvas, true), canvas };
}
