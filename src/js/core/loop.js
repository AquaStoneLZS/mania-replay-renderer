// Core loop: wasm host + frame rendering + the
// audio-visual servo clock + CPU/GPU pipeline + transport (play / pause /
// seek / scrub).
//
// The clock, servo and scrub semantics ARE the acceptance criteria — do
// not "simplify" them.

import store, { effectiveBgBrightness, playbackOffsets } from './store.js';
import { convertFileSrc, errorMessage, invoke, unwrap } from './ipc.js';
import { sessionRebuildActive, waitSessionIdle } from './session-gate.js';
import { createSoundCache } from './sound-cache.js';
import { frameWidth, selectPoint } from './aspect.js';
import { drawCpuFrame } from './cpu-frame.js';
import { CpuLights } from './cpu-lights.js';
import { attachPreviewGpu, probeGpuBackend } from './preview-gpu.js';
import { PreviewPerf, perfLines } from './preview-perf.js';
import {
  SELECT_MS, SELECT_EXIT_MS, RESULTS_MS, APPLAUSE_AT_MS, sceneOf, clampToTimeline, playedMs, chartAtPlayed, setSelectMs,
  setResultsMs, LAZER_RESULTS, skipLandingMs,
} from './segments.js';

const cpuCanvas = document.getElementById('preview-canvas');
let gpuCanvas = document.getElementById('preview-canvas-gpu');
const perfHud = document.getElementById('perf-hud');
const pipelineBtn = document.getElementById('pipeline-btn');

let ctx = null; // app context — transport/gpu/perf services hang off it

// --- wasm host -------------------------------------------------------------

// Glue module + linear memory. The Memory OBJECT's identity survives
// memory.grow (only .buffer is replaced), so it is stored once and .buffer
// is re-read every frame. wasmMod is assigned only after a successful
// instantiate — a failed init must not short-circuit the retry with a
// half-set module.
let wasmMod = null;
let wasmMemory = null;
let compiledWasm = null;
let wasmInit = null;
let preview = null; // current WasmPreview session; a rebuild replaces it

export function ensureWasm() {
  if (!wasmInit) {
    wasmInit = (async () => {
      const mod = await import('/wasm/preview.js');
      const response = await fetch('/wasm/preview_bg.wasm');
      if (!response.ok) throw new Error(`Wasm HTTP ${response.status}`);
      compiledWasm = await WebAssembly.compile(await response.arrayBuffer());
      const exports = await mod.default({ module_or_path: compiledWasm });
      wasmMemory = exports.memory;
      wasmMod = mod;
    })().catch(error => {
      wasmInit = null;
      throw error;
    });
  }
  return wasmInit;
}

export function getSession() {
  return preview;
}

// Content keys of the files the preview has decoded: every load command
// gets them, and sends those files as cache markers instead of their bytes.
export function cachedContentKeys() {
  return wasmMod ? wasmMod.cachedContentKeys() : [];
}

// The scene fonts (Microsoft YaHei takes seconds to parse) are parsed once,
// right after start-up, and reused by every session. Loads wait for it so
// the font files are never shipped twice.
let sceneFontsWarm = null;
export function warmSceneFonts() {
  if (!sceneFontsWarm) {
    sceneFontsWarm = (async () => {
      await ensureWasm();
      const { images } = unwrap(await invoke('scene_fonts', { cached: cachedContentKeys() }));
      const { names, bytes } = imageTable(images);
      wasmMod.warmSceneFonts(names, bytes);
    })().catch((e) => console.warn(`scene fonts: ${e?.message ?? e}`));
  }
  return sceneFontsWarm;
}

export function setSession(next, scrollOverride = null) {
  cancelCpuFrame();
  eng.playRequest = null;
  resumeToken = null;
  if (scrollOverride !== null) next.setScrollSetting(scrollOverride);
  const old = preview;
  // A GPU session hands its renderer (device, surface, pipelines) on, so
  // reattachAfterReload skips the bring-up.
  if (old && old !== next && store.get().pipeline === 'gpu') old.gpuTransferTo(next);
  preview = next;
  if (old !== next) {
    // Replay auto-detection can change the render mode after construction.
    if (store.get().lazerDimLevel !== null) store.set({ lazerDimLevel: null });
    next.setBgBrightness(effectiveBgBrightness(store.get()));
    const { laneColours } = store.get();
    if (laneColours.mode !== 'skin') next.setLaneColours(JSON.stringify(laneColours));
    resetSceneAudio();
    if (store.get().scrubbing) {
      eng.scrubWasPlaying = false;
      store.set({ scrubbing: false });
    }
  }
  eng.gpuSprites = null;
  resetPerf();
  eng.lastRequestedContentMs = null;
  // The replaced session's wasm memory (decoded skin, CPU textures, GPU
  // upload copies) is released now instead of whenever the JS wrapper gets
  // collected. Async work that captured it (deferred skin loads, the lazer
  // scene) checks `preview === session` before every call.
  if (old && old !== next) old.free();
  if (eng.srcClock && !eng.srcClock.intro) preview?.setScrollPlaybackRate(eng.srcClock.rate);
  // The opener commits the new chart path to the store right after this.
  queueMicrotask(() => {
    if (preview !== next) return;
    void applyLazerScene();
    // A live stable skin rebuild leaves the song running. The new stack
    // is committed by the caller before this microtask.
    if (eng.rafId !== null && store.get().renderMode === 'stable') void refreshPlaybackCues();
  });
}

// The latest lazer scene request (setSession's, or a lazer skin change
// meanwhile, which supersedes it). Never rejects: loadLazerScene reports its
// own errors. Openers wait for it before ending the loading card, so
// playback never starts on a session whose lazer scene, sounds and cues are
// not in yet; a request that supersedes the awaited one is awaited too.
let sceneReady = Promise.resolve();
export async function lazerSceneReady() {
  let awaited;
  do {
    awaited = sceneReady;
    await awaited;
  } while (awaited !== sceneReady);
}

// Resolve the lazer skin stack and local settings on session, mode or skin
// changes (D14). Both pipelines show black during gameplay until the first
// scene arrives. A failed replacement leaves the last valid scene in use.
let lazerSceneGeneration = 0;
export function applyLazerScene() {
  sceneReady = loadLazerScene();
  return sceneReady;
}

async function loadLazerScene() {
  const s = store.get();
  const session = preview;
  const chartPath = s.chartPath || s.replayChartPath;
  const generation = ++lazerSceneGeneration;
  if (!session || s.renderMode !== 'lazer' || !chartPath) return;
  try {
    // The replay player's overlays (message, mods) need the replay.
    const osrPath = s.sessionKind === 'replay' ? s.osrPath : null;
    const spec = unwrap(await invoke('lazer_play_scene', {
      chartPath, stack: s.lazerSkinStack, osrPath, autoRate: s.rate, cached: cachedContentKeys(),
    }));
    if (generation !== lazerSceneGeneration || preview !== session || s.renderMode !== 'lazer') return;
    if (spec.select?.chrome && Number.isInteger(s.lazerClockStart)) {
      spec.select.chrome.toolbar.clock_start = s.lazerClockStart;
    }
    cancelCpuFrame();
    session.setLazerScene(JSON.stringify(spec));
    resetSceneAudio();
    eng.gameplayBuffers = decodeGameplaySounds(spec);
    if (session.hasLazerSelect()) session.restoreIntro(JSON.stringify(store.get().lazerIntroActions));
    const settings = spec.settings || {};
    applyOffsets({
      lazerSceneRevision: generation,
      lazerDimLevel: settings.dim_level ?? null,
      lazerOffsets: {
        globalMs: Math.min(300, Math.max(-300, Math.round((settings.audio_offset ?? 0) + (settings.platform_offset ?? 0)))),
        localMs: Math.min(1000, Math.max(-1000, Math.round(-(spec.beatmap_offset ?? 0)))),
      },
    });
    session.setBgBrightness(effectiveBgBrightness(store.get()));
    refreshPlayTiming();
    void refreshPlaybackCues();
    const omitted = spec.hud?.unsupported ?? [];
    if (omitted.length && store.get().renderMode === 'lazer') {
      const components = omitted.map(type => type.split('.').at(-1)).join(', ');
      store.setStatus(window.I18N.t('renderMode.hudUnsupported', { components }));
    }
    scheduleSettingsRender();
  } catch (e) {
    if (generation !== lazerSceneGeneration || preview !== session) return;
    store.setStatus(errorMessage(e));
  }
}

export function applyScrollSetting(override) {
  if (!preview || sessionRebuildActive()) return;
  cancelLazerFrame();
  preview.setScrollSetting(override);
  store.set({ scrollOverride: override });
  scheduleSettingsRender();
}

export function applyOffsets(patch) {
  const s = store.get();
  const before = playbackOffsets(s);
  const after = playbackOffsets({ ...s, ...patch });
  if (before.globalOffsetMs === after.globalOffsetMs && before.localOffsetMs === after.localOffsetMs) {
    store.set(patch);
    return;
  }
  // Freeze on the old chart clock before rebasing the source on the new one.
  const resume = s.playing || eng.playRequest !== null;
  if (resume) stopPlayback();
  store.set(patch);
  if (s.audioReady) {
    applySongLength();
    if (eng.resultsEntered && s.nowMs < s.durationMs) exitResults();
    const clamped = clampToTimeline(s.nowMs, s.durationMs, s.playStartMs);
    if (clamped !== s.nowMs) store.set({ nowMs: clamped });
  }
  if (resume) void resumeWhenIdle();
  else scheduleSettingsRender();
}

// 手动轨道平移上限（osu 单位，±从居中起算）——与 Rust
// `render::STAGE_PAN_LIMIT` 同步；drawer init 用它灌滑块的 min/max
// （index.html 不写死），main bootstrap 用它 clamp config 读回值。
export const STAGE_PAN_LIMIT = 240;

// 把 store 的轨道设置推给当前会话（抽屉开关/滑块的写路径；无会话时
// 只写 store，新会话在 create*Preview 里带上）。静态层键含 pan/centered，
// 变化触发重建——重绘合并到单飞 rAF：拖动/键盘连发每帧最多渲一次，且
// 播放中让 tick 自己渲（不重复），仅暂停/静止时主动渲一帧。
export function applyStageLayout() {
  const s = store.get();
  if (preview) preview.setStageLayout(s.stageFollowSkin, s.stagePanX);
  scheduleSettingsRender();
}

export function applyLaneColours() {
  cancelLazerFrame();
  preview?.setLaneColours(JSON.stringify(store.get().laneColours));
  scheduleSettingsRender();
}

export function applyBgBrightness() {
  cancelLazerFrame();
  preview?.setBgBrightness(effectiveBgBrightness(store.get()));
  scheduleSettingsRender();
}

// 渲染模式（决策 D14，高级页下拉框）：推给当前会话，下一帧起生效。
export function applyRenderMode() {
  const s = store.get();
  preview?.setRenderMode(s.renderMode);
  preview?.setBgBrightness(effectiveBgBrightness(s));
  // The music's pitch and offsets follow the render mode: restart the
  // playing source.
  if (s.audioReady) applySongLength();
  if (s.audioReady && eng.srcClock && !eng.srcClock.intro) {
    stopSource();
    startGameplaySource(s.nowMs, s.rate);
  }
  refreshPlayTiming();
  if (s.renderMode === 'lazer' && (s.chartPath || s.replayChartPath)) clearPlaybackCues();
  else void refreshPlaybackCues();
  scheduleSettingsRender();
  void applyLazerScene();
}

// 游玩起点、跳过和默认流速随渲染模式变（lazer 场景就绪后生效）：
// 从会话重读，停在旧起点上的进度跟到新起点。
function refreshPlayTiming() {
  if (!preview) return;
  const meta = preview.meta();
  const playStartMs = Number(meta.play_start_ms) || 0;
  setSelectMs(Number(meta.intro_ms));
  setResultsMs(Number(meta.outro_ms), meta.lazer_results);
  const s = store.get();
  const patch = { playStartMs, skipPlan: JSON.parse(meta.skip_plan || 'null'), scrollSetting: Number(meta.scroll_setting) };
  // lazer 的游玩段止于推送结算页，随场景变。
  const durationMs = Number(meta.duration_ms);
  if (Number.isFinite(durationMs) && durationMs > playStartMs) patch.durationMs = durationMs;
  if (s.nowMs === s.playStartMs) patch.nowMs = playStartMs;
  store.set(patch);
}

export function applyScoreMeter() {
  const s = store.get();
  preview?.setScoreMeter(s.scoreMeter, s.scoreMeterSize);
  scheduleSettingsRender();
}

export function applyProgressBar() {
  preview?.setProgressBar(store.get().progressBar);
  scheduleSettingsRender();
}

export function applyScoreboard() {
  preview?.setScoreboard(store.get().scoreboard);
  scheduleSettingsRender();
}

// 前奏跳过（播放页）：模式推给会话，再把会话算出的跳转写回 store（进度条/播放循环读它）。
export function applySkip() {
  const s = store.get();
  if (!preview) return;
  // The opening cue queue (the skip click's sound) is built when playback
  // starts: restart in place so it follows the new jump.
  const resume = s.playing || eng.playRequest !== null;
  if (resume) stopPlayback();
  preview.setSkipMode(s.skipMode, s.skipAtSec * 1000);
  store.set({ skipPlan: JSON.parse(preview.skipPlan()) });
  if (resume) void resumeWhenIdle();
  scheduleSettingsRender();
}

let settingsRenderPending = false;
function scheduleSettingsRender() {
  if (settingsRenderPending) return;
  settingsRenderPending = true;
  requestAnimationFrame(() => {
    settingsRenderPending = false;
    const s = store.get();
    if (s.open && !s.playing) renderNow(s.nowMs);
  });
}

function b64ToBytes(b64) {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) out[i] = bin.charCodeAt(i);
  return out;
}

// Skin bytes → wasm probe map (name → Uint8Array), shared by every loader.
function imageTable(images) {
  const names = [];
  const bytes = [];
  for (const [name, b64] of Object.entries(images || {})) {
    names.push(name);
    bytes.push(b64ToBytes(b64));
  }
  return { names, bytes };
}

// `scoreMode`：新打开回放传回放本身的模式；换肤重建缺省继承当前模式。
export function createReplayPreview(data, introActions = [], scoreMode = store.get().scoreMode || 'v1') {
  const { names, bytes } = imageTable(data.images);
  // Reserve the deferred skin slots before loadSkinElement receives the bytes.
  const next = new wasmMod.WasmPreview(
    b64ToBytes(data.osr),
    data.chart,
    names,
    bytes,
    data.deferred_names || [],
    data.date_text ?? '',
  );
  if (data.songselect) next.setSongselect(JSON.stringify(data.songselect));
  if (introActions.length) next.restoreIntro(JSON.stringify(introActions));
  // 轨道位置：新会话带上前端保存的开关/平移（默认跟随皮肤）。
  const stage = store.get();
  next.setAspectRatio(frameWidth(stage.aspectRatio, 1080), 1080);
  next.setStageLayout(stage.stageFollowSkin, stage.stagePanX);
  next.setRenderMode(stage.renderMode);
  // 计分模式：重建判定层+hub。
  if (typeof next.setScoreMode === 'function') next.setScoreMode(scoreMode);
  next.setScoreMeter(stage.scoreMeter, stage.scoreMeterSize);
  next.setProgressBar(stage.progressBar);
  next.setScoreboard(stage.scoreboard);
  next.setSkipMode(stage.skipMode, stage.skipAtSec * 1000);
  return next;
}

export function createAutoPreview(data, rate) {
  const { names, bytes } = imageTable(data.images);
  // wasm-bindgen named constructor: a STATIC factory on the exported class,
  // not its own class — call it without `new` (it throws on Err).
  const next = wasmMod.WasmPreview.newAuto(
    data.chart,
    names,
    bytes,
    data.deferred_names || [],
    rate,
    data.date_text ?? '',
  );
  if (data.songselect) next.setSongselect(JSON.stringify(data.songselect));
  // 轨道位置：与 createReplayPreview 同款（换肤/换倍速重建也
  // 必须继承，否则一次重建就把用户摆好的轨道位置打回默认）。
  const stage = store.get();
  next.setAspectRatio(frameWidth(stage.aspectRatio, 1080), 1080);
  next.setStageLayout(stage.stageFollowSkin, stage.stagePanX);
  next.setRenderMode(stage.renderMode);
  if (typeof next.setScoreMode === 'function') next.setScoreMode(stage.scoreMode || 'v1');
  next.setScoreMeter(stage.scoreMeter, stage.scoreMeterSize);
  next.setProgressBar(stage.progressBar);
  next.setScoreboard(stage.scoreboard);
  next.setSkipMode(stage.skipMode, stage.skipAtSec * 1000);
  return next;
}

/// 计分模式：'v1' | 'v2' | 'lazer'——同一 preview 内由 wasm
/// 重建判定层与 hub（换规则重判），时间轴/音频不动；画面全链（判定图/
/// combo/血条/结算）随重判结果，下一帧起生效。
export function setScoreMode(mode) {
  const m = mode === 'v2' ? 'v2' : mode === 'lazer' || mode === 'v3' ? 'lazer' : 'v1';
  const changed = m !== store.get().scoreMode;
  store.set({ scoreMode: m });
  let ok = true;
  if (preview && typeof preview.setScoreMode === 'function') {
    try {
      preview.setScoreMode(m);
    } catch (e) {
      ok = false;
      console.warn('setScoreMode failed', e);
    }
  }
  if (!ok) store.set({ scoreMode: 'v1' }); // 失败回退（UI 不谎报）
  if (ok && changed && preview) {
    // The last judgement determines when lazer pushes its results screen.
    if (store.get().renderMode === 'lazer') refreshPlayTiming();
    void refreshPlaybackCues();
  }
  // 暂停/静止时主动渲一帧（同 applyStageLayout——播放中让 tick 自己渲）。
  scheduleSettingsRender();
}

// --- engine state (loop-private; UI-visible slices live in the store) ------

const eng = {
  rafId: null,
  playRequest: null,
  cpuCtx: null,       // cached 2d context of the CPU canvas
  lastWallMs: null,   // previous tick's rAF timestamp (no-audio fallback)
  // Presentation-latency servo: frames are requested at now+latency so the
  // pixels on screen line up with the logical clock. Each tick compares the
  // audio clock against the content time of the frame on screen and nudges
  // latencyMs by a fraction of the error, so it follows the vsync
  // staircase (⌈frameTime/16.6⌉×16.6) automatically.
  latencyMs: 33,
  lastRequestedContentMs: null,
  lastRenderedMs: -1,
  audioCtx: null,
  song: null,
  workletModule: null,
  sourceId: 0,
  masterGain: null,   // volume/mute node: src → songGain → masterGain → destination
  songGain: null,     // song-only gain (results duck, scheduleSongGain)
  loaderLow: null,    // PlayerLoader track filters (songGain → low → high → master)
  loaderHigh: null,
  applauseSrc: null,  // 结算场景掌声（走同一 masterGain）
  applausePending: null, // 掌声加载单飞句柄（在途 promise）
  openingQueue: [],
  openingSources: [],
  gameplayBuffers: new Map(), // lazer 游玩音效：文件名 → Promise<AudioBuffer|null>
  gameplayQueue: [],          // 本次播放的 cue（按时刻排序）
  gameplayNext: 0,
  gameplaySources: new Set(),
  cueTables: null,
  cueToken: 0,
  resultsEntered: false, // 跨入结算段一次性标志（applause 触发）
  srcClock: null,     // { ctxT0, song0Ms } — position anchor at source start
  scrubWasPlaying: false,
  gpuSprites: null,   // sprites in the last built GPU draw list (HUD)
  gpuProbePromise: null,
  sceneHintShown: false, // CPU 管线场景缺席提示（每会话一次）
  perf: new PreviewPerf(),
};

// --- frame rendering ---------------------------------------------------------

const cpuLights = new CpuLights();
let pendingCpuFrame = null;

function cancelCpuFrame() {
  pendingCpuFrame = null;
  cpuLights.cancel();
}

// The Rust session invalidates its outstanding tile plan on scroll and
// dim changes. Retire its JS destination before mutating those settings.
function cancelLazerFrame() {
  if (store.get().renderMode === 'lazer') cancelCpuFrame();
}

function presentCpu(ms, contentMs, started, playbackFrame) {
  const prepared = performance.now();
  eng.cpuCtx ??= cpuCanvas.getContext('2d');
  drawCpuFrame(eng.cpuCtx, preview, wasmMemory);
  if (playbackFrame) perfSample(started, prepared, performance.now());
  eng.lastRequestedContentMs = contentMs;
  eng.lastRenderedMs = ms;
}

function renderCpuPlay(ms, renderAt, s, playbackFrame) {
  const started = performance.now();
  let pending;
  if (playbackFrame && s.playing && !s.scrubbing && !sessionRebuildActive()) {
    pending = s.renderMode === 'lazer'
      ? cpuLights.prepareLazer(preview, wasmMemory, renderAt, compiledWasm)
      : cpuLights.prepare(preview, wasmMemory, renderAt);
  } else {
    preview.framePrepare(renderAt);
  }
  if (!pending) return presentCpu(ms, s.playing ? renderAt : null, started, playbackFrame);

  // A seek or session swap can invalidate a finished frame before presentation.
  pendingCpuFrame = pending;
  return pending.then(valid => {
    if (!valid || pendingCpuFrame !== pending) return;
    pendingCpuFrame = null;
    presentCpu(ms, renderAt, started, playbackFrame);
  });
}

function renderNow(ms, playbackFrame = false) {
  cancelCpuFrame();
  const s = store.get();
  if (!s.open) return;
  // 场景帧：sceneOf ≠ play → 选曲/结算——场景时钟即画面时钟，
  // 伺服延迟补偿不参与。GPU collect+submit 同非场景分支；CPU 管线场景缺席
  // （wasm 侧钳进游玩段冻结）——与 hub 同款降级。
  const scene = sceneOf(ms, s.durationMs, s.playStartMs);
  if (scene === 'play' && s.pipeline === 'gpu' && !s.selectReady
      && ms < s.playStartMs + SELECT_EXIT_MS * s.rate) {
    bufferGate(true);
    return;
  }
  if (scene !== 'play') {
    eng.lastRequestedContentMs = null;
    // 缓冲门（分批加载）：目标段家族未热更新完成 → BG 高斯模糊+提示
    // 覆盖（canvas 保留上一帧），加载完成自动揭幕。选曲段/结算段各自判断。
    const familyReady = scene === 'results'
      ? s.resultsReady
      : s.selectReady;
    bufferGate(!familyReady);
    if (!familyReady) {
      eng.lastRenderedMs = ms;
      return;
    }
    const t0 = performance.now();
    let t1;
    if (s.pipeline === 'gpu') {
      try {
        preview.framePrepareGpu(ms);
        eng.gpuSprites = preview.gpuSpriteCount();
        t1 = performance.now();
        preview.gpuDraw();
      } catch (e) {
        gpuFailed(`${e?.message ?? e}`);
        return;
      }
    } else {
      // CPU 管线场景缺席（wasm 侧钳进游玩段冻结）——画面静默冻结帧，
      // 状态条提示一次。
      if (!eng.sceneHintShown) {
        eng.sceneHintShown = true;
        store.setStatus(window.I18N.t('pipeline.sceneGpuOnly'));
      }
      preview.framePrepare(ms);
      return presentCpu(ms, null, t0, playbackFrame);
    }
    if (playbackFrame) perfSample(t0, t1, performance.now());
    eng.lastRenderedMs = ms;
    return;
  }
  // 回到游玩段：缓冲门必藏（场景段专属）。
  bufferGate(false);
  // Servo: how far has the audio clock run past the content time of the
  // frame currently on screen? Nudging latencyMs toward that error drives
  // latency to the ACTUAL pipeline delay (vsync-inclusive), whatever the
  // frame rate.
  const previous = s.playing ? eng.lastRequestedContentMs : null;
  if (previous !== null) {
    const chartNow = s.audioReady && eng.srcClock ? clockChartMs() : s.nowMs;
    const err = chartNow - previous;
    eng.latencyMs = Math.min(200, Math.max(0, eng.latencyMs + err * 0.2));
  }
  // Latency compensation is for live presentation. The logical clock owns
  // scene switches, and paused seeks render at the requested time.
  const lead = s.playing ? eng.latencyMs * (s.audioReady ? eng.srcClock?.rate ?? s.rate : 1.0) : 0;
  // Several display frames can share one audio clock sample. A shrinking
  // lead must not turn forward playback into a seek and replay all judgements.
  const renderAt = Math.min(Math.max(ms + lead, previous ?? ms), Math.max(ms, s.durationMs - 1));
  if (s.pipeline === 'gpu') {
    // GPU segments: judge+draw-list (collect) and wgpu submit, timed
    // separately — the split says whether the cost lives in scene
    // preparation or in the graphics submission.
    const t0 = performance.now();
    try {
      preview.framePrepareGpu(renderAt);
      eng.gpuSprites = preview.gpuSpriteCount();
    } catch (e) {
      gpuFailed(`${e?.message ?? e}`);
      return;
    }
    const t1 = performance.now();
    try {
      preview.gpuDraw();
    } catch (e) {
      gpuFailed(`${e?.message ?? e}`);
      return;
    }
    if (playbackFrame) perfSample(t0, t1, performance.now());
  } else {
    return renderCpuPlay(ms, renderAt, s, playbackFrame);
  }
  eng.lastRequestedContentMs = s.playing ? renderAt : null;
  eng.lastRenderedMs = ms;
}

// GPU pipeline failure path: drop to CPU, repaint, surface the reason.
// Never a blank canvas — the CPU pipeline is always one call away.
function gpuFailed(reason) {
  store.set({ pipeline: 'cpu' }); // onState swaps the canvases
  renderNow(store.get().nowMs);
  store.setStatus(`${window.I18N.t('gpu.initFailed')}: ${reason}`);
}

let canvasAspect;
// Show exactly one of the twin canvases — and hide BOTH when no session is
// open (首屏画布 + 拖入引导 owns the window; scenes render GPU-only).
function syncCanvases(s) {
  if (canvasAspect !== s.aspectRatio) {
    canvasAspect = s.aspectRatio;
    const width = frameWidth(canvasAspect, 1080);
    if (gpuCanvas.width !== width) gpuCanvas.width = width;
    if (preview) {
      cancelCpuFrame();
      preview.setAspectRatio(width, 1080);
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

async function attachGpu(backend) {
  const result = await attachPreviewGpu(gpuCanvas, backend, async (canvas, webglOnly) => {
    const device = await wasmMod.gpuInit(canvas, webglOnly);
    return preview.gpuAttach(device);
  });
  if (result.canvas !== gpuCanvas) {
    gpuCanvas.replaceWith(result.canvas);
    gpuCanvas = result.canvas;
    canvasAspect = null;
    syncCanvases(store.get());
    bindGpuCanvas();
  }
  // Reuse the working backend across G toggles and session changes.
  eng.gpuProbePromise = Promise.resolve(result.backend);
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
function switchToGpu(tier) {
  return queuedGpuBringUp(async () => {
    const backend = await (eng.gpuProbePromise ??= probeGpuBackend());
    if (!backend) {
      store.setStatus(window.I18N.t('gpu.unavailable'));
      return;
    }
    store.setStatus(window.I18N.t('gpu.init'));
    try {
      await ensureWasm();
      const granted = await attachGpu(backend);
      store.set({ pipeline: 'gpu', gpuBackend: granted || backend, gpuTier: tier });
      preview.setGpuTier(tier);
      renderNow(store.get().nowMs);
      if (store.get().pipeline !== 'gpu') return;
      store.setStatus(window.I18N.t('gpu.active', { backend: store.get().gpuBackend ?? '?' }));
    } catch (e) {
      store.set({ pipeline: 'cpu', gpuBackend: null });
      renderNow(store.get().nowMs);
      store.setStatus(`${window.I18N.t('gpu.initFailed')}: ${e?.message ?? e}`);
    }
  });
}

// A rebuilt WasmPreview (replay open / skin change) loses its GPU side:
// drop to CPU for the repaint, then try to bring the pipeline back up.
function reattachAfterReload(wasGpu) {
  return queuedGpuBringUp(async () => {
    const s = store.get();
    if (!wasGpu || !s.gpuBackend) return;
    try {
      // The renderer handed over by setSession, else a fresh bring-up.
      let granted = null;
      if (!preview.gpuAttached()) {
        granted = await attachGpu(s.gpuBackend);
      }
      store.set({ pipeline: 'gpu', gpuBackend: granted || s.gpuBackend });
      preview.setGpuTier(s.gpuTier); // fresh session — re-apply the tier
      renderNow(store.get().nowMs);
      if (store.get().pipeline !== 'gpu') return;
      store.setStatus(window.I18N.t('gpu.tierActive', {
        tier: s.gpuTier,
        backend: store.get().gpuBackend ?? '?',
        n: eng.gpuSprites,
      }));
    } catch (e) {
      store.set({ pipeline: 'cpu', gpuBackend: null });
      renderNow(store.get().nowMs);
      store.setStatus(`${window.I18N.t('gpu.initFailed')}: ${e?.message ?? e}`);
    }
    updatePerfHud();
  });
}

// --- debug HUD ----------------------------------------------------------------

let nextPerfUpdate = 0;
let perfPipeline, perfRenderMode, perfScoreMode;

function resetPerf() {
  cancelCpuFrame();
  eng.perf.reset();
  nextPerfUpdate = 0;
  updatePerfHud();
}

function perfSample(t0, t1, t2) {
  const s = store.get();
  if (!s.playing || s.scrubbing || document.hidden) return;
  eng.perf.sample(t0, t1, t2);
  if (!perfHud.hidden && eng.perf.count && t2 >= nextPerfUpdate) {
    nextPerfUpdate = t2 + 250;
    updatePerfHud();
  }
}

function updatePerfHud() {
  if (perfHud.hidden) return;
  const s = store.get();
  const lines = perfLines(s, ctx.perf.stats());
  if (s.build) lines.push(s.build);
  perfHud.textContent = lines.join('\n');
}

function perfToggle() {
  perfHud.hidden = !perfHud.hidden;
  updatePerfHud();
}

// --- clock (audio-visual sync core) --------------------------------------------

// Every anchor comes from the worklet's audio frame and decoded sample
// position. The hardware clock interpolates between those anchors.
function clockSourceMs() {
  const c = eng.srcClock;
  if (!c) return store.get().nowMs;
  const progressed = (eng.audioCtx.currentTime - c.ctxT0) * 1000 * c.rate;
  if (c.prerollFrom != null) return Math.max(c.prerollFrom, progressed);
  // Before the scheduled start time the progress reads negative — hold at
  // the seek target until the first audible sample.
  return c.song0Ms + Math.max(0, progressed);
}

function clockIntroMs(clock) {
  return clock.intro.timelineMs + (clockSourceMs() - clock.intro.sourceMs) * clock.intro.replayRate / clock.intro.plan.rate;
}

function musicStartMs(rate) {
  const { globalOffsetMs, localOffsetMs } = playbackOffsets(store.get());
  return wasmMod.musicStartMs(globalOffsetMs, localOffsetMs, rate);
}

function clockChartMs() {
  return clockSourceMs() + eng.srcClock.musicStartMs;
}

// --- 分批加载 -------------------------------------------------------------
// 结算/选曲家族在游玩首帧之后由 JS 分片驱动 wasm 热更新（loadSkinElement：
// 解码→槽位原地替换→热上传），每元素让出主线程防长冻结；家族完成置 store
// 标志（resultsReady/selectReady）供渲染缓冲门消费。stable 同构：换肤只预
// 载最小集，其余在"需要的场景构造时"才解码。

const deferredState = { generation: 0, selectReady: Promise.resolve() };

// 世代令牌：任何会话重建都递增 generation——在飞的分批
// 循环发现世代或会话失配即自行终止，不把旧皮肤字节热写进新会话。
function resetDeferred() {
  deferredState.generation += 1;
  deferredState.selectReady = Promise.resolve();
  eng.sceneHintShown = false; // 场景缺席提示每会话一次
  store.set({ resultsReady: false, selectReady: false });
}

function kickDeferredLoad(data) {
  resetDeferred();
  const deferred = data?.deferred ?? {};
  const generation = deferredState.generation;
  const session = preview;
  const load = async (family) => {
    for (const [name, bytes] of Object.entries(deferred[family] ?? {})) {
      if (deferredState.generation !== generation || preview !== session) return;
      const ok = session.loadSkinElement(name, b64ToBytes(bytes));
      if (!ok) console.warn(`deferred: ${name} failed to load`);
      await new Promise((r) => setTimeout(r, 0));
    }
    if (deferredState.generation !== generation || preview !== session) return;
    store.set(family === 'results' ? { resultsReady: true } : { selectReady: true });
    renderNow(store.get().nowMs);
  };
  deferredState.selectReady = load('select');
  void deferredState.selectReady.then(() => load('results'));
}

let bufferEl = null;
function bufferGate(show) {
  if (show && eng.perf.lastEnd !== null) resetPerf();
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

// --- transport -------------------------------------------------------------------

function tick(ms) {
  const s = store.get();
  if (!s.playing) return;
  // store.set mutates `s` in place: keep the previous frame's time.
  const prevMs = s.nowMs;
  // 成片时间轴：nowMs ∈ [playStart − SELECT_MS, duration + RESULTS_MS]。
  // The intro follows its audition clock when audible, then the wall clock.
  if (sceneOf(s.nowMs, s.durationMs, s.playStartMs) === 'select') {
    const wall = ms - (eng.lastWallMs ?? ms);
    eng.lastWallMs = ms;
    const next = eng.srcClock?.intro ? clockIntroMs(eng.srcClock) : s.nowMs + wall * s.rate;
    if (next >= s.playStartMs) {
      stopSource();
      if (s.audioReady) startGameplaySource(next, s.rate);
      eng.lastWallMs = ms;
    }
    store.set({ nowMs: next });
  } else if (s.audioReady && eng.srcClock) {
    store.set({ nowMs: clockChartMs() });
  } else {
    const wall = ms - (eng.lastWallMs ?? ms);
    eng.lastWallMs = ms;
    store.set({ nowMs: s.nowMs + wall * s.rate });
  }
  let now = store.get().nowMs;
  const plan = s.skipPlan;
  const landing = skipLandingMs(prevMs, now, plan);
  if (landing !== null) {
    // 前奏跳过：从落点续播（判定与超出量见 skipLandingMs）。
    now = landing;
    stopSource();
    if (s.audioReady) startGameplaySource(now, s.rate);
    store.set({ nowMs: now });
  }
  scheduleGameplay(now);
  while (eng.openingQueue.length && eng.openingQueue[0].timeMs <= now) {
    const { timeMs, buffer, gain, rate } = eng.openingQueue.shift();
    const late = playedMs(now, plan) - playedMs(timeMs, plan);
    const source = playOneShot(buffer, late * (rate ?? 1) / (1000 * s.rate), gain ?? 1, rate ?? 1);
    if (source) eng.openingSources.push(source);
  }
  // 跨入结算段：歌声继续，音量渐降由
  // scheduleSongGain 按音频时钟排好，段末停机硬切。applause
  // 为电平触发 + 单飞：进段后时刻一到位即发起加载，窗口内不重复挂
  // 回调——每 tick 都挂 .then 时，resolve 一到 N 层会同时起播、相干叠
  // 加 +20log10(N) dB（多份掌声同时响）；回调内重查全部门卫，
  // 失格不置位（回拖重进自然重响）。
  if (sceneOf(now, s.durationMs, s.playStartMs) === 'results' && !s.loop && !eng.resultsEntered && !LAZER_RESULTS) {
    eng.resultsEntered = true;
    void loadApplause(s.skinStack);
  }
  if (
    s.playing && !s.loop && !eng.applausePlayed && !LAZER_RESULTS &&
    now >= s.durationMs + APPLAUSE_AT_MS && !eng.applausePending
  ) {
    const token = showToken;
    eng.applausePending = loadApplause(s.skinStack).then((buffer) => {
      eng.applausePending = null;
      // 皮肤无掌声文件：置位免重试（可选元素，静默降级）。
      if (!buffer) {
        eng.applausePlayed = true;
        return;
      }
      // 失格回退（不置位 = 重进结算自然重响）。
      if (eng.applausePlayed) return;
      if (token !== showToken) return;
      const cs = store.get();
      if (!cs.playing) return;
      if (cs.nowMs < cs.durationMs + APPLAUSE_AT_MS) return;
      eng.applausePlayed = true;
      // offset 在起播时刻按当前播放头算：慢加载/暂停
      // 恢复都从掌声对应进度起（结算段中段恢复 = 原位继续）。
      const offsetMs = cs.nowMs - (cs.durationMs + APPLAUSE_AT_MS);
      eng.applauseSrc = playOneShot(buffer, Math.max(0, offsetMs) / (1000 * cs.rate));
    });
  }
  if (s.loop && sceneOf(now, s.durationMs, s.playStartMs) === 'results') {
    // Loop：不进结算，回卷重看。
    stopPlayback();
    seekTo(s.playStartMs);
    void resumeWhenIdle();
    return;
  }
  // 段末：冻结停机（重看由用户触发）。
  if (now >= s.durationMs + RESULTS_MS) {
    stopPlayback();
    seekTo(s.durationMs + RESULTS_MS);
    return;
  }
  // Only rAF playback frames contribute to cadence, never one-off repaints.
  const pending = renderNow(now, true);
  if (!pending) {
    eng.rafId = requestAnimationFrame(tick);
  } else {
    // A stop/restart owns a different rAF. Never revive the old loop.
    const id = eng.rafId;
    pending.then(() => {
      if (eng.rafId === id && s.playing) eng.rafId = requestAnimationFrame(tick);
    });
  }
}

// --- 场景段共享 -------------------------------------------------------

// 段常量（SELECT_MS/RESULTS_MS/APPLAUSE_AT_MS）单一来源 = core/segments.js
// （wasm 侧对应常量的同步契约见其文件头）。

const loadCachedSound = createSoundCache();
let showToken = 0;

function decodeSound({ b64 }) {
  return b64 ? ensureAudioContext().decodeAudioData(b64ToBytes(b64).buffer) : null;
}

// `skinNames`: the skin stack, top first; the highest skin with the file wins.
function loadSkinSound(sample, skinNames) {
  const { osuPath } = store.get();
  const key = JSON.stringify([osuPath, skinNames, sample]);
  return loadCachedSound(key, async () => {
    if (!osuPath) return null;
    const res = unwrap(await invoke('skin_sound_read', {
      osuPath,
      skinNames,
      names: ['wav', 'mp3', 'ogg'].map((ext) => `${sample}.${ext}`),
    }));
    return decodeSound(res);
  });
}

// A lazer UI sample (lazer's own resources, not a skin sound).
function loadLazerSound(sample) {
  const key = JSON.stringify(['lazer', sample]);
  return loadCachedSound(key, async () => {
    const res = unwrap(await invoke('lazer_sample_read', { name: sample }));
    return decodeSound(res);
  });
}

// lazer 模式的游玩音效（打击音、NC 节拍）：会话算出 cue 表（与导出
// 同一份），场景就绪时解码音效文件；播放中按音频时钟提前排程
// （start(when) 采样级对齐），停止或拖动时全部撤掉。
const GAMEPLAY_LOOKAHEAD_MS = 200;

function decodeGameplaySounds(spec) {
  const files = spec.files || {};
  const buffers = new Map();
  for (const name of spec.sounds?.files ?? []) {
    if (!files[name]) continue;
    const bytes = b64ToBytes(files[name]);
    buffers.set(name, ensureAudioContext().decodeAudioData(bytes.buffer).catch(() => null));
  }
  return buffers;
}

// One session/scene only. Both WASM calls can judge the whole replay, and
// uiAudio can advance the live judge to the results screen. Cache only the
// original tables: neither AudioBuffers nor the consumable playback queues.
function cueTables(s) {
  const key = JSON.stringify([s.renderMode, s.scoreMode, s.rate, s.playStartMs]);
  if (eng.cueTables?.key !== key) eng.cueTables = { key };
  const tables = eng.cueTables;
  // Nightcore beats depend on the play window and the cut in both modes.
  const beats = JSON.stringify([s.durationMs, s.skipPlan?.clickMs, s.skipPlan?.landMs]);
  if (tables.beats !== beats) {
    tables.gameplay = JSON.parse(preview.gameplayAudio());
    tables.beats = beats;
  }
  if (s.renderMode === 'lazer' && (!tables.ui || tables.actions !== s.lazerIntroActions || tables.aspect !== s.aspectRatio)) {
    tables.ui = JSON.parse(preview.uiAudio());
    tables.actions = s.lazerIntroActions;
    tables.aspect = s.aspectRatio;
  }
  return tables;
}

async function loadPlaybackCues(s) {
  // Read all WASM data before awaiting any sound. A different session may
  // own the preview by the time a slow file finishes loading.
  const { gameplay, ui = [] } = cueTables(s);
  const { rate, skinStack, renderMode } = s;
  const names = gameplay.cues?.length || ui.length ? gameplay.sounds ?? [] : [];
  const token = eng.cueToken;
  const [opening, buffers] = await Promise.all([
    loadOpeningCues(s, token),
    // UI and gameplay use the same file indices. Missing files keep a slot.
    Promise.all(names.map(name => renderMode === 'lazer'
      ? eng.gameplayBuffers.get(name) ?? null : loadSkinSound(name, skinStack))),
  ]);
  if (token !== eng.cueToken) return null;
  for (const cue of ui) {
    opening.push({ timeMs: cue.time, buffer: buffers[cue.sound], gain: cue.gain, rate: cue.rate ?? 1 });
  }
  const queue = [];
  for (const cue of gameplay.cues ?? []) {
    const buffer = buffers[cue.sound];
    if (buffer && cue.time + buffer.duration * 1000 * rate > s.nowMs) queue.push({ ...cue, buffer });
  }
  return {
    gameplay: queue,
    opening: opening
      .filter(cue => cue.buffer && cue.timeMs + cue.buffer.duration * 1000 * rate / (cue.rate ?? 1) > s.nowMs)
      .sort((a, b) => a.timeMs - b.timeMs),
  };
}

async function refreshPlaybackCues() {
  clearPlaybackCues();
  const s = store.get();
  if (!s.playing) return;
  const token = eng.cueToken;
  try {
    const cues = await loadPlaybackCues(s);
    if (token !== eng.cueToken || !s.playing) return;
    eng.openingQueue = cues.opening;
    eng.gameplayQueue = cues.gameplay;
  } catch (e) {
    if (token === eng.cueToken) store.setStatus(errorMessage(e));
  }
}

function resetSceneAudio() {
  clearPlaybackCues();
  eng.cueTables = null;
  eng.gameplayBuffers.clear();
}

function clearPlaybackCues() {
  ++eng.cueToken;
  for (const source of eng.openingSources) {
    try { source.stop(); } catch { /* already stopped */ }
  }
  eng.openingSources = [];
  eng.openingQueue = [];
  for (const source of eng.gameplaySources) {
    try { source.stop(); } catch { /* already stopped */ }
  }
  eng.gameplaySources.clear();
  eng.gameplayQueue = [];
  eng.gameplayNext = 0;
}

// Queue the cues due within the look-ahead on the song's clock; cues in
// the skipped intro are never reached.
function scheduleGameplay(nowMs) {
  const clock = eng.srcClock;
  const queue = eng.gameplayQueue;
  if (!clock || clock.intro || !queue.length) return;
  const ctx = eng.audioCtx;
  const chart0Ms = clock.song0Ms + clock.musicStartMs;
  const horizon = nowMs + GAMEPLAY_LOOKAHEAD_MS * clock.rate;
  const plan = store.get().skipPlan;
  while (eng.gameplayNext < queue.length && queue[eng.gameplayNext].time <= horizon) {
    const cue = queue[eng.gameplayNext++];
    if (plan?.clickMs != null && cue.time > plan.clickMs && cue.time < plan.landMs) continue;
    const at = clock.ctxT0 + (cue.time - chart0Ms) / (clock.rate * 1000);
    const late = Math.max(0, ctx.currentTime - at);
    if (late >= cue.buffer.duration) continue;
    const source = playGameplayCue(cue, Math.max(at, ctx.currentTime), late);
    eng.gameplaySources.add(source);
    source.onended = () => eng.gameplaySources.delete(source);
  }
}

// One cue: per-channel gain (lazer's balance), into the master volume.
function playGameplayCue(cue, when, offset) {
  const ctx = eng.audioCtx;
  const source = ctx.createBufferSource();
  source.buffer = cue.buffer;
  const [l, r] = cue.gain;
  const left = ctx.createGain();
  const right = ctx.createGain();
  left.gain.value = l;
  right.gain.value = r;
  const merger = ctx.createChannelMerger(2);
  if (cue.buffer.numberOfChannels > 1) {
    const split = ctx.createChannelSplitter(2);
    source.connect(split);
    split.connect(left, 0);
    split.connect(right, 1);
  } else {
    source.connect(left);
    source.connect(right);
  }
  left.connect(merger, 0, 0);
  right.connect(merger, 0, 1);
  merger.connect(getMasterGain());
  source.start(when, offset);
  return source;
}

function loadApplause(skinNames) {
  return loadSkinSound('applause', skinNames);
}

async function loadOpeningCues({ rate, nowMs, skinStack }, token) {
  const cues = JSON.parse(preview.openingCues(true))
    .filter(({ timeMs }) => timeMs + 10000 * rate > nowMs);
  const load = (name) => loadSkinSound(name, skinStack);
  // lazer's UI samples play at its effect volume relative to the music.
  const effectGain = preview.lazerEffectGain();
  const numbered = cues.some(({ fallbackCount }) => fallbackCount) && await load('count3s');
  if (token !== eng.cueToken) return [];
  return Promise.all(cues.map(async (cue) => ({
    ...cue,
    gain: cue.lazer ? effectGain : 1,
    buffer: await (cue.lazer ? loadLazerSound(cue.sample) : load(cue.fallbackCount && !numbered ? 'count' : cue.sample)),
  })));
}

function stopApplause() {
  if (eng.applauseSrc) {
    try { eng.applauseSrc.stop(); } catch (e) { /* already stopped */ }
    eng.applauseSrc = null;
  }
}

/// 退出结算段状态（停掌声 + 复位一次性跨入标志）。scrub/新会话回谱面段、
/// 重看时调用；是否曾在场景由 nowMs 位置派生，不单独存状态。
function exitResults() {
  showToken += 1;
  stopApplause();
  eng.resultsEntered = false;
  eng.applausePlayed = false;
  eng.applausePending = null;
}

// Resumes a playback that was stopped only to move or rebase it (offsets,
// skip, seek, scrub, loop): at once when no session rebuild holds the gate,
// otherwise once it is released (a skin rebuild in lazer mode holds it until
// the scene is in). Dropped when playback is stopped again, a scrub takes it
// over, or another session comes in meanwhile.
let resumeToken = null;
async function resumeWhenIdle() {
  const token = {};
  resumeToken = token;
  while (sessionRebuildActive()) {
    await waitSessionIdle();
    if (resumeToken !== token) return;
  }
  resumeToken = null;
  await startPlayback();
}

async function startPlayback() {
  let s = store.get();
  if (!s.open || s.playing || eng.playRequest || sessionRebuildActive()) return;
  const request = {};
  eng.playRequest = request;
  try {
    stopApplause();
    eng.resultsEntered = false;
    eng.applausePlayed = false;
    eng.applausePending = null;
    // Only the frozen end of the timeline restarts at song select.
    if (s.nowMs >= s.durationMs + RESULTS_MS) {
      store.set({ nowMs: s.playStartMs - SELECT_MS });
    }
    if (s.audioPath && !s.audioReady) await loadAudio(request);
    if (eng.playRequest !== request) return;
    s = store.get();
    if (s.pipeline === 'gpu' && s.nowMs < s.playStartMs + SELECT_EXIT_MS * s.rate) {
      await deferredState.selectReady;
      if (eng.playRequest !== request) return;
    }
    // An in-flight start must pick up a replacement scene or score mode.
    // A stop or a different session cancels the request outright.
    let token, cues;
    do {
      if (s.renderMode === 'lazer') await lazerSceneReady();
      if (eng.playRequest !== request) return;
      token = eng.cueToken;
      cues = await loadPlaybackCues(s);
      if (eng.playRequest !== request) return;
      if (eng.audioCtx?.state === 'suspended') await eng.audioCtx.resume();
      if (eng.playRequest !== request) return;
    } while (token !== eng.cueToken);

    s = store.get();
    // 游玩段与结算段都放歌（结算段续播）；歌已放完则只走墙钟。
    if (s.audioReady) {
      if (sceneOf(s.nowMs, s.durationMs, s.playStartMs) === 'select') {
        startAudition(s);
      } else {
        startGameplaySource(s.nowMs, s.rate);
      }
    }
    eng.openingQueue = cues.opening;
    eng.gameplayQueue = cues.gameplay;
    eng.gameplayNext = 0;
    eng.lastWallMs = null;
    store.set({ playing: true });
    eng.rafId = requestAnimationFrame(tick);
  } catch (e) {
    if (eng.playRequest === request) {
      stopPlayback();
      store.setStatus(errorMessage(e));
    }
  } finally {
    if (eng.playRequest === request) eng.playRequest = null;
  }
}

function startAudition(s) {
  const songMs = eng.song.duration * 1000;
  const lazerRate = preview?.hasLazerSelect() ? s.rate : undefined;
  const plan = JSON.parse(wasmMod.auditionPlan(s.previewTimeMs, songMs, SELECT_MS / s.rate, lazerRate));
  const elapsedMs = Math.max(0, (s.nowMs - s.playStartMs + SELECT_MS) / s.rate);
  if (elapsedMs >= plan.endMs) return;
  const length = songMs - plan.sourceMs;
  if (length <= 0) return;
  const progress = elapsedMs * plan.rate;
  const position = plan.sourceMs + (plan.lazer ? progress % length : progress);
  startSource(position, {
    plan, elapsedMs, timelineMs: s.nowMs, replayRate: s.rate,
  });
}

function startGameplaySource(nowMs, rate) {
  const startMs = musicStartMs(rate);
  const sourceMs = nowMs - startMs;
  if (sourceMs < eng.song.duration * 1000) startSource(sourceMs, null, rate, startMs);
}

function startSource(sourceMs, intro, replayRate = store.get().rate, startMs = 0) {
  const { node, sourceRate, frames } = eng.song;
  const source = Math.min(frames, Math.max(0, Math.round(sourceMs * sourceRate / 1000)));
  const prerollFrom = sourceMs < 0 ? sourceMs : null;
  const delay = Math.max(0.03, -(prerollFrom ?? 0) / (1000 * replayRate));
  const frame = Math.ceil((eng.audioCtx.currentTime + delay) * eng.audioCtx.sampleRate);
  const id = ++eng.sourceId;
  const rate = intro?.plan.rate ?? replayRate;
  // The part of the rate played by resampling (lazer's "adjust pitch", NC/DC).
  const frequency = intro && !intro.plan.lazer ? 1 : (preview?.musicFrequency() ?? 1);
  const song0Ms = source * 1000 / sourceRate;
  if (intro) intro.sourceMs = song0Ms;
  eng.srcClock = {
    id, ctxT0: frame / eng.audioCtx.sampleRate, song0Ms, rate, intro, prerollFrom, musicStartMs: startMs,
  };
  scheduleSongGain();
  const loopSource = intro?.plan.lazer ? Math.round(intro.plan.sourceMs * sourceRate / 1000) : null;
  node.port.postMessage({ type: 'start', id, frame, source, rate, frequency, loopSource });
}

function songMessage(song, data) {
  if (eng.song !== song || data.id !== eng.srcClock?.id) return;
  if (data.type === 'anchor') {
    const { intro } = eng.srcClock;
    eng.srcClock = {
      id: data.id, ctxT0: data.frame / eng.audioCtx.sampleRate,
      song0Ms: data.source * 1000 / song.sourceRate, rate: data.rate, intro,
      musicStartMs: intro ? 0 : musicStartMs(data.rate),
    };
    scheduleSongGain();
    if (!intro) {
      cancelLazerFrame();
      preview?.setScrollPlaybackRate(data.rate);
    }
  } else if (data.type === 'ended') {
    const s = store.get();
    if (!s.playing) return;
    if (eng.srcClock.intro) {
      const { intro } = eng.srcClock;
      const elapsed = (data.source * 1000 / song.sourceRate - intro.sourceMs) / intro.plan.rate;
      const end = intro.timelineMs + Math.max(0, elapsed) * intro.replayRate;
      // Stay just inside select so the next tick starts gameplay's source.
      store.set({ nowMs: Math.min(end, s.playStartMs - 0.01) });
      stopSource();
      return;
    }
    if (s.loop) {
      stopPlayback();
      seekTo(s.playStartMs);
      void resumeWhenIdle();
      return;
    }
    // 歌放完（游玩段或结算段续播中）：停在歌尾，墙钟接着走。
    store.set({ nowMs: data.source * 1000 / song.sourceRate + eng.srcClock.musicStartMs });
    stopSource();
  }
}

function stopSource() {
  if (eng.srcClock && eng.song) {
    eng.song.node.port.postMessage({ type: 'stop', id: eng.srcClock.id });
    cancelLazerFrame();
    preview?.setScrollPlaybackRate(store.get().rate);
  }
  eng.srcClock = null;
  eng.lastWallMs = null;
  eng.lastRequestedContentMs = null;
}

function stopPlayback() {
  eng.playRequest = null;
  resumeToken = null;
  const s = store.get();
  let nowMs = s.nowMs;
  if (s.audioReady && eng.srcClock) {
    // Freeze at the current position (honest sample clock) for scrub/resume;
    // the song also plays through the results segment.
    nowMs = eng.srcClock.intro
      ? Math.min(clockIntroMs(eng.srcClock), s.playStartMs)
      : Math.min(clockChartMs(), s.durationMs + RESULTS_MS);
  }
  stopSource();
  stopApplause();
  clearPlaybackCues();
  if (eng.rafId !== null) cancelAnimationFrame(eng.rafId);
  eng.rafId = null;
  store.set({ playing: false, nowMs });
  resetPerf();
}

// Volume/mute lives on a GainNode in the audio GRAPH ONLY — a pure physics
// change to the signal, not to time: AudioContext.currentTime (the position
// clock behind clockSourceMs) is unaffected by gain, so the servo loop
// (renderNow's latencyMs tracking) and the scrub semantics are untouched.
function getMasterGain() {
  if (!eng.masterGain) {
    eng.masterGain = eng.audioCtx.createGain();
    eng.masterGain.connect(eng.audioCtx.destination);
    applyVolume(); // pick up the store's volume/muted at graph build time
  }
  return eng.masterGain;
}

function applyVolume() {
  const s = store.get();
  if (eng.masterGain) eng.masterGain.gain.value = s.muted ? 0 : s.volume;
}

// 结算段歌声续播：进结算段后 300 时间轴毫秒内线性
// 降到 0.7，此后保持；结算段末随停机硬切。须与导出音轨一致
// （export/soundtrack.rs RESULTS_MUSIC_GAIN / RESULTS_DUCK_MS）。
const RESULTS_MUSIC_GAIN = 0.7;
const RESULTS_DUCK_MS = 300;

// Song-only gain (src → songGain → masterGain): the results duck must not
// touch the applause, which rides the master gain directly. lazer's
// PlayerLoader filters the track: songGain → low-pass → high-pass,
// transparent outside it (low-pass at Nyquist, high-pass at 0 Hz).
function getSongGain() {
  if (!eng.songGain) {
    const ctx = eng.audioCtx;
    eng.songGain = ctx.createGain();
    eng.loaderLow = ctx.createBiquadFilter();
    eng.loaderHigh = ctx.createBiquadFilter();
    eng.loaderLow.type = 'lowpass';
    eng.loaderHigh.type = 'highpass';
    // BASS_FX fQ = 0.7 (linear); WebAudio takes these filters' Q in dB.
    for (const filter of [eng.loaderLow, eng.loaderHigh]) filter.Q.value = 20 * Math.log10(0.7);
    eng.songGain.connect(eng.loaderLow);
    eng.loaderLow.connect(eng.loaderHigh);
    eng.loaderHigh.connect(getMasterGain());
    resetLoaderFilters();
  }
  return eng.songGain;
}

function resetLoaderFilters() {
  if (!eng.loaderLow) return;
  const nyquist = eng.audioCtx.sampleRate / 2;
  eng.loaderLow.frequency.cancelScheduledValues(0);
  eng.loaderHigh.frequency.cancelScheduledValues(0);
  eng.loaderLow.frequency.setValueAtTime(nyquist, eng.audioCtx.currentTime);
  eng.loaderHigh.frequency.setValueAtTime(0, eng.audioCtx.currentTime);
}

// The loader's cutoffs (wasm loaderFilterCutoffs, 0 = detached) laid onto
// the audio clock from the audition's elapsed ms.
function scheduleLoaderFilters(clock) {
  resetLoaderFilters();
  const { plan, elapsedMs } = clock.intro;
  if (!eng.loaderLow || plan.loaderMs == null || !wasmMod?.loaderFilterCutoffs) return;
  const ctx = eng.audioCtx;
  const now = ctx.currentTime;
  const elapsed = elapsedMs + Math.max(0, now - clock.ctxT0) * 1000;
  const from = Math.max(elapsed, plan.loaderMs);
  const end = plan.loaderMs + 1250;
  const steps = 160;
  const nyquist = ctx.sampleRate / 2;
  const low = new Float32Array(steps + 1);
  const high = new Float32Array(steps + 1);
  for (let i = 0; i <= steps; i++) {
    const at = from + (Math.max(from, end) - from) * i / steps;
    const [lp, hp] = wasmMod.loaderFilterCutoffs(at - plan.loaderMs);
    low[i] = lp > 0 ? Math.min(lp, nyquist) : nyquist;
    high[i] = hp;
  }
  const start = Math.max(now, clock.ctxT0 + (from - elapsedMs) / 1000);
  const span = (Math.max(from, end) - from) / 1000;
  eng.loaderLow.frequency.cancelScheduledValues(0);
  eng.loaderHigh.frequency.cancelScheduledValues(0);
  if (span <= 0) {
    eng.loaderLow.frequency.setValueAtTime(low[steps], now);
    eng.loaderHigh.frequency.setValueAtTime(high[steps], now);
    return;
  }
  eng.loaderLow.frequency.setValueAtTime(nyquist, now);
  eng.loaderHigh.frequency.setValueAtTime(0, now);
  eng.loaderLow.frequency.setValueCurveAtTime(low, start, span);
  eng.loaderHigh.frequency.setValueCurveAtTime(high, start, span);
}

// Lay the duck onto the audio clock from the current source anchor, so it
// lands on the sample where the song crosses into the results segment
// (not on the next animation frame). Re-run on every (re)anchor.
function scheduleSongGain() {
  const clock = eng.srcClock;
  if (!clock || !eng.songGain) return;
  const gain = eng.songGain.gain;
  if (clock.intro) {
    scheduleLoaderFilters(clock);
    const { plan, elapsedMs } = clock.intro;
    const at = (ms) => clock.ctxT0 + (ms - elapsedMs) / 1000;
    const now = eng.audioCtx.currentTime;
    const elapsed = elapsedMs + Math.max(0, now - clock.ctxT0) * 1000;
    if (plan.lazer) {
      gain.cancelScheduledValues(0);
      if (elapsed >= plan.fadeInMs) {
        gain.setValueAtTime(1, now);
      } else {
        const curve = Float32Array.from({ length: 81 }, (_, i) => {
          const into = (elapsed + (plan.fadeInMs - elapsed) * i / 80) / plan.fadeInMs;
          return 1 - (1 - into) ** 5;
        });
        const start = Math.max(now, clock.ctxT0);
        if (start > now) gain.setValueAtTime(curve[0], now);
        gain.setValueCurveAtTime(curve, start, (plan.fadeInMs - elapsed) / 1000);
      }
      return;
    }
    const rise = Math.min(1, elapsed / plan.fadeInMs);
    const fall = Math.min(1, Math.max(0, (plan.endMs - elapsed) / (plan.endMs - plan.fadeOutAtMs)));
    gain.cancelScheduledValues(0);
    gain.setValueAtTime(Math.min(rise, fall), now);
    if (elapsed < plan.fadeInMs) gain.linearRampToValueAtTime(1, at(plan.fadeInMs));
    if (elapsed < plan.fadeOutAtMs) gain.setValueAtTime(1, at(plan.fadeOutAtMs));
    if (elapsed < plan.endMs) gain.linearRampToValueAtTime(0, at(plan.endMs));
    return;
  }
  resetLoaderFilters();
  const { durationMs } = store.get();
  // lazer 的结算页不动音乐。
  if (LAZER_RESULTS) {
    gain.cancelScheduledValues(0);
    gain.setValueAtTime(1, eng.audioCtx.currentTime);
    return;
  }
  const duckEnd = durationMs + RESULTS_DUCK_MS;
  const chart0Ms = clock.song0Ms + clock.musicStartMs;
  const ctxAt = (ms) => clock.ctxT0 + (ms - chart0Ms) / (clock.rate * 1000);
  const into = Math.min(1, Math.max(0, (chart0Ms - durationMs) / RESULTS_DUCK_MS));
  gain.cancelScheduledValues(0);
  gain.setValueAtTime(1 - (1 - RESULTS_MUSIC_GAIN) * into, eng.audioCtx.currentTime);
  if (chart0Ms < duckEnd) {
    if (chart0Ms < durationMs) gain.setValueAtTime(1, ctxAt(durationMs));
    gain.linearRampToValueAtTime(RESULTS_MUSIC_GAIN, ctxAt(duckEnd));
  }
}

// Shared AudioContext for UI one-shots (results applause) — they ride the
// song's master gain, so the volume slider and mute apply uniformly.
function ensureAudioContext() {
  if (!eng.audioCtx) eng.audioCtx = new AudioContext();
  return eng.audioCtx;
}

// 结算掌声衰减：皮肤 applause 文件母带电平普遍贴 0dBFS，且结算段歌声已降
// 到 0.7（掩蔽有限），原样播放感知响度远超游玩音乐——固定 0.5×（主音量滑条仍
// 生效；stable 靠歌尾垫着掩蔽，此处以衰减补平衡）。
const APPLAUSE_GAIN = 0.5;

// volume：一个数（两声道同值）或 [左, 右]（lazer 的声像）；rate：播放频率。
function playOneShot(buffer, offsetSec = 0, volume = APPLAUSE_GAIN, rate = 1) {
  // offset 越过 buffer 末尾：无可播内容，静默跳过（null = 调用方无须停源）。
  if (offsetSec >= buffer.duration) return null;
  const audioCtx = ensureAudioContext();
  if (audioCtx.state === 'suspended') void audioCtx.resume();
  const src = audioCtx.createBufferSource();
  src.buffer = buffer;
  src.playbackRate.value = rate;
  if (Array.isArray(volume)) {
    const [l, r] = volume;
    const left = audioCtx.createGain();
    const right = audioCtx.createGain();
    left.gain.value = l;
    right.gain.value = r;
    const merger = audioCtx.createChannelMerger(2);
    if (buffer.numberOfChannels > 1) {
      const split = audioCtx.createChannelSplitter(2);
      src.connect(split);
      split.connect(left, 0);
      split.connect(right, 1);
    } else {
      src.connect(left);
      src.connect(right);
    }
    left.connect(merger, 0, 0);
    right.connect(merger, 0, 1);
    merger.connect(getMasterGain());
  } else {
    const gain = audioCtx.createGain();
    gain.gain.value = volume;
    src.connect(gain);
    gain.connect(getMasterGain());
  }
  src.start(0, offsetSec);
  return src;
}

function seekTo(ms) {
  const { durationMs, playStartMs, skipPlan } = store.get();
  // 前奏跳过剪掉的那段（含点击时刻本身）在成片里不存在：落进去就吸到落点。
  let clamped = clampToTimeline(ms, durationMs, playStartMs);
  if (skipPlan?.clickMs != null && clamped >= skipPlan.clickMs && clamped < skipPlan.landMs) {
    clamped = skipPlan.landMs;
  }
  // 回到谱面段 = 离开结算段（掌声停、跨入标志复位，再拖回会重新触发）。
  if (sceneOf(clamped, durationMs, playStartMs) !== 'results' && eng.resultsEntered) {
    exitResults();
  }
  store.set({ nowMs: clamped });
  renderNow(clamped);
}

// Relative seek (dock ±5s buttons, arrow keys, Home/End). Reuses the scrub
// contract verbatim: pause the audio ONCE here (freezing at the sampled
// clock position), move, restart — a stop/start per keypress races the
// audio clock and the notes visibly bounce against it.
function nudge(deltaMs) {
  const s = store.get();
  if (!s.open || s.scrubbing) return;
  const wasPlaying = s.playing;
  if (wasPlaying) stopPlayback();
  // 成片全域（含两场景段）——与 seekTo/阶段条同一钳制。
  // 按剪后时间挪（前奏跳过剪掉的那段不占时长，后退能越过它）。
  const played = playedMs(store.get().nowMs, s.skipPlan) + deltaMs;
  seekTo(chartAtPlayed(played, s.skipPlan));
  if (wasPlaying) void resumeWhenIdle();
}

// Scrub semantics: pause the audio ONCE at drag start,
// render through the drag without thumb write-back (the finger owns it),
// restart audio on release. Per-input stop/restart races the audio clock
// and makes the notes bounce.
function scrubStart() {
  const s = store.get();
  const running = s.playing || eng.playRequest !== null;
  // A resume still waiting for the session gate counts as playing: the
  // drag takes it over, and its release decides whether to resume.
  eng.scrubWasPlaying = running || resumeToken !== null;
  resumeToken = null;
  store.set({ scrubbing: true });
  if (running) stopPlayback();
}

function scrubMove(value) {
  const ms = Number(value);
  // 拖回谱面段 = 离开结算段（与 seekTo 同一复位语义）。
  const { durationMs, playStartMs } = store.get();
  if (sceneOf(ms, durationMs, playStartMs) !== 'results' && eng.resultsEntered) {
    exitResults();
  }
  store.set({ nowMs: ms });
  renderNow(ms);
}

function scrubEnd(value, resume = true) {
  if (!store.get().scrubbing) return;
  store.set({ scrubbing: false });
  seekTo(Number(value));
  // `resume=false`: the drag ended OUTSIDE the chart segment (stage bar's
  // 结算/选曲 段) — the flow owns what happens next (terminal stop), so the
  // "resume what was playing" contract must NOT fire.
  if (resume && eng.scrubWasPlaying) void resumeWhenIdle();
}

function disposeSong(song) {
  song.node.onprocessorerror = null;
  song.node.port.onmessage = null;
  song.node.port.postMessage({ type: 'dispose' });
  song.node.disconnect();
}

function audioError(error) {
  store.setStatus(window.I18N.t('error.songAudio', { detail: String(error?.message ?? error) }));
}

// Once the song length is known the session caps the play window's tail at
// the audio's end and learns where the song-select audition starts (a rebuilt session reuses the decoded song, so the
// already-loaded path applies it too).
function applySongLength() {
  if (!preview || !eng.song) return;
  const durationMs = preview.setSongMs(eng.song.duration * 1000 + musicStartMs(store.get().rate));
  if (durationMs !== store.get().durationMs) store.set({ durationMs });
  // The leaderboard rows pulse on the beat of the audition's start point.
  const s = store.get();
  const plan = JSON.parse(wasmMod.auditionPlan(s.previewTimeMs, eng.song.duration * 1000, SELECT_MS / s.rate));
  preview.setAuditionMs(plan.sourceMs);
}

async function loadAudio(request) {
  const { audioPath } = store.get();
  if (!audioPath) return;
  if (eng.song?.path === audioPath) {
    applySongLength();
    store.set({ audioReady: true });
    return;
  }
  let song;
  try {
    await ensureWasm();
    if (eng.playRequest !== request) return;
    const ctx = ensureAudioContext();
    if (!eng.workletModule) {
      eng.workletModule = ctx.audioWorklet
        .addModule(new URL('./tempo-worklet.js', import.meta.url))
        .catch(error => {
          eng.workletModule = null;
          throw error;
        });
    }
    const response = await fetch(convertFileSrc(audioPath));
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const bytes = await response.arrayBuffer();
    await eng.workletModule;
    if (eng.playRequest !== request) return;
    if (ctx.state === 'suspended') await ctx.resume();
    if (eng.playRequest !== request) return;
    const node = new AudioWorkletNode(ctx, 'song-tempo', {
      numberOfInputs: 0, numberOfOutputs: 1, outputChannelCount: [2],
      processorOptions: { module: compiledWasm },
    });
    song = { path: audioPath, node };
    const metadata = new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('AudioWorklet timed out')), 15000);
      node.port.onmessage = ({ data }) => {
        clearTimeout(timer);
        if (data.type === 'ready') resolve(data);
        else reject(new Error(data.detail));
      };
      node.onprocessorerror = () => {
        clearTimeout(timer);
        reject(new Error('AudioWorklet initialization failed'));
      };
    });
    node.connect(getSongGain());
    node.port.postMessage({ type: 'load', bytes }, [bytes]);
    const { sourceRate, frames } = await metadata;
    if (eng.playRequest !== request) {
      disposeSong(song);
      return;
    }
    Object.assign(song, { sourceRate, frames, duration: frames / sourceRate });
    eng.song = song;
    node.port.onmessage = ({ data }) => songMessage(song, data);
    node.onprocessorerror = () => {
      if (eng.song !== song) return;
      stopSource();
      eng.song = null;
      disposeSong(song);
      store.set({ audioReady: false });
      audioError('AudioWorklet processing failed');
    };
    applySongLength();
    store.set({ audioReady: true });
  } catch (error) {
    if (song) disposeSong(song);
    if (eng.playRequest !== request) return;
    store.set({ audioReady: false });
    audioError(error);
  }
}

// --- module glue -------------------------------------------------------------------

function introActive(s) {
  return s.open && s.sessionKind === 'replay' && s.pipeline === 'gpu' && !s.drawerOpen
    && !s.exporting && !s.scrubbing && s.nowMs < s.playStartMs && !sessionRebuildActive();
}

function editIntro(command, x = 0, y = 0) {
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

export default {
  id: 'loop',
  init(ctxRef) {
    ctx = ctxRef;
    ctx.transport = {
      toggle: () => {
        if (store.get().playing) stopPlayback();
        else void startPlayback();
      },
      stop: stopPlayback,
      seekTo,
      nudge,
      render: renderNow,
      scrubStart,
      scrubMove,
      scrubEnd,
      editIntro,
    };
    ctx.audio = { applyVolume, ensureContext: ensureAudioContext, playOneShot };
    ctx.gpu = { toggle: togglePipeline, switchToGpu, reattachAfterReload };
    ctx.perf = {
      toggleHud: perfToggle,
      // Debug-tab pull (features/drawer polls at 2 Hz — store broadcasts on
      // every frame would fan out the whole registry for a HUD text).
      stats: () => ({
        ...eng.perf.stats(),
        latencyMs: eng.latencyMs,
        gpuSprites: eng.gpuSprites,
        audioReady: store.get().audioReady,
      }),
    };
    document.addEventListener?.('visibilitychange', resetPerf);
    ctx.flow = { exitResults, get SELECT_MS() { return SELECT_MS; }, get RESULTS_MS() { return RESULTS_MS; } };
    bindGpuCanvas();
    pipelineBtn.addEventListener('click', () => {
      pipelineBtn.blur(); // keep Space = play/pause (docs/dev/frontend.md §14)
      void togglePipeline();
    });
  },
  onState(s) {
    if (eng.song && eng.song.path !== s.audioPath) {
      stopSource();
      disposeSong(eng.song);
      eng.song = null;
    }
    syncCanvases(s);
    if (s.pipeline !== perfPipeline || s.renderMode !== perfRenderMode || s.scoreMode !== perfScoreMode) {
      if (s.pipeline === 'gpu' || s.renderMode !== perfRenderMode) cpuLights.dispose();
      perfPipeline = s.pipeline;
      perfRenderMode = s.renderMode;
      perfScoreMode = s.scoreMode;
      eng.gpuSprites = null;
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
  },
};
