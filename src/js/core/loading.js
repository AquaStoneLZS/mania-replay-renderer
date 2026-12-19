// Staged progress card shown while a replay / chart session loads.
//
// The backend reports no fine-grained progress, so callers announce coarse
// stages (stepLoading(fraction, detailKey)). Between stages the bar creeps
// slowly toward — but never reaches — a ceiling just above the last target,
// so it never looks frozen. While the card is up the empty-state drop hint
// is suppressed (class `drop-hint--loading`); on failure it comes back.

const card = document.getElementById('load-card');
const titleEl = document.getElementById('load-title');
const fillEl = document.getElementById('load-bar-fill');
const detailEl = document.getElementById('load-detail');
const dropHint = document.getElementById('drop-hint');

const EASE_TO_TARGET = 0.12; // per frame, chase the announced stage
const CREEP = 0.004; // per frame, drift toward the ceiling afterwards
const CREEP_SPAN = 0.2; // how far past the target the creep may go
const CREEP_MAX = 0.95; // the creep never passes this
const FADE_MS = 250;
// Reduced motion: no per-frame easing or creep — the bar jumps to each stage.
const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');

let active = false;
let finishing = false;
let current = 0;
let target = 0;
let raf = 0;
let hideTimer = 0;

function paint() {
  const pct = Math.round(current * 100);
  fillEl.style.width = `${(current * 100).toFixed(2)}%`;
  card.setAttribute('aria-valuenow', String(pct));
}

function tick() {
  raf = 0;
  if (!active) return;
  if (finishing) {
    current = reducedMotion.matches ? 1 : current + (1 - current) * 0.3;
    if (current > 0.999) {
      current = 1;
      paint();
      hideTimer = window.setTimeout(hide, FADE_MS);
      card.classList.remove('is-shown');
      return;
    }
  } else if (reducedMotion.matches) {
    current = target;
    paint();
    return; // no loop: the next stepLoading/finishLoading repaints
  } else if (target - current > 0.005) {
    // Proportional easing never quite lands on the target; once close
    // enough, hand over to the creep below.
    current += (target - current) * EASE_TO_TARGET;
  } else {
    const ceiling = Math.min(CREEP_MAX, target + CREEP_SPAN);
    current += Math.max(0, ceiling - current) * CREEP;
  }
  paint();
  raf = requestAnimationFrame(tick);
}

function hide() {
  hideTimer = 0;
  active = false;
  finishing = false;
  card.hidden = true;
  card.classList.remove('is-shown');
  dropHint.classList.remove('drop-hint--loading');
}

function setDetail(detailKey) {
  detailEl.textContent = detailKey ? window.I18N.t(detailKey) : '';
}

export function isLoading() {
  return active;
}

// Show the card (or just retitle it when already active) and reset the bar.
export function startLoading(titleKey) {
  window.clearTimeout(hideTimer);
  hideTimer = 0;
  titleEl.textContent = window.I18N.t(titleKey);
  active = true;
  finishing = false;
  current = 0;
  target = 0;
  setDetail('');
  paint();
  dropHint.classList.add('drop-hint--loading');
  card.hidden = false;
  requestAnimationFrame(() => {
    if (active && !finishing) card.classList.add('is-shown');
  });
  if (!raf) raf = requestAnimationFrame(tick);
}

// Announce a stage: the bar eases to `fraction` (0..1) and shows the detail.
export function stepLoading(fraction, detailKey) {
  if (!active || finishing) return;
  target = Math.max(target, Math.min(1, fraction));
  setDetail(detailKey);
  if (!raf) raf = requestAnimationFrame(tick);
}

// Run the bar to 100%, show the "done" detail, then fade the card out.
export function finishLoading() {
  if (!active || finishing) return;
  finishing = true;
  setDetail('load.stage.done');
  if (!raf) raf = requestAnimationFrame(tick);
}

// Hide at once; the error itself is surfaced elsewhere (toast).
export function failLoading() {
  if (!active) return;
  window.clearTimeout(hideTimer);
  if (raf) cancelAnimationFrame(raf);
  raf = 0;
  hide();
}
