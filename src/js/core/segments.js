// 成片时间轴段常量与场景判定 — the SINGLE source.
//
// 三段结构：选曲 [playStartMs − SELECT_MS, playStartMs) / 游玩
// [playStartMs, durationMs) / 结算 [durationMs, durationMs + RESULTS_MS]
// nowMs is on the chart clock, including negative gameplay lead-in.
// The retiring select layer overlaps the beginning of gameplay.
// 各处段判定必须取用本模块常量，禁止再写字面量或本地副本。
//
// **必须与 wasm 侧相等**：SELECT_MS = songselect_draw::c::CONFIRM_MS、RESULTS_MS =
// results_draw::c::SEGMENT_MS(6500)、APPLAUSE_AT_MS = COVER_HOLD_UNTIL_MS。
// Rust 侧改这些值时此处必须跟
// （JS 单独调小会让白闪放不完即冻结；运行时由 wasm meta() 注入实际值）。

// lazer 渲染模式下片头还含 PlayerLoader，长度随会话而变：会话
// meta().intro_ms 经 setSelectMs 写入（ES 模块导出为实时绑定）。
export let SELECT_MS = 4200;
export function setSelectMs(ms) {
  SELECT_MS = Number.isFinite(ms) && ms > 0 ? ms : 4200;
}
export const SELECT_EXIT_MS = 1000;
// lazer 的结算段按真实毫秒算，谱面毫秒长度随倍率变：会话
// meta().outro_ms 经 setResultsMs 写入。LAZER_RESULTS 标记结算段是 lazer
// 结算页（不压低音乐、不放皮肤掌声，音效走会话的 cue 表）。
export let RESULTS_MS = 6500;
export let LAZER_RESULTS = false;
export function setResultsMs(ms, lazer) {
  RESULTS_MS = Number.isFinite(ms) && ms > 0 ? ms : 6500;
  LAZER_RESULTS = Boolean(lazer);
}
// The result screen starts the applause when it initializes under the cover.
export const APPLAUSE_AT_MS = 337;

/** 成片时间轴三段判定：'select' | 'play' | 'results'。
 * 输入域契约：nowMs 有限、playStartMs < durationMs（构造期保证 + JS 兜底）；
 * NaN 两测试皆 false → 映射 'play'（当前无可达路径，新增调用者先保输入）。 */
export function sceneOf(nowMs, durationMs, playStartMs) {
  if (nowMs < playStartMs) return 'select';
  if (nowMs >= durationMs) return 'results';
  return 'play';
}

// 前奏跳过（wasm skipPlan：{ targetMs, clickMs, landMs } 或 null）：成片里
// 剪掉 [clickMs, landMs) 这段谱面时间。以下三个函数在谱面时间与"剪后时间"
// （仍以谱面毫秒计、只是去掉剪掉的那段）之间换算，供进度条与音效偏移使用。
export function cutMs(plan) {
  return plan?.clickMs != null ? plan.landMs - plan.clickMs : 0;
}

/** 谱面时间 → 剪后时间；落在剪掉段里的时刻归到点击时刻。 */
export function playedMs(ms, plan) {
  if (plan?.clickMs == null || ms <= plan.clickMs) return ms;
  return plan.clickMs + Math.max(0, ms - plan.landMs);
}

// Keep both edge sounds on the same output sample. The opening countdown
// and confirmation have their own click replacement in RenderSession.
export function inCut(ms, plan) {
  return plan?.clickMs != null && ms > plan.clickMs && ms < plan.landMs;
}

export function visibleMs(ms, plan) {
  return plan?.clickMs != null && ms >= plan.clickMs && ms < plan.landMs ? plan.landMs : ms;
}

/** 播放从 prevMs 走到 nowMs 时触发跳过 → 续播的谱面时间，否则 null。
 * 本帧到达或越过点击点、且上一帧还没到落点即跳（一帧跨过整个剪切段也算）；
 * 越过点击点的超出量带到落点之后（与导出同一剪切）。含正好停在点击时刻上开播
 * （自定义时刻 0 s 时点击 = 游玩起点 = 拖入后的播放头）。 */
export function skipLandingMs(prevMs, nowMs, plan) {
  if (plan?.clickMs == null || nowMs < plan.clickMs || prevMs >= plan.landMs) return null;
  return plan.landMs + Math.max(0, nowMs - Math.max(plan.clickMs, prevMs));
}

/** 剪后时间 → 谱面时间。 */
export function chartAtPlayed(ms, plan) {
  return plan?.clickMs != null && ms >= plan.clickMs ? plan.landMs + (ms - plan.clickMs) : ms;
}

/** 钳回成片全域 [playStartMs − SELECT_MS, durationMs + RESULTS_MS]（seek/nudge 共用）。 */
export function clampToTimeline(ms, durationMs, playStartMs) {
  return Math.min(Math.max(ms, playStartMs - SELECT_MS), durationMs + RESULTS_MS);
}
