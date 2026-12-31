// Single source of UI state + synchronous subscription. Every module reads
// and writes through here; store.set notifies subscribers SYNCHRONOUSLY so
// ordering-sensitive sequences keep their step (e.g. pipeline='gpu' must
// swap the canvases BEFORE the next renderNow call runs).
//
// Shape follows docs/dev/frontend.md §19 (session / now / playing /
// rate / mods / skin / volume / loop).

export const DEFAULT_BG_BRIGHTNESS = 0;
export const DEFAULT_UI_VOLUME = 0.25;
export const DEFAULT_GAME_VOLUMES = { master: 0.5, music: 1, effect: 0.25 };

export function gameVolume(value, channel) {
  return Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : DEFAULT_GAME_VOLUMES[channel];
}

// Ready releases the buffer overlay even if optional artwork failed.
export function pendingSceneAssets() {
  return { resultsReady: false, selectReady: false, deferredFailures: { select: 0, results: 0 } };
}

// Display mode choices shared by both panels (config.render_mode).
export const RENDER_MODES = [
  { value: 'stable', label: 'osu!stable' },
  { value: 'lazer', labelKey: 'renderMode.lazer' },
];

export function normalizeBgBrightness(value) {
  return Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : DEFAULT_BG_BRIGHTNESS;
}

export function effectiveBgBrightness(s) {
  if (s.renderMode !== 'lazer') return s.bgBrightness;
  return s.lazerBgBrightness ?? normalizeBgBrightness(1 - (s.lazerDimLevel ?? 0.7));
}

export function formatScrollSetting(s) {
  const setting = s.scrollOverride ?? s.scrollSetting;
  return String(Number(setting.toFixed(s.renderMode === 'lazer' ? 1 : 0)));
}

export function chartOffset(value) {
  return Number.isInteger(value) ? Math.min(1000, Math.max(-1000, value)) : null;
}

export function playbackOffsets(s) {
  // lazer 渲染模式跟随 lazer 的偏移（全局 = AudioOffset + 平台偏移，
  // 单曲 = −谱面偏移），改过的仍以改过的为准。
  const lazer = s.renderMode === 'lazer' ? s.lazerOffsets : null;
  return {
    globalOffsetMs: s.globalOffsetOverride ?? (lazer ? lazer.globalMs : s.osuGlobalOffsetMs) ?? 0,
    localOffsetMs: s.localOffsetOverride ?? (lazer ? lazer.localMs : s.osuLocalOffsetMs) ?? 0,
  };
}

const initialState = {
  // shell
  osuPath: null,
  lazerDataPath: null,
  lazerInstalled: true, // main.js probes the local lazer install at start-up
  status: '',
  statusSeq: 0, // bumps on every setStatus, so a repeated text still toasts
  locale: 'zh-CN',
  // interface sounds (core/sfx, lazer's UI samples; Advanced settings)
  uiSounds: true,
  uiVolume: DEFAULT_UI_VOLUME,
  // settings drawer (docs/dev/frontend.md §7, the single
  // settings entry) — features/chrome pins the auto-hide chrome while it is
  // open
  drawerOpen: false,
  osuGlobalOffsetMs: null,
  globalOffsetOverride: null,
  lazerOffsets: null, // { globalMs, localMs }：lazer 场景带来的跟随值
  // session — which entry built the current wasm preview
  sessionKind: null, // 'replay' | 'auto' | null
  osrPath: null,
  chartPath: null,       // non-null iff the current session is an auto one
  tempId: null,
  tempSaved: false,
  audioMissing: false,
  replayChartPath: null, // replay-matched chart (preview_load_bytes handover)
  // recent-list entry the current replay was opened from (features/recent),
  // { replayPath, playedAtMs, player, beatmap }; null for any other open.
  // features/export names the video from it.
  recentReplay: null,
  open: false,
  // chart meta (info bar)
  title: '',
  artist: '',
  version: '',
  keys: null,
  mods: [], // replay: 识别到的 mod 缩写（.osr 头）；auto: 空
  player: '', // replay: 玩家名（信息面板来源行）
  dateText: '', // replay: 游玩时间（同上）
  bpm: 0,
  scrollSetting: 0,
  scrollOverride: null,
  osuLocalOffsetMs: null,
  localOffsetOverride: null,
  taps: null,   // plain note count (beatmap details)
  holds: null,  // LN head count
  playStartMs: 0, // 游玩段起点（歌曲轴 ms；选曲段在其前）
  durationMs: 100000,
  rate: 1.0, // replay: from the .osr mods; auto: mirrors autoRate
  // 计分模式：'v1' | 'v2' | 'lazer'——会话内重建判定层+hub。
  scoreMode: 'v1',
  originalScoreMode: 'v1',
  build: '',
  skinStack: [], // Enabled skins only, top priority first.
  stableSkinSource: 'auto',
  activeStableSkinSource: 'auto', // Preference used for the live preview.
  stableDefaults: null, // Whether that preview found the local default skin.
  lazerSkinStack: null, // lazer 模式的皮肤栈（lazer:<guid> / import:<id>）；null = 跟随 lazer 当前皮肤
  activeLazerSkinStack: null, // Last installed scene, valid while lazerSceneRevision is nonzero.
  // transport
  nowMs: 0,
  playing: false,
  scrubbing: false,
  ...pendingSceneAssets(),
  // drawer 播放页 rate slider / Auto switch：autoRate 是 Auto 会话的倍率。
  autoRate: 1.0,
  aspectChoice: 'auto',
  detectedAspect: null,
  aspectRatio: '16:9',
  previewHeight: 1080,
  activePreviewHeight: 1080,
  textureChoice: 'auto',
  detectedTextureMode: 'hd',
  textureMode: 'hd', // Actual version loaded in the current preview, frozen on export.
  // 轨道位置：默认跟随 skin.ini ColumnStart；手动模式 = 居中
  // + stagePanX（osu 单位，0=居中）。bootstrap 从 config.json 恢复，
  // 抽屉的开关/滑块写这里，loop.applyStageLayout 推给 wasm 会话。
  stageFollowSkin: true,
  stagePanX: 0,
  // Null entries in a key count's palette follow the active skin.
  laneColours: { mode: 'skin', uniform: [0, 0, 0, 255], individual: {} },
  lazerSceneRevision: 0,
  bgBrightness: DEFAULT_BG_BRIGHTNESS,
  lazerBgBrightness: null, // Optional manual override for the lazer look.
  lazerDimLevel: null, // The current scene's unmodified DimLevel.
  scoreMeter: 'error',
  scoreMeterSize: 1,
  progressBar: 'pie',
  scoreboard: true,
  // 前奏跳过：'follow' 跟随回放 | 'at' 游玩开始后第 skipAtSec 秒点击 | 'off'。
  // skipPlan = 会话算出的跳转（wasm skipPlan，null = 不可跳）。
  skipMode: 'follow',
  skipAtSec: 0,
  skipPlan: null,
  // The display mode is independent of the scoring rules.
  renderMode: 'stable',
  introActions: [],
  lazerIntroActions: [],
  lazerClockStart: null,
  previewTimeMs: -1,
  // pipeline
  pipeline: 'cpu',  // 'cpu' | 'gpu'
  gpuBackend: null, // 'WebGPU' | 'WebGL2' — what wgpu actually granted
  gpuTier: 0,
  // audio
  audioPath: null,
  audioReady: false,
  stableBeatmapHitsounds: true,
  gameVolumes: {},
  volumeOverrides: {},
  volume: DEFAULT_GAME_VOLUMES.master,
  musicVolume: DEFAULT_GAME_VOLUMES.music,
  effectVolume: DEFAULT_GAME_VOLUMES.effect,
  // Temporary dock mute never changes the mix sent to export.
  muted: false,
  loop: false,
  // export overlay shown (features/export): true from the start of an export
  // until the overlay is closed; keys and drops yield while it is set.
  exporting: false,
};

const state = { ...initialState };
const listeners = new Set();

function get() {
  return state;
}

function set(patch) {
  Object.assign(state, patch);
  if ('aspectChoice' in patch || 'detectedAspect' in patch) {
    state.aspectRatio = state.aspectChoice === 'auto' ? state.detectedAspect ?? '16:9' : state.aspectChoice;
  }
  if ('renderMode' in patch || 'gameVolumes' in patch || 'volumeOverrides' in patch) {
    const client = state.gameVolumes[state.renderMode];
    const user = state.volumeOverrides[state.renderMode];
    state.volume = gameVolume(user?.master ?? client?.master, 'master');
    state.musicVolume = gameVolume(user?.music ?? client?.music, 'music');
    state.effectVolume = gameVolume(user?.effect ?? client?.effect, 'effect');
  }
  const clockOnly = Object.hasOwn(patch, 'nowMs') && Object.keys(patch).length === 1;
  listeners.forEach((fn) => fn(state, clockOnly));
}

function subscribe(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function setStatus(text) {
  set({ status: text, statusSeq: state.statusSeq + 1 });
}

export default { get, set, subscribe, setStatus };
