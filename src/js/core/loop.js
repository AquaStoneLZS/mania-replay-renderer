// Preview transport and session transitions. Rendering, song playback and
// sound queues keep their own state. Store updates are synchronous, so a
// new session must be installed before publishing the associated metadata.

import store, { effectiveBgBrightness, pendingSceneAssets, playbackOffsets } from './store.js';
import { errorMessage, invoke, unwrap } from './ipc.js';
import { sessionRebuildActive, waitSessionIdle } from './session-gate.js';
import {
  SELECT_MS, SELECT_EXIT_MS, RESULTS_MS, sceneOf, clampToTimeline, playedMs, chartAtPlayed, setSelectMs,
  setResultsMs, skipLandingMs,
} from './segments.js';
import { cachedContentKeys, preview, replaceSession } from './preview-session.js';
import {
  audioCtx, srcClock, clockChartMs, clockIntroMs, applySongLength, initAudio, loadAudio,
  setSessionSong, startAudition, startGameplaySource, stopSource, syncSong,
} from './preview-audio.js';
import {
  clearPlaybackCues, cueToken, installPlaybackCues, loadPlaybackCues, refreshPlaybackCues,
  resetResults, resetSceneAudio, resultsEntered, scheduleCues, stopApplause,
} from './preview-cues.js';
import {
  cancelCpuFrame, cancelLazerFrame, editIntro, initPipeline, renderNow, resetPerf, resetPresentationClock,
  resetSessionFrames, scheduleSettingsRender, selectReady, syncPipeline,
} from './preview-pipeline.js';

export {
  cachedContentKeys, createAutoPreview, createReplayPreview, ensureWasm, getSession, loadPreviewData, warmSceneFonts,
} from './preview-session.js';
export { kickDeferredLoad, resetDeferred, setBufferBackground } from './preview-pipeline.js';

let rafId = null;
let playRequest = null;
let lastWallMs = null;
let scrubWasPlaying = false;

export function setSession(next, patch = {}, meta) {
  if (srcClock && !srcClock.intro) next.setScrollPlaybackRate(srcClock.rate);
  const old = replaceSession(next, patch.scrollOverride ?? null, patch.renderMode);
  cancelCpuFrame();
  playRequest = null;
  resumeToken = null;
  if (old !== next) {
    resetResults();
    resetSceneAudio();
    scrubWasPlaying = false;
  }
  resetSessionFrames();
  // The replaced session's wasm memory (decoded skin, CPU textures, GPU
  // upload copies) is released now instead of whenever the JS wrapper gets
  // collected. Async work that captured it (deferred skin loads, the lazer
  // scene) checks `preview === session` before every call.
  if (old && old !== next) old.free();
  // Publish the new owner, paths, timeline and scene reset together.
  if (meta) setSceneLengths(meta);
  if (old !== next) {
    store.set({
      ...patch, ...pendingSceneAssets(), scrubbing: false,
      lazerDimLevel: null, lazerSceneRevision: 0, activeLazerSkinStack: null,
    });
  }
  queueMicrotask(() => {
    if (preview !== next) return;
    void applyLazerScene();
    // A live stable skin rebuild leaves the song running. The new stack
    // is committed by the caller before this microtask.
    if (rafId !== null && store.get().renderMode === 'stable') void refreshPlaybackCues();
  });
}

// Only same-chart rebuilds can reuse the current song and offsets. A new
// open still has the previous chart's metadata when setSession runs.
export function setRebuiltSession(next, patch) {
  const s = store.get();
  const incoming = { ...s, ...patch };
  const rebase = playbackOffsets(s).localOffsetMs !== playbackOffsets(incoming).localOffsetMs;
  try {
    if (s.audioReady) setSessionSong(next, incoming);
    // In lazer mode loadLazerScene publishes the actual gameplay boundaries.
    const meta = s.renderMode === 'stable' ? next.meta() : null;
    const timing = meta ? playTimingPatch(meta) : {};
    setSession(next, { ...patch, ...timing, scrollOverride: s.scrollOverride }, meta);
    // The outgoing clock still contains the old music start. Freeze it only
    // once the replacement has succeeded, then restart with the new offset.
    if (rebase && s.playing && s.audioReady) {
      stopPlayback();
      void resumeWhenIdle();
    }
  } catch (error) {
    if (preview !== next) next.free();
    throw error;
  }
}

// The latest lazer scene request (setSession's, or a lazer skin change
// meanwhile, which supersedes it). Never rejects: loadLazerScene reports its
// own errors. Openers wait for it before ending the loading card, so
// playback never starts on a session whose lazer scene, sounds and cues are
// not in yet; a request that supersedes the awaited one is awaited too.
let sceneReady = Promise.resolve();
let supersedeScene;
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
  // IPC itself cannot be cancelled. Release existing waiters so they can
  // follow the new scene without waiting for an obsolete reply.
  supersedeScene?.();
  const superseded = new Promise(resolve => { supersedeScene = resolve; });
  const loading = loadLazerScene();
  sceneReady = Promise.race([loading, superseded]);
  return loading;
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
    const stack = s.lazerSkinStack;
    const spec = unwrap(await invoke('lazer_play_scene', {
      chartPath, tempId: s.tempId, stack, osrPath, autoRate: s.rate, cached: cachedContentKeys(),
      textureMode: s.textureMode, previewHeight: s.activePreviewHeight,
    }));
    if (generation !== lazerSceneGeneration || preview !== session || s.renderMode !== 'lazer') return;
    if (spec.select?.chrome && Number.isInteger(s.lazerClockStart)) {
      spec.select.chrome.toolbar.clock_start = s.lazerClockStart;
    }
    cancelCpuFrame();
    session.setLazerScene(JSON.stringify(spec));
    resetSceneAudio(spec);
    if (session.hasLazerSelect()) session.restoreIntro(JSON.stringify(store.get().lazerIntroActions));
    const settings = spec.settings || {};
    applyOffsets({
      lazerSceneRevision: generation,
      activeLazerSkinStack: stack,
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
    if (generation !== lazerSceneGeneration || preview !== session || s.renderMode !== 'lazer') return;
    const message = errorMessage(e);
    // A failed skin refresh keeps its previous scene. After a mode exit
    // there is no scene to fall back to, so restore the usable stable view.
    if (!s.lazerSceneRevision) {
      store.set({ renderMode: 'stable' });
      applyRenderMode();
      store.setStatus(window.I18N.t('renderMode.sceneFallback', { message }));
    } else {
      store.setStatus(message);
    }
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
  const resume = s.playing || playRequest !== null;
  if (resume) stopPlayback();
  store.set(patch);
  if (s.audioReady) {
    applySongLength();
    if (resultsEntered && s.nowMs < s.durationMs) resetResults();
    const clamped = clampToTimeline(s.nowMs, s.durationMs, s.playStartMs);
    if (clamped !== s.nowMs) store.set({ nowMs: clamped });
  }
  if (resume) void resumeWhenIdle();
  else scheduleSettingsRender();
}

// Mirrors render::STAGE_PAN_LIMIT in chart units from the centre.
export const STAGE_PAN_LIMIT = 240;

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

export function applyRenderMode() {
  const s = store.get();
  // Freeze on the old clock. The new scene can change which side of the
  // audition/gameplay boundary we are on, even at the same chart time.
  const resume = s.playing;
  if (resume) stopPlayback();
  cancelCpuFrame();
  resetResults();
  preview?.setRenderMode(s.renderMode);
  if (s.renderMode === 'stable') {
    resetSceneAudio();
    store.set({ lazerSceneRevision: 0, lazerDimLevel: null, activeLazerSkinStack: null });
  } else {
    clearPlaybackCues();
  }
  preview?.setBgBrightness(effectiveBgBrightness(s));
  if (s.audioReady) setSessionSong(preview);
  refreshPlayTiming();
  void applyLazerScene();
  if (resume && s.nowMs < s.durationMs + RESULTS_MS) void resumeWhenIdle();
  scheduleSettingsRender();
}

function setSceneLengths(meta) {
  setSelectMs(Number(meta.intro_ms));
  setResultsMs(Number(meta.outro_ms), meta.lazer_results);
}

// Follow the new play start if the cursor was at the previous one.
function playTimingPatch(meta) {
  const playStartMs = Number(meta.play_start_ms) || 0;
  const s = store.get();
  const patch = {
    playStartMs, skipPlan: JSON.parse(meta.skip_plan || 'null'), scrollSetting: Number(meta.scroll_setting),
  };
  const durationMs = Number(meta.duration_ms);
  if (Number.isFinite(durationMs) && durationMs > playStartMs) patch.durationMs = durationMs;
  if (s.nowMs === s.playStartMs) patch.nowMs = playStartMs;
  return patch;
}

function refreshPlayTiming() {
  if (!preview) return;
  const meta = preview.meta();
  const patch = playTimingPatch(meta);
  setSceneLengths(meta);
  const s = store.get();
  patch.nowMs = clampToTimeline(patch.nowMs ?? s.nowMs, patch.durationMs ?? s.durationMs, patch.playStartMs);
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

export function applySkip() {
  const s = store.get();
  if (!preview) return;
  // The opening cue queue (the skip click's sound) is built when playback
  // starts: restart in place so it follows the new jump.
  const resume = s.playing || playRequest !== null;
  if (resume) stopPlayback();
  preview.setSkipMode(s.skipMode, s.skipAtSec * 1000);
  store.set({ skipPlan: JSON.parse(preview.skipPlan()) });
  if (resume) void resumeWhenIdle();
  scheduleSettingsRender();
}

// Rescoring preserves transport position and applies on the next draw.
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
  if (!ok) store.set({ scoreMode: 'v1' });
  if (ok && changed && preview) {
    // The last judgement determines when lazer pushes its results screen.
    if (store.get().renderMode === 'lazer') refreshPlayTiming();
    void refreshPlaybackCues();
  }
  scheduleSettingsRender();
}

function repeatPlayback() {
  stopPlayback();
  seekTo(store.get().playStartMs);
  void resumeWhenIdle();
}

function tick(ms) {
  const s = store.get();
  if (!s.playing) return;
  // store.set mutates `s` in place: keep the previous frame's time.
  const prevMs = s.nowMs;
  // The intro follows its audition clock when audible, then the wall clock.
  if (sceneOf(s.nowMs, s.durationMs, s.playStartMs) === 'select') {
    const wall = ms - (lastWallMs ?? ms);
    lastWallMs = ms;
    const next = srcClock?.intro ? clockIntroMs(srcClock) : s.nowMs + wall * s.rate;
    if (next >= s.playStartMs) {
      stopSource();
      if (s.audioReady) startGameplaySource(next, s.rate);
      lastWallMs = ms;
    }
    store.set({ nowMs: next });
  } else if (s.audioReady && srcClock) {
    store.set({ nowMs: clockChartMs() });
  } else {
    const wall = ms - (lastWallMs ?? ms);
    lastWallMs = ms;
    store.set({ nowMs: s.nowMs + wall * s.rate });
  }
  let now = store.get().nowMs;
  const plan = s.skipPlan;
  const landing = skipLandingMs(prevMs, now, plan);
  if (landing !== null) {
    now = landing;
    stopSource();
    if (s.audioReady) startGameplaySource(now, s.rate);
    store.set({ nowMs: now });
  }
  scheduleCues(now, s, plan);
  if (s.loop && sceneOf(now, s.durationMs, s.playStartMs) === 'results') {
    repeatPlayback();
    return;
  }
  if (now >= s.durationMs + RESULTS_MS) {
    stopPlayback();
    seekTo(s.durationMs + RESULTS_MS);
    return;
  }
  // Only rAF playback frames contribute to cadence, never one-off repaints.
  const pending = renderNow(now, true);
  if (!pending) {
    rafId = requestAnimationFrame(tick);
  } else {
    // A stop/restart owns a different rAF. Never revive the old loop.
    const id = rafId;
    pending.then(() => {
      if (rafId === id && s.playing) rafId = requestAnimationFrame(tick);
    });
  }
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
  if (!s.open || s.playing || playRequest || sessionRebuildActive()) return;
  const request = {};
  playRequest = request;
  try {
    resetResults();
    // Only the frozen end of the timeline restarts at song select.
    if (s.nowMs >= s.durationMs + RESULTS_MS) {
      store.set({ nowMs: s.playStartMs - SELECT_MS });
    }
    if (s.audioPath && !s.audioReady) await loadAudio(() => playRequest === request);
    if (playRequest !== request) return;
    s = store.get();
    if (s.pipeline === 'gpu' && s.nowMs < s.playStartMs + SELECT_EXIT_MS * s.rate) {
      await selectReady;
      if (playRequest !== request) return;
    }
    // An in-flight start must pick up a replacement scene or score mode.
    // A stop or a different session cancels the request outright.
    let token, cues;
    do {
      if (s.renderMode === 'lazer') await lazerSceneReady();
      if (playRequest !== request) return;
      token = cueToken;
      cues = await loadPlaybackCues(s);
      if (playRequest !== request) return;
      if (audioCtx?.state === 'suspended') await audioCtx.resume();
      if (playRequest !== request) return;
    } while (token !== cueToken);

    s = store.get();
    if (s.audioReady) {
      if (sceneOf(s.nowMs, s.durationMs, s.playStartMs) === 'select') {
        startAudition(s);
      } else {
        startGameplaySource(s.nowMs, s.rate);
      }
    }
    installPlaybackCues(cues);
    lastWallMs = null;
    store.set({ playing: true });
    rafId = requestAnimationFrame(tick);
  } catch (e) {
    if (playRequest === request) {
      stopPlayback();
      store.setStatus(errorMessage(e));
    }
  } finally {
    if (playRequest === request) playRequest = null;
  }
}

function stopPlayback() {
  playRequest = null;
  resumeToken = null;
  const s = store.get();
  let nowMs = s.nowMs;
  if (s.audioReady && srcClock) {
    // Freeze at the current position (honest sample clock) for scrub/resume;
    // the song also plays through the results segment.
    nowMs = srcClock.intro
      ? Math.min(clockIntroMs(srcClock), s.playStartMs)
      : Math.min(clockChartMs(), s.durationMs + RESULTS_MS);
  }
  stopSource();
  stopApplause();
  clearPlaybackCues();
  if (rafId !== null) cancelAnimationFrame(rafId);
  rafId = null;
  store.set({ playing: false, nowMs });
  resetPerf();
}

function seekTo(ms) {
  const { durationMs, playStartMs, skipPlan } = store.get();
  // A seek into the skipped interval lands at the first frame after the cut.
  let clamped = clampToTimeline(ms, durationMs, playStartMs);
  if (skipPlan?.clickMs != null && clamped >= skipPlan.clickMs && clamped < skipPlan.landMs) {
    clamped = skipPlan.landMs;
  }
  if (sceneOf(clamped, durationMs, playStartMs) !== 'results' && resultsEntered) {
    resetResults();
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
  // Move in played time so backward seeks can cross a skip.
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
  const running = s.playing || playRequest !== null;
  // A resume still waiting for the session gate counts as playing: the
  // drag takes it over, and its release decides whether to resume.
  scrubWasPlaying = running || resumeToken !== null;
  resumeToken = null;
  store.set({ scrubbing: true });
  if (running) stopPlayback();
}

function scrubMove(value) {
  const ms = Number(value);
  const { durationMs, playStartMs } = store.get();
  if (sceneOf(ms, durationMs, playStartMs) !== 'results' && resultsEntered) {
    resetResults();
  }
  store.set({ nowMs: ms });
  renderNow(ms);
}

function scrubEnd(value, resume = true) {
  if (!store.get().scrubbing) return;
  store.set({ scrubbing: false });
  seekTo(Number(value));
  // A stage transition may explicitly suppress resuming the previous play.
  if (resume && scrubWasPlaying) void resumeWhenIdle();
}

export default {
  id: 'loop',
  init(ctx) {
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
    ctx.audio = initAudio({
      onRateChange(rate) {
        cancelLazerFrame();
        preview?.setScrollPlaybackRate(rate);
      },
      onSourceStopped() {
        lastWallMs = null;
        resetPresentationClock();
      },
      onLoop: repeatPlayback,
    });
    initPipeline(ctx);
    ctx.flow = { get SELECT_MS() { return SELECT_MS; }, get RESULTS_MS() { return RESULTS_MS; } };
  },
  onState(s) {
    syncSong(s.audioPath);
    syncPipeline(s);
  },
};
