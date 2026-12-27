import { invoke, unwrap } from './ipc.js';

// Each aspect remembers its last output height. Keep the original key
// for wide-screen configs written before the aspect selector existed.
export const ASPECTS = {
  '16:9': { initial: 1080, key: 'export_height' },
  '16:10': { initial: 1200, key: 'export_height_16_10' },
  '4:3': { initial: 1200, key: 'export_height_4_3' },
};

export function normalizeAspect(value, fallback = '16:9') {
  return typeof value === 'string' && Object.hasOwn(ASPECTS, value) ? value : fallback;
}

export const PREVIEW_HEIGHTS = [540, 720, 1080, 1440, 2160];

export function normalizePreviewHeight(value) {
  return PREVIEW_HEIGHTS.includes(value) ? value : 1080;
}

export function normalizeTextureChoice(value) {
  return value === 'hd' || value === 'sd' ? value : 'auto';
}

// Texture density follows the client independently of either canvas.
export function requestedTextureMode(s) {
  if (s.textureChoice !== 'auto') return s.textureChoice;
  return s.renderMode === 'stable' && s.detectedTextureMode === 'sd-strict' ? 'sd-strict' : 'hd';
}

// The store mutates in place and broadcasts on every frame. Only a new
// source, a mode change or opening settings should re-read game files.
export function followGameAspect(store, refreshTextures) {
  let last = {};
  let pending = null;
  function sync({ aspectChoice, textureChoice, renderMode, osuPath, lazerDataPath, osrPath, chartPath, drawerOpen }) {
    const refresh = drawerOpen && !last.drawerOpen;
    last.drawerOpen = drawerOpen;
    if (!refresh && aspectChoice === last.aspectChoice && textureChoice === last.textureChoice
        && renderMode === last.renderMode
        && osuPath === last.osuPath && lazerDataPath === last.lazerDataPath
        && osrPath === last.osrPath && chartPath === last.chartPath) return;
    last = { aspectChoice, textureChoice, renderMode, osuPath, lazerDataPath, osrPath, chartPath, drawerOpen };
    pending = null;
    const detectTextures = textureChoice === 'auto' && renderMode === 'stable';
    if (!detectTextures) refreshTextures?.();
    if (!detectTextures && aspectChoice !== 'auto') return;
    const request = invoke('game_aspect_ratio', { renderMode, osuPath })
      .then(unwrap)
      .catch(() => null)
      .then(result => {
        if (pending !== request) return;
        pending = null;
        const detectedAspect = normalizeAspect(result?.aspect, null);
        const detectedTextureMode = detectTextures && result?.textureMode === 'sd-strict' ? 'sd-strict' : 'hd';
        store.set({ detectedAspect, detectedTextureMode });
        if (detectTextures) refreshTextures?.();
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
export function bitrateHeight(aspect, height, presets) {
  const pixels = frameWidth(aspect, height) * height;
  const distance = h => Math.abs(h * frameWidth('16:9', h) - pixels);
  return presets['16:9'].reduce((best, h) => distance(h) < distance(best) ? h : best);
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
