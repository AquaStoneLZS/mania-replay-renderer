// A worker owns one small WASM instance. Its input and output use a single
// transferable buffer; no session, audio or GPU state is shared.
const response = await fetch('/wasm/cpu_light.wasm');
if (!response.ok) throw new Error('CPU light kernel unavailable');
const { instance } = await WebAssembly.instantiate(await response.arrayBuffer());
const { memory, reserve, blend } = instance.exports;

function blendBand({ buffer, used, tile, lights }) {
  const ptr = reserve(used);
  if (!ptr) throw new Error('CPU light packet too large');
  const bytes = new Uint8Array(buffer, 0, used);
  const pixels = new Uint8Array(memory.buffer, ptr, used);
  pixels.set(bytes);
  const { left, top, width, height } = tile;
  // cpuLightBand appends the packed source row range to each light.
  for (let i = 0; i < lights.length; i += 10) {
    blend(
      lights[i], lights[i + 1], lights[i + 2],
      lights[i + 3], lights[i + 4], lights[i + 5], lights[i + 6], lights[i + 7],
      left, top, width, height, lights[i + 8], lights[i + 9],
    );
  }
  bytes.set(pixels.subarray(0, width * height * 4));
  return buffer;
}

self.onmessage = ({ data }) => {
  const buffer = blendBand(data);
  self.postMessage(buffer, [buffer]);
};
self.postMessage('ready');
