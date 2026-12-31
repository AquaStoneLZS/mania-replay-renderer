// Canvas ownership, frame preparation and presentation. Live playback samples
// the audio clock, paused seeks and non-gameplay scenes use the exact timeline.
import store, { pendingSceneAssets } from './store.js';
import { errorMessage } from './ipc.js';
import { sessionRebuildActive } from './session-gate.js';
import { SELECT_MS, SELECT_EXIT_MS, chartAtPlayed, playedMs, sceneOf } from './segments.js';
import { refreshPlaybackCues } from './preview-cues.js';
import { clockChartMs, srcClock } from './preview-audio.js';
import { b64ToBytes, compiledWasm, ensureWasm, preview, wasmMemory, wasmMod } from './preview-session.js';
import { frameWidth, selectPoint } from './aspect.js';
import { drawCpuFrame } from './cpu-frame.js';
import { CpuLights } from './cpu-lights.js';
import { attachPreviewGpu, probeGpuBackend } from './preview-gpu.js';
import { PreviewPerf, perfLines } from './preview-perf.js';

const cpuCanvas = document.getElementById('preview-canvas');
let gpuCanvas = document.getElementById('preview-canvas-gpu');
const perfHud = document.getElementById('perf-hud');
const pipelineBtn = document.getElementById('pipeline-btn');

let cpuCtx = null;
let gpuSprites = null;
let needsFreshCanvas = false;
let sceneHintShown = false;
const perf = new PreviewPerf();

// Presentation-latency servo: frames are requested at now+latency so the
// pixels on screen line up with the logical clock. Each tick compares the
// audio clock against the content time of the frame on screen and nudges
// latencyMs by a fraction of the error, so it follows the vsync
// staircase (⌈frameTime/16.6⌉×16.6) automatically.
let latencyMs = 33;
let lastRequestedContentMs = null;

export function resetPresentationClock() {
  lastRequestedContentMs = null;
}

export function resetSessionFrames() {
  gpuSprites = null;
  resetPerf();
  resetPresentationClock();
}

// Coalesce redraws when dragging a slider. Live playback draws on its own tick.
let settingsRenderPending = false;
export function scheduleSettingsRender() {
  if (settingsRenderPending) return;
  settingsRenderPending = true;
  requestAnimationFrame(() => {
    settingsRenderPending = false;
    const s = store.get();
    if (s.open && !s.playing) renderNow(s.nowMs);
  });
}

// --- frame rendering ---------------------------------------------------------

const cpuLights = new CpuLights();
let pendingCpuFrame = null;

export function cancelCpuFrame() {
  pendingCpuFrame = null;
  cpuLights.cancel();
}

// The Rust session invalidates its outstanding tile plan on scroll and
// dim changes. Retire its JS destination before mutating those settings.
export function cancelLazerFrame() {
  if (store.get().renderMode === 'lazer') cancelCpuFrame();
}

function presentCpu(contentMs, started, playbackFrame) {
  const prepared = performance.now();
  cpuCtx ??= cpuCanvas.getContext('2d');
  drawCpuFrame(cpuCtx, preview, wasmMemory);
  if (playbackFrame) perfSample(started, prepared, performance.now());
  lastRequestedContentMs = contentMs;
}

function renderCpuPlay(renderAt, s, playbackFrame) {
  const started = performance.now();
  let pending;
  if (playbackFrame && s.playing && !s.scrubbing && !sessionRebuildActive()) {
    pending = s.renderMode === 'lazer'
      ? cpuLights.prepareLazer(preview, wasmMemory, renderAt, compiledWasm)
      : cpuLights.prepare(preview, wasmMemory, renderAt);
  } else {
    preview.framePrepare(renderAt);
  }
  if (!pending) return presentCpu(s.playing ? renderAt : null, started, playbackFrame);

  // A seek or session swap can invalidate a finished frame before presentation.
  pendingCpuFrame = pending;
  return pending.then(valid => {
    if (!valid || pendingCpuFrame !== pending) return;
    pendingCpuFrame = null;
    presentCpu(renderAt, started, playbackFrame);
  });
}

// Time collection and submission independently for the performance HUD.
function presentGpu(renderAt, contentMs, playbackFrame) {
  const t0 = performance.now();
  let t1, failedGrade;
  try {
    preview.framePrepareGpu(renderAt);
    gpuSprites = preview.gpuSpriteCount();
    t1 = performance.now();
    failedGrade = preview.gpuDraw();
  } catch (e) {
    gpuFailed(`${e?.message ?? e}`);
    return;
  }
  if (playbackFrame) perfSample(t0, t1, performance.now());
  lastRequestedContentMs = contentMs;
  if (failedGrade) {
    console.warn(`deferred results: ${failedGrade.split(/[\\/]/).pop()} (grade decode failed)`);
    const previous = store.get().deferredFailures;
    const failures = { ...previous, results: previous.results + 1 };
    store.set({ deferredFailures: failures });
    store.setStatus(window.I18N.t('resources.deferredFailed', failures));
  }
}

function renderScene(ms, ready, s, playbackFrame) {
  resetPresentationClock();
  // Hold the last frame behind the buffer overlay until the skin is ready.
  bufferGate(!ready);
  if (!ready) return;
  if (s.pipeline === 'gpu') return presentGpu(ms, null, playbackFrame);

  // CPU freezes at the closest gameplay frame. Show the hint once per session.
  const t0 = performance.now();
  if (!sceneHintShown) {
    sceneHintShown = true;
    store.setStatus(window.I18N.t('pipeline.sceneGpuOnly'));
  }
  preview.framePrepare(ms);
  return presentCpu(null, t0, playbackFrame);
}

export function renderNow(ms, playbackFrame = false) {
  cancelCpuFrame();
  const s = store.get();
  if (!s.open) return;
  const scene = sceneOf(ms, s.durationMs, s.playStartMs);
  if (scene === 'play' && s.pipeline === 'gpu' && !s.selectReady
      && ms < s.playStartMs + SELECT_EXIT_MS * s.rate) {
    bufferGate(true);
    return;
  }
  if (scene !== 'play') {
    return renderScene(ms, scene === 'results' ? s.resultsReady : s.selectReady, s, playbackFrame);
  }
  bufferGate(false);
  // Servo: how far has the audio clock run past the content time of the
  // frame currently on screen? Nudging latencyMs toward that error drives
  // latency to the ACTUAL pipeline delay (vsync-inclusive), whatever the
  // frame rate.
  const previous = s.playing ? lastRequestedContentMs : null;
  const rate = srcClock?.rate ?? s.rate;
  if (previous !== null) {
    const chartNow = s.audioReady && srcClock ? clockChartMs() : s.nowMs;
    const err = (playedMs(chartNow, s.skipPlan) - playedMs(previous, s.skipPlan)) / rate;
    latencyMs = Math.min(200, Math.max(0, latencyMs + err * 0.2));
  }
  // Latency compensation is for live presentation. The logical clock owns
  // scene switches, and paused seeks render at the requested time.
  const leading = s.playing ? chartAtPlayed(playedMs(ms, s.skipPlan) + latencyMs * rate, s.skipPlan) : ms;
  // Several display frames can share one audio clock sample. A shrinking
  // lead must not turn forward playback into a seek and replay all judgements.
  const capped = Math.min(leading, Math.max(ms, s.durationMs - 1));
  const renderAt = Math.max(capped, previous ?? ms);
  if (s.pipeline === 'gpu') return presentGpu(renderAt, s.playing ? renderAt : null, playbackFrame);
  return renderCpuPlay(renderAt, s, playbackFrame);
}

// GPU pipeline failure path: drop to CPU, repaint, surface the reason.
// Never a blank canvas — the CPU pipeline is always one call away.
function gpuFailed(reason) {
  needsFreshCanvas = true;
  store.set({ pipeline: 'cpu', gpuBackend: null });
  renderNow(store.get().nowMs);
  store.setStatus(`${window.I18N.t('gpu.initFailed')}: ${reason}`);
}

let canvasAspect, canvasHeight;
// Show exactly one of the twin canvases — and hide BOTH when no session is
// open. The drop target owns the window before a replay is loaded.
function syncCanvases(s) {
  if (canvasAspect !== s.aspectRatio || canvasHeight !== s.activePreviewHeight) {
    canvasAspect = s.aspectRatio;
    canvasHeight = s.activePreviewHeight;
    const width = frameWidth(canvasAspect, canvasHeight);
    if (gpuCanvas.width !== width) gpuCanvas.width = width;
    if (gpuCanvas.height !== canvasHeight) gpuCanvas.height = canvasHeight;
    if (preview) {
      cancelCpuFrame();
      preview.setAspectRatio(width, canvasHeight);
      if (s.renderMode === 'lazer' && s.nowMs < s.playStartMs) void refreshPlaybackCues();
      scheduleSettingsRender();
    }
  }
  cpuCanvas.hidden = !s.open || s.pipeline !== 'cpu';
  gpuCanvas.hidden = !s.open || s.pipeline !== 'gpu';
}

// --- GPU pipeline (decision D11) -------------------------------------------------

function bindGpuCanvas() {
  gpuCanvas.addEventListener('wheel', (event) => {
    if (!event.deltaY) return;
    if (editIntro(event.deltaY > 0 ? 'next' : 'previous')) event.preventDefault();
  }, { passive: false });
  gpuCanvas.addEventListener('click', (event) => {
    const point = selectPoint(store.get().aspectRatio, gpuCanvas.getBoundingClientRect(), event.clientX, event.clientY);
    if (point && editIntro('click', ...point)) gpuCanvas.focus();
  });
}

async function attachGpu(session, backend) {
  // A failed or abandoned request can leave a canvas bound to a lost context.
  const target = needsFreshCanvas ? gpuCanvas.cloneNode(false) : gpuCanvas;
  needsFreshCanvas = true;
  const result = await attachPreviewGpu(target, backend, async (canvas, webglOnly) => {
    if (preview !== session) return null;
    const device = await wasmMod.gpuInit(canvas, webglOnly);
    if (preview !== session) {
      device.free();
      return null;
    }
    return session.gpuAttach(device);
  });
  if (preview !== session) return null;
  if (result.canvas !== gpuCanvas) {
    gpuCanvas.replaceWith(result.canvas);
    gpuCanvas = result.canvas;
    canvasAspect = null;
    syncCanvases(store.get());
    bindGpuCanvas();
  }
  needsFreshCanvas = false;
  return result.backend;
}

// Back onto the CPU pipeline (GPU off): repaint, surface the state.
function switchToCpu() {
  store.set({ pipeline: 'cpu' });
  renderNow(store.get().nowMs);
  store.setStatus(window.I18N.t('gpu.cpuActive'));
  updatePerfHud();
}

// GPU ↔ CPU toggle: the button and the G key both land here. The GPU path
// runs the full tier (3); the bisection tiers 0..2 stay available through
// wasm set_gpu_tier for future debugging but are not exposed in the UI.
async function togglePipeline() {
  const s = store.get();
  if (!s.open || !preview) {
    store.setStatus(window.I18N.t('gpu.needReplay'));
    return;
  }
  if (s.pipeline === 'gpu') {
    switchToCpu();
  } else {
    await switchToGpu(3);
  }
}

// GPU bring-up serialization: switchToGpu / reattachAfterReload each create
// a NEW wgpu device on the SAME canvas. Two concurrent gpuInit calls on one
// canvas (rapid skin switches, rebuild racing the auto-entry) freeze the
// whole window. Chain them; at most one bring-up is in flight, a failed one
// never blocks the next.
let gpuBringUp = Promise.resolve();
function queuedGpuBringUp(run) {
  const result = gpuBringUp.then(run, run);
  gpuBringUp = result.then(() => {}, () => {});
  return result;
}

// Bring the pipeline onto the GPU at `tier` (0 = static-only bisection,
// 3 = full shipping path). Any failure lands back on CPU with the reason
// in the status line. (The session-open auto-entry and the G key both
// land here.)
function switchToGpu(tier, reattach = false) {
  const session = preview;
  return queuedGpuBringUp(async () => {
    if (!session || preview !== session) return;
    // Only remember a backend that actually worked. A later G can probe again.
    const backend = store.get().gpuBackend ?? await probeGpuBackend();
    if (preview !== session) return;
    if (!backend) {
      store.setStatus(window.I18N.t('gpu.unavailable'));
      return;
    }
    try {
      let granted = backend;
      if (!reattach || !session.gpuAttached()) {
        store.setStatus(window.I18N.t('gpu.init'));
        await ensureWasm();
        if (preview !== session) return;
        granted = await attachGpu(session, backend);
        if (preview !== session) return;
      }
      store.set({ pipeline: 'gpu', gpuBackend: granted || backend, gpuTier: tier });
      session.setGpuTier(tier);
      renderNow(store.get().nowMs);
      if (store.get().pipeline !== 'gpu') return;
      store.setStatus(window.I18N.t(reattach ? 'gpu.tierActive' : 'gpu.active', {
        tier, backend: store.get().gpuBackend, n: gpuSprites,
      }));
    } catch (e) {
      if (preview !== session) return;
      gpuFailed(e?.message ?? e);
    }
    updatePerfHud();
  });
}

// A rebuilt WasmPreview (replay open / skin change) loses its GPU side:
// drop to CPU for the repaint, then try to bring the pipeline back up.
function reattachAfterReload(wasGpu) {
  const s = store.get();
  if (!wasGpu || !s.gpuBackend) return Promise.resolve();
  return switchToGpu(s.gpuTier, true);
}

// --- debug HUD ----------------------------------------------------------------

let nextPerfUpdate = 0;
let perfPipeline, perfRenderMode, perfScoreMode;

export function resetPerf() {
  cancelCpuFrame();
  perf.reset();
  nextPerfUpdate = 0;
  updatePerfHud();
}

function perfSample(t0, t1, t2) {
  const s = store.get();
  if (!s.playing || s.scrubbing || document.hidden) return;
  perf.sample(t0, t1, t2);
  if (!perfHud.hidden && perf.count && t2 >= nextPerfUpdate) {
    nextPerfUpdate = t2 + 250;
    updatePerfHud();
  }
}

function updatePerfHud() {
  if (perfHud.hidden) return;
  const s = store.get();
  const lines = perfLines(s, stats());
  if (s.build) lines.push(s.build);
  perfHud.textContent = lines.join('\n');
}

function perfToggle() {
  perfHud.hidden = !perfHud.hidden;
  updatePerfHud();
}

// Decode one deferred skin element at a time, yielding between uploads.
// In-flight loads check both generation and session to avoid stale writes.
let deferredGeneration = 0;
export let selectReady = Promise.resolve();

function resetDeferred() {
  deferredGeneration += 1;
  selectReady = Promise.resolve();
  sceneHintShown = false;
  store.set(pendingSceneAssets());
}

function kickDeferredLoad(data) {
  resetDeferred();
  const deferred = data?.deferred ?? {};
  const generation = deferredGeneration;
  const session = preview;
  const current = () => deferredGeneration === generation && preview === session;
  const load = async (family) => {
    let failed = 0;
    for (const [name, bytes] of Object.entries(deferred[family] ?? {})) {
      if (!current()) return;
      let reason;
      try {
        if (!session.loadSkinElement(name, b64ToBytes(bytes))) reason = 'texture rejected';
      } catch (error) {
        reason = error?.name || 'upload failed';
      }
      if (reason) {
        failed++;
        console.warn(`deferred ${family}: ${name.split(/[\\/]/).pop()} (${reason})`);
      }
      await new Promise((r) => setTimeout(r, 0));
    }
    if (!current()) return;
    const failures = { ...store.get().deferredFailures, [family]: failed };
    store.set({ [family + 'Ready']: true, deferredFailures: failures });
    // A repaint error must not reject selectReady and skip the results batch.
    try {
      renderNow(store.get().nowMs);
    } catch (error) {
      store.setStatus(errorMessage(error));
      return;
    }
    // A direct seek can decode the grade during the repaint and report a newer total.
    if (family === 'results' && current() && store.get().deferredFailures === failures
        && (failures.select || failures.results)) {
      store.setStatus(window.I18N.t('resources.deferredFailed', failures));
    }
  };
  selectReady = load('select');
  return selectReady.then(() => load('results'));
}

let bufferEl = null;
function bufferGate(show) {
  if (show && perf.lastEnd !== null) resetPerf();
  if (!bufferEl) bufferEl = document.getElementById('buffer-overlay');
  if (!bufferEl) return;
  bufferEl.classList.toggle('is-visible', !!show);
}

function setBufferBackground(dataUrl) {
  if (!bufferEl) bufferEl = document.getElementById('buffer-overlay');
  if (!bufferEl) return;
  const bg = bufferEl.querySelector('.buffer-overlay-bg');
  if (bg) bg.style.backgroundImage = `url(${dataUrl})`;
}

export { kickDeferredLoad, resetDeferred, setBufferBackground };

function introActive(s) {
  return s.open && s.sessionKind === 'replay' && s.pipeline === 'gpu' && !s.drawerOpen
    && !s.exporting && !s.scrubbing && s.nowMs < s.playStartMs && !sessionRebuildActive();
}

export function editIntro(command, x = 0, y = 0) {
  const s = store.get();
  if (!introActive(s) || !preview) return false;
  const time = s.nowMs - s.playStartMs + SELECT_MS;
  const actions = preview.editIntro(time, command, x, y);
  if (!actions) return false;
  const key = preview.hasLazerSelect() ? 'lazerIntroActions' : 'introActions';
  store.set({ [key]: JSON.parse(actions) });
  if (key === 'lazerIntroActions') void refreshPlaybackCues();
  if (!s.playing) scheduleSettingsRender();
  return true;
}

let lastPipelineText = null;
let introLabelLocale;

function resources() {
  if (!preview || !store.get().open || sessionRebuildActive()) return null;
  const report = JSON.parse(preview.resourceStats());
  report.wasm = wasmMemory.buffer.byteLength;
  return report;
}

function stats() {
  return {
    ...perf.stats(),
    latencyMs,
    gpuSprites,
    audioReady: store.get().audioReady,
  };
}

export function initPipeline(ctx) {
  ctx.gpu = { toggle: togglePipeline, switchToGpu, reattachAfterReload };
  ctx.perf = { toggleHud: perfToggle, stats, resources };
  document.addEventListener?.('visibilitychange', resetPerf);
  bindGpuCanvas();
  pipelineBtn.addEventListener('click', () => {
    pipelineBtn.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
    void togglePipeline();
  });
}

export function syncPipeline(s) {
  syncCanvases(s);
  if (s.pipeline !== perfPipeline || s.renderMode !== perfRenderMode || s.scoreMode !== perfScoreMode) {
    if (s.pipeline === 'gpu' || s.renderMode !== perfRenderMode) cpuLights.dispose();
    perfPipeline = s.pipeline;
    perfRenderMode = s.renderMode;
    perfScoreMode = s.scoreMode;
    gpuSprites = null;
    resetPerf();
  }
  const tab = introActive(s) ? 0 : -1;
  if (gpuCanvas.tabIndex !== tab) gpuCanvas.tabIndex = tab;
  if (s.locale !== introLabelLocale) {
    introLabelLocale = s.locale;
    updatePerfHud();
    gpuCanvas.setAttribute('aria-label', window.I18N.t('intro.controls'));
  }
  // Reflect the active pipeline on the toggle button (click = switch).
  const text = window.I18N.t(s.pipeline === 'gpu' ? 'pipeline.gpu' : 'pipeline.cpu');
  if (text !== lastPipelineText) {
    lastPipelineText = text;
    pipelineBtn.textContent = text;
  }
}
