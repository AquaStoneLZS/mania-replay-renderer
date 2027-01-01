import { initSync, upsampleWav } from '../../wasm/preview.js';

self.onmessage = ({ data: { module, bytes, rate } }) => {
  if (module) initSync({ module });
  const planes = upsampleWav(bytes, rate);
  self.postMessage(planes, planes?.map(channel => channel.buffer) ?? []);
};
