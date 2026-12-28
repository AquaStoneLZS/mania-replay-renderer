// Session loading flows. Recoverable preparation errors return to the
// file dialog; other failures land on the status line.
//
// Other modules reach the flows through ctx.sessions (registered in init).

import store, { effectiveBgBrightness } from '../../core/store.js';
import { errorMessage, saveConfig, invoke, unwrap } from '../../core/ipc.js';
import { initFiles } from './files.js';
import { waitSongReads } from '../../core/preview-audio.js';
import { setSelectMs } from '../../core/segments.js';
import { startLoading, stepLoading, finishLoading, failLoading } from '../../core/loading.js';
import {
  beginSessionRebuild,
  endSessionRebuild,
} from '../../core/session-gate.js';
import {
  ensureWasm,
  warmSceneFonts,
  loadPreviewData,
  createReplayPreview,
  createAutoPreview,
  setSession,
  kickDeferredLoad,
  setBufferBackground,
  setScoreMode,
  lazerSceneReady,
} from '../../core/loop.js';

let ctx = null;
const dropHint = document.getElementById('drop-hint');
const dockOpenBtn = document.getElementById('dock-open-btn');

// Song / artist / version for the info bar, lifted straight from the .osu
// text the backend already hands over ([Metadata] section scan).
function parseSongMeta(chartText) {
  const out = { title: '', artist: '', version: '' };
  if (!chartText) return out;
  let inMeta = false;
  for (const raw of chartText.split(/\r?\n/)) {
    const line = raw.trim();
    if (line === '[Metadata]') {
      inMeta = true;
      continue;
    }
    if (line.startsWith('[')) {
      if (inMeta) break;
      continue;
    }
    if (!inMeta) continue;
    const m = line.match(/^(Title|Artist|Version)\s*:\s*(.*)$/);
    if (m) out[m[1].toLowerCase()] = m[2].trim();
  }
  return out;
}

// Everything a session opening pushes into the store.
// `nowMs: 0` resets the playhead; keepPosition paths restore
// it right after.
function metaPatch(meta, data, skinStack) {
  return {
    open: true,
    nowMs: Number(meta.play_start_ms) || 0, // 拖入直接落游玩开头——选曲段留给时间轴
              // 左拖/段末重看
    playStartMs: Number(meta.play_start_ms) || 0,
    skipPlan: JSON.parse(meta.skip_plan || 'null'),
    durationMs: Number(meta.duration_ms) || 100000,
    rate: Number(meta.rate) || 1.0,
    build: meta.build || '',
    keys: meta.keys ?? null,
    mods: Array.isArray(data.mods) ? data.mods : [],
    player: data.player ?? '',
    dateText: data.date_text ?? '',
    bpm: Number(meta.bpm) || 0,
    scrollSetting: Number(meta.scroll_setting) || 0,
    taps: meta.taps ?? null,
    holds: meta.holds ?? null,
    skinStack,
    audioMissing: !!data.audio_missing,
    audioPath: data.audio_missing ? null : data.audio_path || null,
    previewTimeMs: data.preview_time_ms ?? -1,
    introActions: [],
    lazerIntroActions: [],
    audioReady: false,
    ...parseSongMeta(data.chart),
  };
}

// Bring the pipeline up after a session rebuild (the caller has already
// rendered the first frame on CPU). Exactly one bring-up per rebuild —
// two concurrent gpuInit calls on one canvas freeze the window; the end
// state is identical (GPU, tier restored).
async function firstFrameAndGpu(wasGpu) {
  const s = store.get();
  if (wasGpu && s.gpuBackend) {
    await ctx.gpu.reattachAfterReload(true);
  } else if (s.pipeline === 'cpu') {
    // Fresh open (or the GPU never came up before): auto-enter at tier 3.
    await ctx.gpu.switchToGpu(3);
  }
  await waitLazerScene();
}

// In lazer mode the loading card stays until the session's lazer scene is
// in (see loop.js lazerSceneReady).
async function waitLazerScene() {
  if (store.get().renderMode !== 'lazer') return;
  stepLoading(0.9, 'load.stage.scene');
  await lazerSceneReady();
}

async function releaseBeatmap(tempId) {
  try {
    await waitSongReads(tempId);
    unwrap(await invoke('release_beatmap', { tempId }));
  } catch (e) {
    store.setStatus(errorMessage(e));
  }
}

// Validate metadata before retiring the old session. Store listeners should
// always see the path, package ownership and playback mode change together.
function commitPreview(next, data, loadedSkin, skinStack, patch) {
  const meta = next.meta();
  const fields = metaPatch(meta, data, skinStack);
  const { tempId, previewHeight, renderMode } = store.get();
  setSession(next, patch.scrollOverride);
  setSelectMs(Number(meta.intro_ms));
  try {
    store.set({
      pipeline: 'cpu', activePreviewHeight: previewHeight,
      ...loadedSkin, ...fields, ...patch,
    });
  } finally {
    if (tempId && tempId !== store.get().tempId) void releaseBeatmap(tempId);
  }
  if (renderMode !== store.get().renderMode) {
    next.setBgBrightness(effectiveBgBrightness(store.get()));
    void saveConfig({ render_mode: store.get().renderMode }).catch(e => store.setStatus(errorMessage(e)));
  }
  ctx.flow.exitResults();
}

// Local seconds since midnight: the time on lazer's song-select toolbar.
function clockSeconds() {
  const now = new Date();
  return now.getHours() * 3600 + now.getMinutes() * 60 + now.getSeconds();
}

// `recent`: the recent-replays entry this open came from (features/recent),
// kept in store.recentReplay for the export file name; any other open clears
// it, except a settings rebuild of the same replay (keepSettings).
async function openReplay(osrPath, keepSettings = false, recent = null, paths = [], skins = null) {
  let candidateId = null;
  // begin 与 try 之间必须零语句：transport.stop/setStatus 会同步广播
  // store，监听器一旦抛异常 finally 不达、闸永久卡死。
  if (!beginSessionRebuild()) return;
  try {
    startLoading('load.replay');
    const openedAt = clockSeconds();
    ctx.transport.stop();
    // Session fields (sessionKind/osrPath/…) commit on the SUCCESS path only:
    // writing them up front would leave the chips claiming a replay session
    // after a failed load.
    store.setStatus(window.I18N.t('status.loading'));
    // Resolve and unpack once, outside the texture preference retry loop.
    let { replayChartPath, tempId } = store.get();
    let imported;
    let targetMode;
    if (!keepSettings) {
      const prepared = unwrap(await invoke('prepare_replay', { osrPath, paths }));
      replayChartPath = prepared.chartPath;
      tempId = candidateId = prepared.tempId ?? null;
      if (skins?.length) {
        targetMode = prepared.scoreMode === 'lazer' && store.get().lazerInstalled ? 'lazer' : 'stable';
        imported = await ctx.import.runSkins(skins, targetMode);
        if (!imported) {
          failLoading();
          return;
        }
      }
    }
    await ensureWasm();
    await warmSceneFonts();
    const selectedStack = imported?.selected ? ctx.skins.stackForOpen(targetMode, imported.selected) : null;
    const skinStack = selectedStack && targetMode === 'stable' ? selectedStack : ctx.skins.currentStack();
    const lazerStack = targetMode === 'lazer' ? selectedStack : null;
    stepLoading(0.1, 'load.stage.read');
    const { data, loadedSkin } = await loadPreviewData(ctx, { osrPath, replayChartPath, tempId }, skinStack);
    stepLoading(0.6, 'load.stage.session');
    // 计分模式跟随回放本身（stable ScoreV2 mod → v2、lazer 回放 → lazer、
    // 其余 v1）；抽屉切换只作用于当前回放。
    const scoreMode = data.score_mode === 'v2' || data.score_mode === 'lazer' ? data.score_mode : 'v1';
    const next = createReplayPreview(data, [], scoreMode);
    // A fresh open renders in the replay's own client: lazer replays in
    // lazer mode (when lazer is installed), every other replay in stable
    // mode. Switched only once the session is built, so a failed open
    // leaves the old session and its mode alone.
    const current = store.get();
    const renderMode = keepSettings ? current.renderMode
      : scoreMode === 'lazer' && current.lazerInstalled ? 'lazer' : 'stable';
    if (renderMode !== current.renderMode) next.setRenderMode(renderMode);
    const scrollOverride = keepSettings ? current.scrollOverride : null;
    const localOffsetOverride = keepSettings ? current.localOffsetOverride : null;
    // setSession hands the GPU renderer to the new session; the first
    // frames render on CPU until it is re-attached below.
    const wasGpu = store.get().pipeline === 'gpu';
    commitPreview(next, data, loadedSkin, skinStack, {
      tempId, tempSaved: keepSettings && current.tempSaved, renderMode,
      ...(lazerStack ? { lazerSkinStack: lazerStack } : {}),
      osuGlobalOffsetMs: data.global_offset_ms ?? null,
      lazerOffsets: keepSettings ? current.lazerOffsets : null,
      osuLocalOffsetMs: Number.isInteger(data.local_offset_ms)
        ? Math.min(1000, Math.max(-1000, data.local_offset_ms)) : null,
      localOffsetOverride,
      scrollOverride,
      osrPath,
      lazerClockStart: keepSettings && current.osrPath === osrPath
        ? current.lazerClockStart
        : openedAt,
      replayChartPath: data.chart_path || replayChartPath,
      scoreMode,
      originalScoreMode: scoreMode,
      sessionKind: 'replay',
      chartPath: null,
      recentReplay: recent
        ?? (keepSettings && current.recentReplay?.replayPath === osrPath ? current.recentReplay : null),
    });
    if (imported?.selected) ctx.skins.syncDraftTop(targetMode, imported.selected);
    ctx.transport.render(ctx.store.get().nowMs); // 游玩首帧（游玩段起点）
    // 分批加载：缓冲门背景 + 结算/选曲家族后台分片热更新。
    setBufferBackground(`data:image/png;base64,${data.images['__bg__.png'] || ''}`);
    void kickDeferredLoad(data);
    store.setStatus(window.I18N.t('status.ready'));
    stepLoading(0.8, 'load.stage.gpu');
    await firstFrameAndGpu(wasGpu);
    finishLoading();
    if (data.audio_missing) store.setStatus(window.I18N.t('match.audioMissing'));
    if (imported && !imported.selected) {
      ctx.skins.showImported(imported.ids);
      if (!data.audio_missing) store.setStatus(window.I18N.t('import.skinChoose', { n: imported.ids.length }));
    }
    await saveConfig({ skin_stack: skinStack, ...(lazerStack ? { lazer_skin_stack: lazerStack } : {}) });
    return 'opened';
  } catch (e) {
    failLoading();
    if (!keepSettings && ['missing', 'unavailable', 'mismatch', 'package', 'no_mania'].includes(e?.code)) {
      store.setStatus(window.I18N.t('status.ready'));
      return e.code;
    }
    store.setStatus(errorMessage(e));
  } finally {
    if (candidateId && candidateId !== store.get().tempId) void releaseBeatmap(candidateId);
    endSessionRebuild();
  }
}

// AUTO session (D12): a chart-only preview driven by the synthetic
// autoplay stream. `keepPosition` is the skin-change path — the
// session rebuilds but the playhead stays; a fresh open resets to 0.
async function openAutoSession(chartPath, keepPosition, rate = store.get().autoRate, keepSettings = keepPosition) {
  // 与 openReplay 同款：begin 后紧贴 try（闸泄漏防线）。
  if (!beginSessionRebuild()) return;
  try {
    startLoading('load.chart');
    const openedAt = clockSeconds();
    ctx.transport.stop();
    const resumeAt = store.get().nowMs;
    store.setStatus(window.I18N.t('status.loadingChart'));
    await ensureWasm();
    await warmSceneFonts();
    const skinStack = ctx.skins.currentStack();
    stepLoading(0.1, 'load.stage.read');
    const tempId = keepSettings ? store.get().tempId : null;
    const { data, loadedSkin } = await loadPreviewData(ctx, { chartPath, rate, tempId }, skinStack);
    stepLoading(0.6, 'load.stage.session');
    const next = createAutoPreview(data, rate);
    const current = store.get();
    const scrollOverride = keepSettings ? current.scrollOverride : null;
    const wasGpu = store.get().pipeline === 'gpu';
    commitPreview(next, data, loadedSkin, skinStack, {
      tempId, tempSaved: keepSettings && current.tempSaved,
      osrPath: keepSettings ? current.osrPath : null,
      replayChartPath: keepSettings ? current.replayChartPath : null,
      osuLocalOffsetMs: keepSettings ? current.osuLocalOffsetMs : null,
      lazerOffsets: keepSettings ? current.lazerOffsets : null,
      localOffsetOverride: keepSettings ? current.localOffsetOverride : null,
      scrollOverride,
      autoRate: rate,
      lazerClockStart: keepSettings ? current.lazerClockStart ?? openedAt : openedAt,
      chartPath,
      sessionKind: 'auto',
      originalScoreMode: keepSettings ? current.originalScoreMode : current.scoreMode,
      recentReplay: keepSettings ? current.recentReplay : null,
    });
    ctx.transport.render(ctx.store.get().nowMs); // 游玩首帧（游玩段起点）
    setBufferBackground(`data:image/png;base64,${data.images['__bg__.png'] || ''}`);
    void kickDeferredLoad(data);
    if (keepPosition) {
      const at = Math.min(resumeAt, store.get().durationMs);
      store.set({ nowMs: at });
      ctx.transport.render(at);
    }
    store.setStatus(window.I18N.t('status.ready'));
    stepLoading(0.8, 'load.stage.gpu');
    await firstFrameAndGpu(wasGpu);
    finishLoading();
    if (data.audio_missing) store.setStatus(window.I18N.t('match.audioMissing'));
    await saveConfig({ skin_stack: skinStack });
    return true;
  } catch (e) {
    failLoading();
    store.setStatus(errorMessage(e));
    return false;
  } finally {
    endSessionRebuild();
  }
}

let lastOpen = false;
let lastLocale = null;

export default {
  id: 'drop',
  init(ctxRef) {
    ctx = ctxRef;
    const openRecentReplay = initFiles(ctx, openReplay, openAutoSession);
    ctx.sessions = { openReplay, openAutoSession, openRecentReplay, setScoreMode };
  },
  onState(s) {
    // Removal-only semantics: hidden once a session opens.
    if (s.open !== lastOpen) {
      lastOpen = s.open;
      dropHint.classList.toggle('drop-hint--hidden', s.open);
    }
    // The dock button is icon-only: its label lives in the tooltip.
    if (s.locale !== lastLocale) {
      lastLocale = s.locale;
      const label = window.I18N.t('dock.open');
      dockOpenBtn.title = label;
      dockOpenBtn.setAttribute('aria-label', label);
    }
  },
};
