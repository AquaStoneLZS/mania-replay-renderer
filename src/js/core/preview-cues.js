// Audio cues belong to one session and scene. Reuse the original WASM
// tables across pauses, but rebuild the filtered playback queues on resume.
import store from './store.js';
import { invoke, unwrap, errorMessage } from './ipc.js';
import { APPLAUSE_AT_MS, LAZER_RESULTS, inCut, playedMs, sceneOf } from './segments.js';
import { createSoundCache } from './sound-cache.js';
import { b64ToBytes, compiledWasm, preview } from './preview-session.js';
import { decodeSample, resetSampleDecoder } from './sample-decoder.js';
import { audioCtx, ensureAudioContext, playGameplayCue, playOneShot, srcClock } from './preview-audio.js';

let openingQueue = [];
let openingSources = [];
let gameplayBuffers = new Map();
let gameplayQueue = [];
let gameplayNext = 0;
const gameplaySources = new Set();
let tablesCache = null;
// Decoding cannot be cancelled. Wake consumers immediately when the
// scene changes, so an obsolete sample cannot block the next playback.
function cueGeneration() {
  let cancel;
  const cancelled = new Promise(resolve => { cancel = resolve; });
  return { cancel, cancelled };
}
export let cueToken = cueGeneration();

let applauseSrc = null;
let applausePending = null;
let applausePlayed = false;
export let resultsEntered = false;

const loadCachedSound = createSoundCache();

function decodeSound({ b64 }, cached = false) {
  return b64 ? decodeSample(ensureAudioContext(), b64ToBytes(b64), compiledWasm, cached) : null;
}

// `skinNames`: the skin stack, top first; the highest skin with the file wins.
function loadSkinSound(sample, skinNames) {
  const { osuPath } = store.get();
  const key = JSON.stringify([osuPath, skinNames, sample]);
  return loadCachedSound(key, async () => {
    if (!osuPath && !skinNames?.length) return null;
    const res = unwrap(await invoke('skin_sound_read', {
      osuPath: osuPath || '',
      skinNames,
      names: ['wav', 'mp3', 'ogg'].map((ext) => `${sample}.${ext}`),
    }));
    return decodeSound(res, true);
  });
}

// A lazer UI sample (lazer's own resources, not a skin sound).
function loadLazerSound(sample) {
  const key = JSON.stringify(['lazer', sample]);
  return loadCachedSound(key, async () => {
    const res = unwrap(await invoke('lazer_sample_read', { name: sample }));
    return decodeSound(res, true);
  });
}

// Decode scene sounds once. Schedule hits against the worklet anchor.
const GAMEPLAY_LOOKAHEAD_MS = 200;

function decodeGameplaySounds(spec) {
  const files = spec.files || {};
  const buffers = new Map();
  for (const name of spec.sounds?.files ?? []) {
    if (!files[name]) continue;
    buffers.set(name, decodeSound({ b64: files[name] }).catch(() => null));
  }
  return buffers;
}

// The session reads judgement history without moving playback. Cache the
// original tables to avoid regenerating and transferring them on each seek.
function cueTables(s) {
  const key = JSON.stringify([s.renderMode, s.scoreMode, s.rate, s.playStartMs]);
  if (tablesCache?.key !== key) tablesCache = { key };
  const tables = tablesCache;
  // Nightcore beats depend on the play window and the cut in both modes.
  const beats = JSON.stringify([s.durationMs, s.skipPlan?.clickMs, s.skipPlan?.landMs]);
  if (tables.beats !== beats) {
    tables.gameplay = JSON.parse(preview.gameplayAudio());
    tables.beatmap = undefined;
    tables.hits = null;
    tables.beats = beats;
  }
  if (s.renderMode === 'lazer' && (!tables.ui || tables.actions !== s.lazerIntroActions || tables.aspect !== s.aspectRatio)) {
    tables.ui = JSON.parse(preview.uiAudio());
    tables.actions = s.lazerIntroActions;
    tables.aspect = s.aspectRatio;
  }
  return tables;
}

// Hit descriptors come from WASM, but the native host owns both the
// beatmap file list and the skin stack. Decode each resolved file once.
async function gameplaySounds(s, names) {
  const { skinStack, activeStableSkinSource, chartPath, replayChartPath, tempId } = s;
  const stable = s.renderMode === 'stable';
  const external = name => name.startsWith('sample:') || (stable && name.startsWith('hit:'));
  const beatmapHitsounds = stable && s.stableBeatmapHitsounds !== false;
  const tables = tablesCache;
  if (names.some(external) && tables.beatmap !== beatmapHitsounds) {
    tables.beatmap = beatmapHitsounds;
    tables.hits = invoke('stable_hits_read', {
      names, chartPath: chartPath || replayChartPath, tempId, skinNames: stable ? skinStack : [],
      stableSkinSource: !stable || s.stableDefaults === false ? 'builtin' : activeStableSkinSource, beatmapHitsounds,
    }).then(unwrap).then(async ({ slots, files }) => {
      const decoded = [];
      for (let i = 0; i < files.length; i += 8) {
        if (tables !== tablesCache || tables.beatmap !== beatmapHitsounds) return [];
        const batch = files.slice(i, i + 8);
        decoded.push(...await Promise.all(batch.map(async b64 => {
          try { return await decodeSound({ b64 }); } catch { return null; }
        })));
      }
      return slots.map(index => decoded[index] ?? null);
    }).catch(() => {
      // Optional audio cannot block playback. Allow a retry on resume.
      if (tables.beatmap === beatmapHitsounds) tables.beatmap = undefined;
      return [];
    });
  }
  const hits = tables.hits ? await tables.hits : null;
  if (tables !== tablesCache) return [];
  return Promise.all(names.map((name, i) => {
    if (external(name)) return hits?.[i];
    return stable ? loadSkinSound(name, skinStack) : gameplayBuffers.get(name) ?? null;
  }));
}

export async function loadPlaybackCues(s) {
  // Read all WASM data before awaiting any sound. A different session may
  // own the preview by the time a slow file finishes loading.
  const { gameplay, ui = [] } = cueTables(s);
  const { rate, renderMode } = s;
  const names = gameplay.cues?.length || ui.length ? gameplay.sounds ?? [] : [];
  const token = cueToken;
  const loading = Promise.all([
    loadOpeningCues(s, token),
    // UI and gameplay use the same file indices. Missing files keep a slot.
    gameplaySounds(s, names),
  ]);
  const loaded = await Promise.race([loading, token.cancelled]);
  if (token !== cueToken) return null;
  const [opening, buffers] = loaded;
  const now = playedMs(s.nowMs, s.skipPlan);
  const audible = (ms, buffer, frequency = 1) => buffer && !inCut(ms, s.skipPlan)
    && playedMs(ms, s.skipPlan) + buffer.duration * 1000 * rate / frequency > now;
  for (const cue of ui) {
    opening.push({ timeMs: cue.time, buffer: buffers[cue.sound], gain: cue.gain, rate: cue.rate ?? 1 });
  }
  const queue = [];
  for (const cue of gameplay.cues ?? []) {
    const buffer = buffers[cue.sound];
    if (audible(cue.time, buffer, cue.rate)) {
      const stableHit = renderMode === 'stable' && names[cue.sound].startsWith('hit:');
      queue.push({ ...cue, buffer, stableHit, mapSample: names[cue.sound].startsWith('sample:') });
    }
  }
  return {
    gameplay: queue,
    opening: opening
      .filter(cue => audible(cue.timeMs, cue.buffer, cue.rate))
      .sort((a, b) => a.timeMs - b.timeMs),
  };
}

export function installPlaybackCues(cues) {
  openingQueue = cues.opening;
  gameplayQueue = cues.gameplay;
  gameplayNext = 0;
}

export async function refreshPlaybackCues() {
  clearPlaybackCues();
  const s = store.get();
  if (!s.playing) return;
  const token = cueToken;
  try {
    const cues = await loadPlaybackCues(s);
    if (token !== cueToken || !s.playing) return;
    installPlaybackCues(cues);
  } catch (e) {
    if (token === cueToken) store.setStatus(errorMessage(e));
  }
}

export function resetSceneAudio(spec) {
  clearPlaybackCues();
  resetSampleDecoder();
  tablesCache = null;
  gameplayBuffers.clear();
  if (spec) gameplayBuffers = decodeGameplaySounds(spec);
}

export function clearPlaybackCues() {
  cueToken.cancel();
  cueToken = cueGeneration();
  for (const source of openingSources) {
    try { source.stop(); } catch { /* already stopped */ }
  }
  openingSources = [];
  openingQueue = [];
  for (const source of gameplaySources) {
    try { source.stop(); } catch { /* already stopped */ }
  }
  gameplaySources.clear();
  gameplayQueue = [];
  gameplayNext = 0;
}

// Queue the cues due within the look-ahead on the song's clock; cues in
// the skipped intro are never reached.
function scheduleGameplay(nowMs) {
  const clock = srcClock;
  const queue = gameplayQueue;
  if (!clock || clock.intro || !queue.length) return;
  const ctx = audioCtx;
  const plan = clock.skipPlan;
  const horizon = playedMs(nowMs, plan) + GAMEPLAY_LOOKAHEAD_MS * clock.rate;
  while (gameplayNext < queue.length && playedMs(queue[gameplayNext].time, plan) <= horizon) {
    const cue = queue[gameplayNext++];
    if (inCut(cue.time, plan)) continue;
    const at = clock.ctxT0 + (playedMs(cue.time, plan) - clock.played0Ms) / (clock.rate * 1000);
    const late = Math.max(0, ctx.currentTime - at) * (cue.rate ?? 1);
    if (late >= cue.buffer.duration || ((cue.stableHit || cue.mapSample) && late >= 10)) continue;
    const source = playGameplayCue(cue, Math.max(at, ctx.currentTime), late);
    gameplaySources.add(source);
    source.onended = () => gameplaySources.delete(source);
  }
}

function loadApplause(skinNames) {
  return loadSkinSound('applause', skinNames);
}

async function loadOpeningCues({ rate, nowMs, skinStack, skipPlan }, token) {
  const now = playedMs(nowMs, skipPlan);
  const cues = JSON.parse(preview.openingCues(true))
    .filter(({ timeMs }) => playedMs(timeMs, skipPlan) + 10000 * rate > now);
  const load = (name) => loadSkinSound(name, skinStack);
  const numbered = cues.some(({ fallbackCount }) => fallbackCount) && await load('count3s');
  if (token !== cueToken) return [];
  return Promise.all(cues.map(async (cue) => ({
    ...cue,
    gain: 1,
    buffer: await (cue.lazer ? loadLazerSound(cue.sample) : load(cue.fallbackCount && !numbered ? 'count' : cue.sample)),
  })));
}

export function stopApplause() {
  applausePending = null;
  if (applauseSrc) {
    try { applauseSrc.stop(); } catch (e) { /* already stopped */ }
    applauseSrc = null;
  }
}

export function resetResults() {
  stopApplause();
  resultsEntered = false;
  applausePlayed = false;
}

export function scheduleCues(now, s, plan) {
  scheduleGameplay(now);
  while (openingQueue.length && openingQueue[0].timeMs <= now) {
    const { timeMs, buffer, gain, rate } = openingQueue.shift();
    const late = playedMs(now, plan) - playedMs(timeMs, plan);
    const source = playOneShot(buffer, late * (rate ?? 1) / (1000 * s.rate), gain ?? 1, rate ?? 1);
    if (source) openingSources.push(source);
  }
  // Preload once on entry. A slow read may span many frames and must
  // produce a single source, even when resuming part-way through results.
  if (sceneOf(now, s.durationMs, s.playStartMs) === 'results' && !s.loop && !resultsEntered && !LAZER_RESULTS) {
    resultsEntered = true;
    void loadApplause(s.skinStack);
  }
  if (
    s.playing && !s.loop && !applausePlayed && !LAZER_RESULTS &&
    now >= s.durationMs + APPLAUSE_AT_MS && !applausePending
  ) {
    // Pausing or leaving results retires this callback, even if the next
    // playback shares the same cached load. Only the owner may clear it.
    const pending = loadApplause(s.skinStack).then((buffer) => {
      if (applausePending !== pending) return;
      applausePending = null;
      const cs = store.get();
      if (!cs.playing || cs.loop || LAZER_RESULTS || cs.nowMs < cs.durationMs + APPLAUSE_AT_MS) return;
      applausePlayed = true;
      if (!buffer) return;
      // Resume at the position reached while the sample was loading.
      const offsetMs = cs.nowMs - (cs.durationMs + APPLAUSE_AT_MS);
      applauseSrc = playOneShot(buffer, Math.max(0, offsetMs) / (1000 * cs.rate));
    });
    applausePending = pending;
  }
}
