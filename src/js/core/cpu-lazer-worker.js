// The first message shares compiled code only. Each worker owns its WASM
// memory and renders self-contained packets without a preview session.
import { initSync, renderLazerTile } from '/wasm/preview.js';

self.onmessage = ({ data: module }) => {
  initSync({ module });
  self.onmessage = ({ data: packet }) => {
    // WASM replaces the packet's prefix with tightly packed RGBA.
    const n = renderLazerTile(packet);
    const used = Number.isInteger(n) && n > 0 && n <= packet.length ? n : 0;
    self.postMessage(packet.subarray(0, used), [packet.buffer]);
  };
  self.postMessage('ready');
};
