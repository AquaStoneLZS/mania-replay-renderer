import { invoke, unwrap } from './ipc.js';

// Each aspect remembers its last output height. Keep the original key
// for wide-screen configs written before the aspect selector existed.
export const ASPECTS = {
  '16:9': { heights: [2160, 1440, 1080, 720], initial: 1080, key: 'export_height' },
  '16:10': { heights: [2400, 1600, 1200, 1050, 900, 800], initial: 1200, key: 'export_height_16_10' },
  '4:3': { heights: [1536, 1440, 1200, 1080, 960, 768], initial: 1200, key: 'export_height_4_3' },
};

export function normalizeAspect(value, fallback = '16:9') {
  return typeof value === 'string' && Object.hasOwn(ASPECTS, value) ? value : fallback;
}

// The store mutates in place and broadcasts on every frame. Only a new
// source, a mode change or opening settings should re-read game files.
export function followGameAspect(store) {
  let last = {};
  let pending = null;
  function sync({ aspectChoice, renderMode, osuPath, osrPath, chartPath, drawerOpen }) {
    const refresh = drawerOpen && !last.drawerOpen;
    last.drawerOpen = drawerOpen;
    if (!refresh && aspectChoice === last.aspectChoice && renderMode === last.renderMode
        && osuPath === last.osuPath && osrPath === last.osrPath && chartPath === last.chartPath) return;
    last = { aspectChoice, renderMode, osuPath, osrPath, chartPath, drawerOpen };
    pending = null;
    if (aspectChoice !== 'auto') return;
    const request = invoke('game_aspect_ratio', { renderMode, osuPath })
      .then(response => normalizeAspect(unwrap(response).aspect, null))
      .catch(() => null)
      .then(detectedAspect => {
        if (pending !== request) return;
        pending = null;
        store.set({ detectedAspect });
      });
    pending = request;
  }
  store.subscribe(sync);
  sync(store.get());
  return async function settled() {
    while (pending) await pending;
  };
}

export function frameWidth(aspect, height) {
  const [w, h] = aspect.split(':');
  return height * w / h;
}

// Reuse the bitrate table for the closest 16:9 pixel count.
export function bitrateHeight(aspect, height) {
  const pixels = frameWidth(aspect, height) * height;
  const distance = h => Math.abs(h * frameWidth('16:9', h) - pixels);
  return ASPECTS['16:9'].heights.reduce((best, h) => distance(h) < distance(best) ? h : best);
}

// Undo object-fit: contain in the same 768-high units as song select.
export function selectPoint(aspect, { width, height, left, top }, clientX, clientY) {
  const w = frameWidth(aspect, 768);
  const scale = Math.min(width / w, height / 768);
  if (scale <= 0) return null;
  const x = (clientX - left - width / 2) / scale + w / 2;
  const y = (clientY - top - height / 2) / scale + 384;
  return x < 0 || x > w || y < 0 || y > 768 ? null : [x, y];
}
