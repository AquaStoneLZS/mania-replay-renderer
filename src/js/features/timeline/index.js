// Stage bar（spec §8.4，工 C）：成片时间轴——选曲 5s | 谱面弹性 | 结算
// 6.5s，段宽按真实时间比例（游玩段 [playStartMs, durationMs) 变化即重排）。
// 播放头走全程；拖拽 = 统一 scrub（三段各自映射回歌曲轴 nowMs：游玩段起点
// 之前 = 选曲段 / 游玩段 / 段尾之后 = 结算），
// 拖拽结束的续播语义仍走 transport 契约（scrubStart/Move/End）。选曲段
// 的卸载语义已废（渲染场景即选曲屏）；工 C 前的 enterResults 特判删除。
//
// 场景帧渲染在 wasm（GPU-only）；本模块只做像素⇆毫秒映射。

import { $ } from '../../core/dom.js';
import { cutMs, playedMs, chartAtPlayed } from '../../core/segments.js';

let ctx = null;
let bar = null;
let chartSeg = null;
let selectSeg = null;
let resultsSeg = null;
let fill = null;
let head = null;
let label = null;
let lastNow = null;
let lastDur = null;
let lastStart = null;
let lastPlan = null;
let lastOpen = null;
let dragging = false;

// m:ss —— 分钟不补零、秒补零（legacy 格式）；负时刻显示 0:00 基准。
function fmtTime(ms) {
  const total = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`;
}

// 游玩段时长（歌曲轴 ms，≥1 防零宽段）；前奏跳过剪掉的那段不占位。
function playSpan(s) {
  return Math.max(1, s.durationMs - s.playStartMs - cutMs(s.skipPlan));
}

function span() {
  return ctx.flow.SELECT_MS + playSpan(ctx.store.get()) + ctx.flow.RESULTS_MS;
}

// 指针 x → nowMs（三段分段映射，几何判定不依赖命中测试）。
function msAtX(clientX) {
  const s = ctx.store.get();
  const start = s.playStartMs;
  const rSel = selectSeg.getBoundingClientRect();
  const rRes = resultsSeg.getBoundingClientRect();
  const clamp01 = (f) => Math.min(1, Math.max(0, f));
  if (clientX <= rSel.right) {
    const f = clamp01((clientX - rSel.left) / rSel.width);
    return start + f * ctx.flow.SELECT_MS - ctx.flow.SELECT_MS;
  }
  if (clientX >= rRes.left) {
    const f = clamp01((clientX - rRes.left) / rRes.width);
    return s.durationMs + f * ctx.flow.RESULTS_MS;
  }
  const r = chartSeg.getBoundingClientRect();
  const f = clamp01((clientX - r.left) / r.width);
  return chartAtPlayed(start + f * playSpan(s), s.skipPlan);
}

function onPointerDown(e) {
  if (dragging) return; // 多指第二次按下不得重入 scrubStart
  if (!ctx.store.get().open || e.button !== 0) return;
  bar.setPointerCapture(e.pointerId);
  dragging = true;
  ctx.transport.scrubStart(); // 一次暂停、冻结时钟（legacy 契约）
  ctx.transport.scrubMove(msAtX(e.clientX));
}

function onPointerMove(e) {
  if (!dragging) return;
  ctx.transport.scrubMove(msAtX(e.clientX));
}

function onPointerUp(e) {
  if (!dragging) return;
  dragging = false;
  try {
    bar.releasePointerCapture(e.pointerId);
  } catch { /* pointer already gone */ }
  ctx.transport.scrubEnd(msAtX(e.clientX)); // 拖拽前在播则续播（契约）
}

function onPointerCancel(e) {
  if (!dragging) return;
  dragging = false;
  try {
    bar.releasePointerCapture(e.pointerId);
  } catch { /* pointer already gone */ }
  ctx.transport.scrubEnd(ctx.store.get().nowMs, false); // 取消不续播
}

export default {
  id: 'timeline',
  init(ctxRef) {
    ctx = ctxRef;
    bar = $('stagebar');
    chartSeg = bar.querySelector('[data-seg="chart"]');
    selectSeg = bar.querySelector('[data-seg="select"]');
    resultsSeg = bar.querySelector('[data-seg="results"]');
    fill = $('stagebar-fill');
    head = $('stagebar-head');
    label = $('time-label');
    bar.addEventListener('pointerdown', onPointerDown);
    bar.addEventListener('pointermove', onPointerMove);
    bar.addEventListener('pointerup', onPointerUp);
    bar.addEventListener('pointercancel', onPointerCancel);
  },
  onState(s) {
    // 段宽按真实时间比例（游玩段变化即重排：倍率重建/换图/音频长度截短）。
    const durChanged = s.durationMs !== lastDur || s.playStartMs !== lastStart || s.skipPlan !== lastPlan;
    if (durChanged) {
      lastDur = s.durationMs;
      lastStart = s.playStartMs;
      lastPlan = s.skipPlan;
      const total = span();
      selectSeg.style.flex = `0 0 ${(ctx.flow.SELECT_MS / total) * 100}%`;
      chartSeg.style.flex = `0 0 ${(playSpan(s) / total) * 100}%`;
      resultsSeg.style.flex = `0 0 ${(ctx.flow.RESULTS_MS / total) * 100}%`;
    }
    if (s.open !== lastOpen) {
      lastOpen = s.open;
      bar.classList.toggle('is-disabled', !s.open);
    }
    if (s.nowMs !== lastNow || durChanged) {
      lastNow = s.nowMs;
      const played = playedMs(s.nowMs, s.skipPlan);
      const pct = Math.min(
        100,
        Math.max(0, ((played - s.playStartMs + ctx.flow.SELECT_MS) / span()) * 100),
      );
      fill.style.width = `${pct}%`;
      head.style.left = `${pct}%`;
      // 读数走全片时间轴：当前 = 距选曲段起点的时长（选曲起点=0:00），总时长 =
      // 选曲+谱面+结算（用户裁定：结算段内进度不得越过总时长）。
      label.textContent = s.open
        ? `${fmtTime(played - s.playStartMs + ctx.flow.SELECT_MS)} / ${fmtTime(span())}`
        : '—'; // 空会话不显示占位时长（实机小病清单）
    }
  },
};
