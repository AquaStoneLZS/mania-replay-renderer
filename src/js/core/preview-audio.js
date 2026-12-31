// Song playback and the Web Audio graph. The worklet anchors the chart
// clock. Source transitions notify the transport to reset its frame timing.
import store, { playbackOffsets } from './store.js';
import { convertFileSrc } from './ipc.js';
import { LAZER_RESULTS, SELECT_MS, chartAtPlayed, playedMs, visibleMs } from './segments.js';
import { compiledWasm, ensureWasm, preview, wasmMod } from './preview-session.js';

export let srcClock = null;
export let audioCtx = null;
let currentSong = null;
let workletModule = null;
let sourceId = 0;
let masterGain = null;
let stableHitGain = null;
let songGain = null;
let loaderLow = null;
let loaderHigh = null;
let transport;

export function initAudio(callbacks) {
  transport = callbacks;
  return { applyVolume, ensureContext: ensureAudioContext, playOneShot };
}

export function syncSong(audioPath) {
  if (currentSong && currentSong.path !== audioPath) {
    stopSource();
    disposeSong(currentSong);
    currentSong = null;
  }
}

// --- clock (audio-visual sync core) --------------------------------------------

// Every anchor comes from the worklet's audio frame and decoded sample
// position. The hardware clock interpolates between those anchors.
function elapsedMs(c) {
  const progressed = (audioCtx.currentTime - c.ctxT0) * 1000 * c.rate;
  // Before the first sample play only the requested lead-in. Hold the
  // exact target during any additional worklet scheduling delay.
  return Math.max(c.prerollFrom ?? 0, progressed);
}

export function clockIntroMs(clock) {
  return clock.intro.timelineMs + elapsedMs(clock) * clock.intro.replayRate / clock.intro.plan.rate;
}

function musicStartMs(rate, state = store.get()) {
  const { globalOffsetMs, localOffsetMs } = playbackOffsets(state);
  return wasmMod.musicStartMs(globalOffsetMs, localOffsetMs, rate);
}

export function clockChartMs() {
  const c = srcClock;
  return chartAtPlayed(c.played0Ms + elapsedMs(c), c.skipPlan);
}

export function startAudition(s) {
  const songMs = currentSong.duration * 1000;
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

export function startGameplaySource(nowMs, rate) {
  const startMs = musicStartMs(rate);
  const { skipPlan } = store.get();
  // If sample zero would fall inside the cut, wait for the click, then
  // begin part-way through the song at the first visible chart time.
  const first = visibleMs(Math.max(nowMs, startMs), skipPlan);
  const sourceMs = first - startMs;
  if (sourceMs >= currentSong.duration * 1000) return;
  const waitMs = playedMs(first, skipPlan) - playedMs(nowMs, skipPlan);
  startSource(sourceMs, null, rate, startMs, skipPlan, waitMs);
}

function startSource(sourceMs, intro, replayRate = store.get().rate, startMs = 0, skipPlan = null, waitMs = 0) {
  const { node, sourceRate, frames } = currentSong;
  const source = Math.min(frames, Math.max(0, Math.round(sourceMs * sourceRate / 1000)));
  const delay = Math.max(0.03, waitMs / (1000 * replayRate));
  const frame = Math.ceil((audioCtx.currentTime + delay) * audioCtx.sampleRate);
  const id = ++sourceId;
  const rate = intro?.plan.rate ?? replayRate;
  // The part of the rate played by resampling (lazer's "adjust pitch", NC/DC).
  const frequency = intro && !intro.plan.lazer ? 1 : (preview?.musicFrequency() ?? 1);
  const song0Ms = source * 1000 / sourceRate;
  const played0Ms = playedMs(song0Ms + startMs, skipPlan);
  const jump = skipPlan?.clickMs != null && sourceMs + startMs < skipPlan.clickMs ? {
    afterFrames: Math.round((skipPlan.clickMs - played0Ms) * audioCtx.sampleRate / (rate * 1000)),
    source: Math.round((skipPlan.landMs - startMs) * sourceRate / 1000),
  } : null;
  if (intro) intro.sourceMs = song0Ms;
  srcClock = {
    id, ctxT0: frame / audioCtx.sampleRate, played0Ms, rate, intro, prerollFrom: -waitMs,
    musicStartMs: startMs, skipPlan,
  };
  scheduleSongGain();
  const loopSource = intro?.plan.lazer ? Math.round(intro.plan.sourceMs * sourceRate / 1000) : null;
  node.port.postMessage({ type: 'start', id, frame, source, rate, frequency, loopSource, jump });
}

function songMessage(song, data) {
  if (currentSong !== song || data.id !== srcClock?.id) return;
  if (data.type === 'anchor') {
    const { intro, musicStartMs, skipPlan } = srcClock;
    const played0Ms = playedMs(data.source * 1000 / song.sourceRate + musicStartMs, skipPlan);
    srcClock = { ...srcClock, ctxT0: data.frame / audioCtx.sampleRate, rate: data.rate, played0Ms, prerollFrom: 0 };
    scheduleSongGain();
    if (!intro) transport.onRateChange(data.rate);
  } else if (data.type === 'ended') {
    const s = store.get();
    if (!s.playing) return;
    if (srcClock.intro) {
      const { intro } = srcClock;
      const elapsed = (data.source * 1000 / song.sourceRate - intro.sourceMs) / intro.plan.rate;
      const end = intro.timelineMs + Math.max(0, elapsed) * intro.replayRate;
      // Stay just inside select so the next tick starts gameplay's source.
      store.set({ nowMs: Math.max(s.nowMs, Math.min(end, s.playStartMs - 0.01)) });
      stopSource();
      return;
    }
    if (s.loop) {
      transport.onLoop();
      return;
    }
    // The wall clock continues from the last sample through results.
    store.set({ nowMs: Math.max(s.nowMs, data.source * 1000 / song.sourceRate + srcClock.musicStartMs) });
    stopSource();
  }
}

export function stopSource() {
  if (srcClock && currentSong) {
    currentSong.node.port.postMessage({ type: 'stop', id: srcClock.id });
    transport.onRateChange(store.get().rate);
  }
  srcClock = null;
  transport.onSourceStopped();
}

// Volume/mute lives on a GainNode in the audio GRAPH ONLY — a pure physics
// change to the signal, not to time: AudioContext.currentTime (the position
// clock behind elapsedMs) is unaffected by gain, so the servo loop
// (renderNow's latencyMs tracking) and the scrub semantics are untouched.
function getMasterGain() {
  if (!masterGain) {
    masterGain = audioCtx.createGain();
    masterGain.connect(audioCtx.destination);
    applyVolume(); // pick up the store's volume/muted at graph build time
  }
  return masterGain;
}

function applyVolume() {
  const s = store.get();
  if (masterGain) masterGain.gain.value = s.muted ? 0 : s.volume;
}

// Stable lowers the song volume over the first 300 chart ms of results.
// Keep in sync with export/soundtrack.rs.
const RESULTS_MUSIC_GAIN = 0.7;
const RESULTS_DUCK_MS = 300;

// Song-only gain (src → songGain → masterGain): the results duck must not
// touch the applause, which rides the master gain directly. lazer's
// PlayerLoader filters the track: songGain → low-pass → high-pass,
// transparent outside it (low-pass at Nyquist, high-pass at 0 Hz).
function getSongGain() {
  if (!songGain) {
    const ctx = audioCtx;
    songGain = ctx.createGain();
    loaderLow = ctx.createBiquadFilter();
    loaderHigh = ctx.createBiquadFilter();
    loaderLow.type = 'lowpass';
    loaderHigh.type = 'highpass';
    // BASS_FX fQ = 0.7 (linear); WebAudio takes these filters' Q in dB.
    for (const filter of [loaderLow, loaderHigh]) filter.Q.value = 20 * Math.log10(0.7);
    songGain.connect(loaderLow);
    loaderLow.connect(loaderHigh);
    loaderHigh.connect(getMasterGain());
    resetLoaderFilters();
  }
  return songGain;
}

function resetLoaderFilters() {
  if (!loaderLow) return;
  const nyquist = audioCtx.sampleRate / 2;
  loaderLow.frequency.cancelScheduledValues(0);
  loaderHigh.frequency.cancelScheduledValues(0);
  loaderLow.frequency.setValueAtTime(nyquist, audioCtx.currentTime);
  loaderHigh.frequency.setValueAtTime(0, audioCtx.currentTime);
}

// The loader's cutoffs (wasm loaderFilterCutoffs, 0 = detached) laid onto
// the audio clock from the audition's elapsed ms.
function scheduleLoaderFilters(clock) {
  resetLoaderFilters();
  const { plan, elapsedMs } = clock.intro;
  if (!loaderLow || plan.loaderMs == null || !wasmMod?.loaderFilterCutoffs) return;
  const ctx = audioCtx;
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
  loaderLow.frequency.cancelScheduledValues(0);
  loaderHigh.frequency.cancelScheduledValues(0);
  if (span <= 0) {
    loaderLow.frequency.setValueAtTime(low[steps], now);
    loaderHigh.frequency.setValueAtTime(high[steps], now);
    return;
  }
  loaderLow.frequency.setValueAtTime(nyquist, now);
  loaderHigh.frequency.setValueAtTime(0, now);
  loaderLow.frequency.setValueCurveAtTime(low, start, span);
  loaderHigh.frequency.setValueCurveAtTime(high, start, span);
}

// Lay the duck onto the audio clock from the current source anchor, so it
// lands on the sample where the song crosses into the results segment
// (not on the next animation frame). Re-run on every (re)anchor.
function scheduleSongGain() {
  const clock = srcClock;
  if (!clock || !songGain) return;
  const gain = songGain.gain;
  if (clock.intro) {
    scheduleLoaderFilters(clock);
    const { plan, elapsedMs } = clock.intro;
    const at = (ms) => clock.ctxT0 + (ms - elapsedMs) / 1000;
    const now = audioCtx.currentTime;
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
  // Lazer leaves the music at full volume during results.
  if (LAZER_RESULTS) {
    gain.cancelScheduledValues(0);
    gain.setValueAtTime(1, audioCtx.currentTime);
    return;
  }
  const resultsMs = playedMs(durationMs, clock.skipPlan);
  const duckEnd = resultsMs + RESULTS_DUCK_MS;
  const ctxAt = (ms) => clock.ctxT0 + (ms - clock.played0Ms) / (clock.rate * 1000);
  const into = Math.min(1, Math.max(0, (clock.played0Ms - resultsMs) / RESULTS_DUCK_MS));
  gain.cancelScheduledValues(0);
  gain.setValueAtTime(1 - (1 - RESULTS_MUSIC_GAIN) * into, audioCtx.currentTime);
  if (clock.played0Ms < duckEnd) {
    if (clock.played0Ms < resultsMs) gain.setValueAtTime(1, ctxAt(resultsMs));
    gain.linearRampToValueAtTime(RESULTS_MUSIC_GAIN, ctxAt(duckEnd));
  }
}

// Shared AudioContext for UI one-shots (results applause) — they ride the
// song's master gain, so the volume slider and mute apply uniformly.
export function ensureAudioContext() {
  if (!audioCtx) audioCtx = new AudioContext();
  return audioCtx;
}

// Skin applause samples can be close to full scale over the ducked music.
const APPLAUSE_GAIN = 0.5;

export function applyStableHitVolume() {
  if (stableHitGain) stableHitGain.gain.value = store.get().stableHitVolume;
}

function getStableHitGain() {
  if (!stableHitGain) {
    stableHitGain = audioCtx.createGain();
    stableHitGain.connect(getMasterGain());
    applyStableHitVolume();
  }
  return stableHitGain;
}

function connectStereo(src, [l, r], output = getMasterGain()) {
  const left = audioCtx.createGain();
  const right = audioCtx.createGain();
  left.gain.value = l;
  right.gain.value = r;
  const merger = audioCtx.createChannelMerger(2);
  if (src.buffer.numberOfChannels > 1) {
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
  merger.connect(output);
}

export function playGameplayCue(cue, when, offset) {
  const source = audioCtx.createBufferSource();
  source.buffer = cue.buffer;
  source.playbackRate.value = cue.rate ?? 1;
  if (cue.stableHit) {
    // Match FFmpeg's mono to stereo mix and ten-second one-shot limit.
    const gain = cue.buffer.numberOfChannels === 1 ? cue.gain.map(g => g * Math.SQRT1_2) : cue.gain;
    connectStereo(source, gain, getStableHitGain());
    source.start(when, offset, 10 - offset);
  } else {
    connectStereo(source, cue.gain);
    source.start(when, offset);
  }
  return source;
}

export function playOneShot(buffer, offsetSec = 0, volume = APPLAUSE_GAIN, rate = 1) {
  if (offsetSec >= buffer.duration) return null;
  ensureAudioContext();
  if (audioCtx.state === 'suspended') void audioCtx.resume();
  const src = audioCtx.createBufferSource();
  src.buffer = buffer;
  src.playbackRate.value = rate;
  if (Array.isArray(volume)) {
    connectStereo(src, volume);
  } else {
    const gain = audioCtx.createGain();
    gain.gain.value = volume;
    src.connect(gain);
    gain.connect(getMasterGain());
  }
  src.start(0, offsetSec);
  return src;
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

// A skin rebuild reuses the decoded song. Seed the replacement before it
// becomes visible, without publishing its provisional duration to the UI.
export function setSessionSong(session, s = store.get()) {
  if (!session || !currentSong || currentSong.path !== s.audioPath) return;
  const songMs = currentSong.duration * 1000;
  const durationMs = session.setSongMs(songMs + musicStartMs(s.rate, s));
  // The leaderboard rows pulse on the beat of the audition's start point.
  const plan = JSON.parse(wasmMod.auditionPlan(s.previewTimeMs, songMs, SELECT_MS / s.rate));
  session.setAuditionMs(plan.sourceMs);
  return durationMs;
}

export function applySongLength() {
  const durationMs = setSessionSong(preview);
  if (durationMs != null && durationMs !== store.get().durationMs) store.set({ durationMs });
}

// The asset protocol reads the file outside the native preview command.
// Keep the old pack registered until the last response body is in memory.
const songReads = new Map();

export async function waitSongReads(tempId) {
  const reads = songReads.get(tempId);
  if (reads) await Promise.allSettled(reads);
}

async function readSong(path, tempId) {
  const read = fetch(convertFileSrc(path)).then(response => {
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    return response.arrayBuffer();
  });
  if (!tempId) return read;
  const reads = songReads.get(tempId) ?? new Set();
  songReads.set(tempId, reads);
  reads.add(read);
  try {
    return await read;
  } finally {
    reads.delete(read);
    if (!reads.size) songReads.delete(tempId);
  }
}

export async function loadAudio(isCurrent) {
  const { audioPath, tempId } = store.get();
  if (!audioPath) return;
  if (currentSong?.path === audioPath) {
    applySongLength();
    store.set({ audioReady: true });
    return;
  }
  let song;
  try {
    await ensureWasm();
    if (!isCurrent()) return;
    const ctx = ensureAudioContext();
    if (!workletModule) {
      workletModule = ctx.audioWorklet
        .addModule(new URL('./tempo-worklet.js', import.meta.url))
        .catch(error => {
          workletModule = null;
          throw error;
        });
    }
    // Registration may fail and clear its retry slot before the file arrives.
    const [bytes] = await Promise.all([readSong(audioPath, tempId), workletModule]);
    if (!isCurrent()) return;
    if (ctx.state === 'suspended') await ctx.resume();
    if (!isCurrent()) return;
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
    if (!isCurrent()) {
      disposeSong(song);
      return;
    }
    Object.assign(song, { sourceRate, frames, duration: frames / sourceRate });
    currentSong = song;
    node.port.onmessage = ({ data }) => songMessage(song, data);
    node.onprocessorerror = () => {
      if (currentSong !== song) return;
      stopSource();
      currentSong = null;
      disposeSong(song);
      store.set({ audioReady: false });
      audioError('AudioWorklet processing failed');
    };
    applySongLength();
    store.set({ audioReady: true });
  } catch (error) {
    // Timing setup can fail after the node has become the cached song.
    if (currentSong === song) currentSong = null;
    if (song) disposeSong(song);
    if (!isCurrent()) return;
    store.set({ audioReady: false });
    audioError(error);
  }
}
