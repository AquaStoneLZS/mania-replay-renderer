// Stage bar：成片时间轴——选曲 4.2s | 谱面弹性 | 结算
// 6.5s，段宽按真实时间比例（游玩段 [playStartMs, durationMs) 变化即重排）。
// 播放头走全程；拖拽 = 统一 scrub（三段各自映射回歌曲轴 nowMs：游玩段起点
// 之前 = 选曲段 / 游玩段 / 段尾之后 = 结算），
// 拖拽结束的续播语义仍走 transport 契约（scrubStart/Move/End）；选曲段
// 无卸载语义（渲染场景即选曲屏）。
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
let lastRate = null;
let lastIntro = null;
let lastOutro = null;
let lastOpen = null;
let drag = null;

// m:ss —— 分钟不补零、秒补零；负时刻显示 0:00 基准。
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
  if (drag || !ctx.store.get().open || e.button !== 0) return;
  bar.setPointerCapture(e.pointerId);
  drag = { pointerId: e.pointerId, clientX: e.clientX, frame: null };
  ctx.transport.scrubStart(); // 一次暂停、冻结时钟（scrub 契约）
  ctx.transport.scrubMove(msAtX(e.clientX));
}

function onPointerMove(e) {
  if (!drag || drag.pointerId !== e.pointerId) return;
  // Sample only the latest position before paint. A backward seek may
  // replay the entire judgement history up to the requested time.
  const current = drag;
  current.clientX = e.clientX;
  if (current.frame !== null) return;
  current.frame = requestAnimationFrame(() => {
    if (drag !== current) return;
    current.frame = null;
    ctx.transport.scrubMove(msAtX(current.clientX));
  });
}

function releaseDrag() {
  const { pointerId, frame } = drag;
  drag = null;
  if (frame !== null) cancelAnimationFrame(frame);
  try {
    bar.releasePointerCapture(pointerId);
  } catch { /* pointer already gone */ }
}

function onPointerEnd(e) {
  if (!drag || drag.pointerId !== e.pointerId) return;
  releaseDrag();
  const released = e.type === 'pointerup';
  ctx.transport.scrubEnd(released ? msAtX(e.clientX) : ctx.store.get().nowMs, released);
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
    bar.addEventListener('pointerup', onPointerEnd);
    bar.addEventListener('pointercancel', onPointerEnd);
    bar.addEventListener('lostpointercapture', onPointerEnd);
  },
  onState(s) {
    // A replacement session clears scrubbing even when the chart is unchanged.
    if (drag && (!s.open || !s.scrubbing)) {
      releaseDrag();
      if (s.scrubbing) ctx.store.set({ scrubbing: false });
    }
    // 段宽按真实时间比例（游玩段变化即重排：倍率重建/换图/音频长度截短）。
    const durChanged = s.durationMs !== lastDur || s.playStartMs !== lastStart || s.skipPlan !== lastPlan
      || s.rate !== lastRate || ctx.flow.SELECT_MS !== lastIntro || ctx.flow.RESULTS_MS !== lastOutro;
    if (durChanged) {
      lastDur = s.durationMs;
      lastStart = s.playStartMs;
      lastPlan = s.skipPlan;
      lastRate = s.rate;
      lastIntro = ctx.flow.SELECT_MS;
      lastOutro = ctx.flow.RESULTS_MS;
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
      // 选曲+谱面+结算（结算段内进度不得越过总时长）。
      const text = s.open
        ? `${fmtTime((played - s.playStartMs + ctx.flow.SELECT_MS) / s.rate)} / ${fmtTime(span() / s.rate)}`
        : '—'; // 空会话不显示占位时长
      if (label.textContent !== text) label.textContent = text;
    }
  },
};
