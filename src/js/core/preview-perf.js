const WINDOW = 240;
const SLOW_MS = 16.7;

// Store completion intervals and the two stages of the frame ending each
// interval. Measuring integer microseconds keeps the slow-frame boundary exact.
export class PreviewPerf {
  intervals = new Float64Array(WINDOW);
  wasm = new Float64Array(WINDOW);
  blit = new Float64Array(WINDOW);

  constructor() {
    this.reset();
  }

  reset() {
    this.lastEnd = null;
    this.count = 0;
    this.next = 0;
  }

  sample(start, split, end) {
    const finish = Math.round(end * 1000);
    const previous = this.lastEnd;
    this.lastEnd = finish;
    if (previous === null || finish <= previous) return;
    this.intervals[this.next] = finish - previous;
    this.wasm[this.next] = split - start;
    this.blit[this.next] = end - split;
    this.next = (this.next + 1) % WINDOW;
    this.count = Math.min(this.count + 1, WINDOW);
  }

  // Only sort on a HUD refresh or drawer poll, never in the frame sampler.
  stats() {
    const n = this.count;
    if (!n) return {
      count: 0, fps: null, frameMs: null, p95Ms: null, lowFps: null, slowFrames: null,
      wasmMs: null, blitMs: null,
    };
    const sorted = this.intervals.slice(0, n).sort();
    const sum = (total, value) => total + value;
    const frameMs = sorted.reduce(sum, 0) / n / 1000;
    const worst = sorted.subarray(n - Math.ceil(n / 100));
    return {
      count: n, frameMs, fps: 1000 / frameMs,
      p95Ms: sorted[Math.ceil(n * 0.95) - 1] / 1000,
      lowFps: n < 100 ? null : 1e6 * worst.length / worst.reduce(sum, 0),
      slowFrames: sorted.reduce((total, us) => total + (us > SLOW_MS * 1000), 0),
      wasmMs: this.wasm.subarray(0, n).reduce(sum, 0) / n,
      blitMs: this.blit.subarray(0, n).reduce(sum, 0) / n,
    };
  }
}

export function perfLines(s, p) {
  const t = window.I18N.t;
  const format = (value, unit = 'ms') => value == null ? '—' : value.toFixed(1) + unit;
  const gpu = s.pipeline === 'gpu';
  const pipeline = gpu ? `GPU(${s.gpuBackend ?? '?'})` : 'CPU';
  const slow = p.count ? `${p.slowFrames} / ${p.count}` : '—';
  return [
    `${t('hud.pipeline')} ${pipeline}` + (gpu ? ` · ${t('hud.tier')} ${s.gpuTier} · ${t('hud.sprites')} ${p.gpuSprites ?? '—'}` : ''),
    `${t('hud.fps')} ${format(p.fps, '')} · ${t('hud.frame')} ${format(p.frameMs)}`,
    `${t('hud.p95')} ${format(p.p95Ms)} · ${t('hud.low')} ${format(p.lowFps, ' FPS')}`,
    `${t('hud.slow')} (>${SLOW_MS}ms) ${slow}`,
    `${t(gpu ? 'hud.collect' : 'hud.wasm')} ${format(p.wasmMs)} · ${t(gpu ? 'hud.gpu' : 'hud.blit')} ${format(p.blitMs)}`,
  ];
}

// The same path-free summary appears in the drawer and the copied report.
export function resourceLines(s, report) {
  const t = key => window.I18N.t('resources.' + key);
  if (!report) return [t('empty')];
  const mib = value => (value / 1048576).toFixed(2) + ' MiB';
  const { gpu, wasm, pixels, cached } = report;
  const lines = [
    `${s.renderMode} · ${s.pipeline === 'gpu' ? s.gpuBackend : 'CPU'} · ${s.textureMode}`,
    `${t('wasm')}  ${mib(wasm)}`,
    `${t('pixels')}  ${mib(pixels)}`,
    `${t('cached')}  ${mib(cached)}`,
  ];
  if (s.deferredFailures.select || s.deferredFailures.results) {
    lines.push(window.I18N.t('resources.deferredFailed', s.deferredFailures));
  }
  if (!gpu) return lines;
  lines.push('', `${gpu.backend} · ${gpu.width}×${gpu.height} · ${t('limit')} ${gpu.limit}`,
    `${t('total')}  ${mib(gpu.total)}`, `${t('unused')}  ${mib(gpu.unused)}`,
    `${t('peak')}  ${mib(gpu.peak)}`, `${t('released')}  ${mib(gpu.released)}`, '');
  for (const [group, bytes] of Object.entries(gpu.groups).sort((a, b) => b[1] - a[1])) {
    if (bytes) lines.push(`${t(group)}  ${mib(bytes)}`);
  }
  lines.push('', `${t('top')} (${gpu.top.length}/${gpu.count})`);
  for (const [size, slot, group, w, h, levels, drawn, format] of gpu.top) {
    lines.push(`#${slot} ${t(group)} · ${mib(size)}`,
      `  ${w}×${h} · ${format} · mip ×${levels}${drawn ? '' : ' · ' + t('pending')}`);
  }
  return lines;
}
