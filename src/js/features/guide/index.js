// First-run guide (docs/dev/frontend.md §20): starts once the first session
// has loaded and walks through the dock, the replay panel, the skins page and
// the export button. Each step dims the window except the controls it is
// about; the card next to them says what each one does. Settings → General has a
// button that starts it again.
//
// The lit controls work while the guide is up (steps marked `locked` only
// show them), so while it runs one rAF loop follows whatever happens: it
// hides the guide while a session loads or a skin is applied, moves on when
// the user opens or closes the settings panel, ends when the export dialog
// opens, and keeps the holes on their controls as panels slide and resize.
//
// config `guide_done`: false = waiting for the first session, true = seen or
// skipped. Unset is a new user only while nothing else is saved either, so
// an update from an earlier version never starts the guide.

import { el, $ } from '../../core/dom.js';
import store from '../../core/store.js';
import { errorMessage, saveConfig } from '../../core/ipc.js';
import { sessionRebuildActive } from '../../core/session-gate.js';
import { isLoading } from '../../core/loading.js';

const PAD = 6; // px a hole reaches past its controls
const RADIUS = 8; // px, hole corners (.guide-ring has the same)
const GAP = 16; // px between a hole and the card (the arrow sits in it)
const MARGIN = 12; // px the card keeps from the window edges
const ARROW_INSET = 24; // px the arrow keeps from the card's corners

// holes: selectors, one hole around everything a selector matches.
// pad: instead of PAD, for controls that touch other ones.
// side: where the card goes from the first hole (none = window centre).
// rows: [name key, text key, ...elements whose icon to show]; a text key may
// be a function of the store state.
const STEPS = [
  {
    title: 'guide.panels.title',
    hold: ['dock', 'panel', 'wedge'],
    holes: ['#dock', '#replay-panel', '#info-wedge'],
    locked: true,
    rows: [
      ['guide.panels.dock', 'guide.panels.dockText'],
      ['guide.panels.panel', 'guide.panels.panelText'],
      ['guide.panels.info', 'guide.panels.infoText'],
      ['guide.panels.all', 'guide.panels.allText'],
    ],
  },
  {
    title: 'guide.timeline.title',
    hold: ['dock'],
    holes: ['#stagebar'],
    side: 'above',
    rows: [
      ['guide.timeline.select', 'guide.timeline.selectText'],
      ['guide.timeline.play', 'guide.timeline.playText'],
      ['guide.timeline.results', 'guide.timeline.resultsText'],
    ],
  },
  {
    title: 'guide.transport.title',
    hold: ['dock'],
    holes: ['#seek-back-btn, #loop-btn'],
    side: 'above',
    rows: [
      ['guide.transport.seek', 'guide.transport.seekText', '#seek-back-btn', '#seek-fwd-btn'],
      ['guide.transport.play', 'guide.transport.playText', '#play-btn'],
      ['guide.transport.volume', 'guide.transport.volumeText', '#mute-btn'],
      ['dock.loop', 'guide.transport.loopText', '#loop-btn'],
    ],
  },
  {
    title: 'guide.files.title',
    hold: ['dock'],
    holes: ['#dock-open-btn, #drawer-toggle'],
    side: 'above',
    locked: true,
    rows: [
      ['dock.open', 'guide.files.openText', '#dock-open-btn'],
      ['recent.dock', 'guide.files.recentText', '#dock-recent-btn'],
      ['settings.title', 'guide.files.settingsText', '#drawer-toggle'],
    ],
  },
  {
    title: 'guide.tune.title',
    hold: ['panel'],
    holes: ['#replay-panel > .replay-panel-head, #replay-panel > .panel-field'],
    side: 'left',
    rows: [
      ['panel.pin', 'guide.tune.pinText', '#panel-pin'],
      ['meta.scroll', 'guide.tune.scrollText'],
      ['background.dim', 'guide.tune.dimText'],
    ],
  },
  {
    title: 'guide.look.title',
    hold: ['panel'],
    holes: ['#replay-panel > .panel-row'],
    side: 'left',
    rows: [
      ['meta.skin', 'guide.look.skinText'],
      ['scoremode.title', 'guide.look.scoreText'],
      ['meter.title', 'guide.look.meterText'],
      ['progress.title', 'guide.look.progressText'],
    ],
  },
  {
    title: 'guide.skins.title',
    hold: ['dock'],
    drawer: 'skins',
    holes: ['.drawer-body, #skin-apply-bar:not([hidden])'],
    pad: 0,
    side: 'right',
    rows: [
      ['guide.skins.default', (s) => (s.renderMode === 'lazer' ? 'guide.skins.defaultLazerText' : 'guide.skins.defaultText')],
      ['guide.skins.enable', 'guide.skins.enableText'],
      ['skins.apply', 'guide.skins.applyText'],
    ],
  },
  {
    title: 'guide.export.title',
    hold: ['dock'],
    holes: ['#export-btn'],
    side: 'above',
    rows: [
      ['export.label', 'guide.export.exportText', '#export-btn'],
      ['guide.export.progress', 'guide.export.progressText'],
      ['guide.export.again', 'guide.export.againText'],
    ],
  },
];
const DRAWER_STEP = STEPS.findIndex((step) => step.drawer);

let ctx = null;
let root = null;
let scrim = null;
let ringsEl = null;
let card = null;
let arrow = null;
let titleEl = null;
let countEl = null;
let rowsEl = null;
let skipBtn = null;
let prevBtn = null;
let nextBtn = null;
let pending = false; // start with the next (or the open) session
let running = false;
let index = -1; // step on screen; -1 = waiting for the session to load
let lastLayout = '';

const t = (key) => window.I18N.t(key);

// --- layout -------------------------------------------------------------------

// The box around everything `selector` matches, padded and kept in the window.
function holeOf(selector, pad) {
  const boxes = [...document.querySelectorAll(selector)].map((node) => node.getBoundingClientRect());
  const left = Math.max(0, Math.round(Math.min(...boxes.map((b) => b.left)) - pad));
  const top = Math.max(0, Math.round(Math.min(...boxes.map((b) => b.top)) - pad));
  const right = Math.min(window.innerWidth, Math.round(Math.max(...boxes.map((b) => b.right)) + pad));
  const bottom = Math.min(window.innerHeight, Math.round(Math.max(...boxes.map((b) => b.bottom)) + pad));
  return { left, top, width: Math.max(0, right - left), height: Math.max(0, bottom - top) };
}

// A hole as a rounded rectangle in path syntax.
function cutOf({ left, top, width, height }) {
  const r = Math.min(RADIUS, width / 2, height / 2);
  const arc = (dx, dy) => `a${r} ${r} 0 0 1 ${dx} ${dy}`;
  return `M${left + r} ${top}h${width - 2 * r}${arc(r, r)}v${height - 2 * r}${arc(-r, r)}`
    + `h${2 * r - width}${arc(-r, -r)}v${2 * r - height}${arc(r, -r)}Z`;
}

function layout() {
  const step = STEPS[index];
  const { innerWidth: w, innerHeight: h } = window;
  const cw = card.offsetWidth;
  const ch = card.offsetHeight;
  const holes = step.holes.map((selector) => holeOf(selector, step.pad ?? PAD));
  const key = JSON.stringify([index, w, h, cw, ch, holes]);
  if (key === lastLayout) return;
  lastLayout = key;
  // The clip also cuts the holes out of hit testing: clicks in them reach
  // the controls, clicks elsewhere stop at the scrim.
  const cuts = holes.map(cutOf).join('');
  scrim.style.clipPath = `path(evenodd, "M0 0H${w}V${h}H0Z${cuts}")`;
  holes.forEach((r, i) => {
    Object.assign(ringsEl.children[i].style, {
      left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px`,
    });
  });
  const at = holes[0];
  let x = (w - cw) / 2;
  let y = (h - ch) / 2;
  if (step.side === 'above') {
    x = at.left + (at.width - cw) / 2;
    y = at.top - GAP - ch;
  } else if (step.side) {
    x = step.side === 'left' ? at.left - GAP - cw : at.left + at.width + GAP;
    y = at.top;
  }
  const clamp = (v, low, high) => Math.round(Math.max(low, Math.min(high, v)));
  x = clamp(x, MARGIN, w - cw - MARGIN);
  y = clamp(y, MARGIN, h - ch - MARGIN);
  card.style.left = `${x}px`;
  card.style.top = `${y}px`;
  // The arrow points at the hole's middle; beside a tall hole, near its top.
  card.dataset.side = step.side ?? '';
  if (step.side === 'above') {
    arrow.style.left = `${clamp(at.left + at.width / 2 - x, ARROW_INSET, cw - ARROW_INSET)}px`;
    arrow.style.top = '';
  } else if (step.side) {
    arrow.style.left = '';
    arrow.style.top = `${clamp(at.top + Math.min(at.height / 2, ARROW_INSET + PAD) - y, ARROW_INSET, ch - ARROW_INSET)}px`;
  }
}

// --- steps --------------------------------------------------------------------

function render() {
  const step = STEPS[index];
  const s = store.get();
  titleEl.textContent = t(step.title);
  countEl.textContent = `${index + 1} / ${STEPS.length}`;
  rowsEl.replaceChildren(...step.rows.map(([name, text, ...icons]) => el('div', {}, [
    el('dt', {}, [
      ...icons.map((id) => document.querySelector(`${id} svg`).cloneNode(true)),
      el('span', { text: t(name) }),
    ]),
    el('dd', { text: t(typeof text === 'function' ? text(s) : text) }),
  ])));
  ringsEl.replaceChildren(...step.holes.map(() => el('div', { class: 'guide-ring' })));
  root.classList.toggle('is-locked', !!step.locked);
  const last = index === STEPS.length - 1;
  skipBtn.title = t('guide.skip');
  skipBtn.setAttribute('aria-label', skipBtn.title);
  prevBtn.hidden = index === 0;
  nextBtn.textContent = t(last ? 'guide.done' : 'guide.next');
  lastLayout = ''; // the rings are new
}

function show(next) {
  // A field of the step before must not keep the keys once it is covered.
  document.activeElement?.blur();
  index = next;
  const step = STEPS[index];
  render();
  ctx.chrome.hold(step.hold);
  // Closing the panel applies a pending skin draft (features/drawer).
  if (step.drawer) ctx.drawer.openTab(step.drawer);
  else ctx.drawer.close();
}

function next() {
  if (index === STEPS.length - 1) finish();
  else show(index + 1);
}

function skip() {
  const early = index < STEPS.length - 1;
  finish();
  if (early) store.setStatus(t('guide.skipped'));
}

function finish() {
  running = false;
  index = -1;
  root.hidden = true;
  ctx.chrome.hold([]);
  ctx.drawer.close();
  void saveConfig({ guide_done: true }).catch((e) => store.setStatus(errorMessage(e)));
}

function tick() {
  if (!running) return;
  const s = store.get();
  if (s.exporting && index >= 0) {
    finish(); // on to the export dialog: nothing left to show
    return;
  }
  const ready = s.open && !s.exporting && !sessionRebuildActive() && !isLoading();
  const wasHidden = root.hidden;
  root.hidden = !ready;
  if (ready) {
    if (index < 0) show(0);
    else if (s.drawerOpen !== !!STEPS[index].drawer) show(s.drawerOpen ? DRAWER_STEP : index + 1);
    else if (wasHidden) render(); // another replay may have changed the render mode
    layout();
  }
  requestAnimationFrame(tick);
}

function startIfPending(s) {
  if (!pending || running || !s.open) return;
  pending = false;
  running = true;
  requestAnimationFrame(tick);
}

// Esc skips, Enter goes on, Tab stays on the card's buttons (the covered
// controls must not get the focus); everything else keeps its usual meaning,
// so the shortcuts the cards mention can be tried. Capture phase, before
// core/keys.
function onKeyCapture(e) {
  if (index < 0 || root.hidden || e.isComposing) return;
  if (e.key === 'Tab') {
    e.preventDefault();
    e.stopPropagation();
    const buttons = [skipBtn, prevBtn, nextBtn].filter((btn) => !btn.hidden);
    const from = buttons.indexOf(document.activeElement);
    const to = e.shiftKey ? (from < 0 ? 0 : from) - 1 : from + 1;
    buttons.at(to % buttons.length).focus();
    return;
  }
  if (e.target instanceof Element && e.target.matches('select, input:not([type="range"], [type="checkbox"])')) return;
  if (e.key !== 'Escape' && (e.key !== 'Enter' || e.target instanceof HTMLButtonElement)) return;
  e.preventDefault();
  e.stopPropagation();
  if (e.repeat) return;
  if (e.key === 'Escape') skip();
  else next();
}

export default {
  id: 'guide',
  init(ctxRef) {
    ctx = ctxRef;
    root = $('guide');
    scrim = $('guide-scrim');
    ringsEl = $('guide-rings');
    card = $('guide-card');
    arrow = $('guide-arrow');
    titleEl = $('guide-title');
    countEl = $('guide-count');
    rowsEl = $('guide-rows');
    skipBtn = $('guide-skip');
    prevBtn = $('guide-prev');
    nextBtn = $('guide-next');
    // Clicked buttons release focus: Space stays play/pause
    // (docs/dev/frontend.md §14).
    const onClick = (btn, handler) => btn.addEventListener('click', () => {
      btn.blur();
      handler();
    });
    onClick(skipBtn, skip);
    onClick(prevBtn, () => show(index - 1));
    onClick(nextBtn, next);
    onClick($('guide-btn'), () => {
      ctx.drawer.close();
      pending = !running; // running = only hidden by a load, it comes back
      if (!store.get().open) store.setStatus(t('guide.waiting'));
      startIfPending(store.get());
    });
    // A press on the card is not a press outside the settings panel, which
    // would close it (features/drawer listens on document).
    root.addEventListener('mousedown', (e) => e.stopPropagation());
    window.addEventListener('keydown', onKeyCapture, true);
    ctx.guide = {
      // Start-up, with the config as it was before this run saved anything.
      restore(cfg) {
        const start = () => {
          pending = true;
          startIfPending(store.get());
        };
        if (cfg.guide_done === false) start();
        else if (Object.values(cfg).every((value) => value == null || value === false)) {
          // An unreadable config also loads as an empty one, but then it
          // cannot be saved either: not known to be a new user.
          saveConfig({ guide_done: false }).then(start, () => {});
        }
      },
    };
  },
  onState: startIfPending,
};
