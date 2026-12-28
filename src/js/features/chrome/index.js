// Hot-zone chrome (docs/dev/frontend.md §3; region-gated).
// Three floating widgets, all hidden by default so nothing covers the
// picture:
//   dock          — bottom band (BOTTOM_BAND px);
//   info wedge    — top-left: the wedge's own box grown by ZONE_PAD px;
//                   also shown for INTRO_MS once a session has loaded;
//   replay panel  — right edge (RIGHT_BAND px); its pin keeps it up.
// A widget shows while the cursor is in its zone and has moved within
// IDLE_MS, or while the cursor / keyboard focus is on the widget itself.
// Shift+Tab (core/keys) shows all three until pressed again.
// Pins: the settings panel open or the timeline being dragged keep the dock
// up; while the settings panel is open the wedge stays away (same corner).
// ctx.chrome.hold(names) keeps widgets up for the first-run guide
// (features/guide).
// The settings panel itself shows only while open.
// prefers-reduced-motion: transitions are disabled globally (tokens.css).

import { $ } from '../../core/dom.js';
import store from '../../core/store.js';
import { sessionRebuildActive } from '../../core/session-gate.js';

const IDLE_MS = 2500;
const INTRO_MS = 3000;
const BOTTOM_BAND = 150;
const RIGHT_BAND = 40;
const ZONE_PAD = 40;

let drawer = null;
let widgets = null; // { dock, wedge, panel }: elements
let pinBtn = null;
let infoToggle;
let infoObjects;
let infoPack;
let saveButton;
let lastSaved = null;
let lastMoveAt = Date.now();
let inWindow = true;
let cursor = { x: -1, y: -1 };
let showAll = false;
let pinned = false;
let held = []; // widgets the first-run guide keeps up
let panelUntil = 0;
let introUntil = 0;
let introPending = false; // a session opened; start the window once it has loaded
let lastSessionKey = null;
let lastLocale = null;
const hovered = { dock: false, wedge: false, panel: false };
const lastShown = { dock: null, wedge: null, panel: null };

// The wedge's layout box (offset* ignores the slide-out transform).
function inWedgeZone() {
  const w = widgets.wedge;
  return cursor.x <= w.offsetLeft + w.offsetWidth + ZONE_PAD
    && cursor.y <= w.offsetTop + w.offsetHeight + ZONE_PAD;
}

function expandObjects(expanded) {
  infoToggle.setAttribute('aria-expanded', String(expanded));
  infoObjects.hidden = !expanded;
  infoPack.hidden = !expanded || !store.get().tempId;
}

function evaluate() {
  const s = store.get();
  if (introPending && !sessionRebuildActive()) {
    introPending = false;
    introUntil = Date.now() + INTRO_MS;
  }
  const fresh = inWindow && Date.now() - lastMoveAt < IDLE_MS;
  // Keyboard focus only: a mouse-used slider keeps focus but must not pin.
  const focus = (key) => !!widgets[key].querySelector(':focus-visible');
  const want = {
    dock: showAll || held.includes('dock') || s.drawerOpen || s.scrubbing || hovered.dock || focus('dock')
      || (fresh && cursor.y > window.innerHeight - BOTTOM_BAND),
    wedge: !!s.open && !s.drawerOpen && (showAll || held.includes('wedge') || hovered.wedge || focus('wedge')
      || Date.now() < introUntil || (fresh && inWedgeZone())),
    panel: showAll || Date.now() < panelUntil || held.includes('panel') || pinned || hovered.panel || focus('panel')
      || (fresh && cursor.x > window.innerWidth - RIGHT_BAND),
  };
  for (const key of Object.keys(want)) {
    if (want[key] === lastShown[key]) continue;
    lastShown[key] = want[key];
    if (key === 'wedge' && !want[key]) expandObjects(false);
    widgets[key].classList.toggle('is-shown', want[key]);
  }
  drawer.classList.toggle('is-shown', !!s.drawerOpen);
}

function setPinned(next) {
  pinned = next;
  pinBtn.setAttribute('aria-pressed', String(pinned));
  refreshLabels();
  evaluate();
}

function refreshLabels() {
  const label = window.I18N.t(pinned ? 'panel.unpin' : 'panel.pin');
  pinBtn.title = label;
  pinBtn.setAttribute('aria-label', label);
}

export default {
  id: 'chrome',
  init(ctx) {
    drawer = $('drawer');
    widgets = { dock: $('dock'), wedge: $('info-wedge'), panel: $('replay-panel') };
    infoToggle = $('info-toggle');
    infoObjects = $('info-objects');
    infoPack = $('info-pack');
    saveButton = $('info-save');
    saveButton.addEventListener('click', async () => {
      saveButton.disabled = true;
      try {
        await ctx.import.saveBeatmap();
      } finally {
        saveButton.disabled = false;
      }
    });
    infoToggle.addEventListener('click', (event) => {
      expandObjects(infoObjects.hidden);
      if (event.detail) infoToggle.blur(); // Pointer clicks leave Space for playback.
    });
    pinBtn = $('panel-pin');
    refreshLabels();
    document.documentElement.addEventListener('mousemove', (e) => {
      lastMoveAt = Date.now();
      inWindow = true;
      cursor = { x: e.clientX, y: e.clientY };
      evaluate();
    });
    document.documentElement.addEventListener('mouseleave', () => {
      inWindow = false;
      evaluate();
    });
    // Cursor ON a widget pins it (never fades under the pointer).
    for (const [key, node] of Object.entries(widgets)) {
      node.addEventListener('mouseenter', () => { hovered[key] = true; evaluate(); });
      node.addEventListener('mouseleave', () => { hovered[key] = false; evaluate(); });
      node.addEventListener('focusin', evaluate);
      node.addEventListener('focusout', () => setTimeout(evaluate, 0));
    }
    pinBtn.addEventListener('click', () => {
      setPinned(!pinned);
      pinBtn.blur(); // keep Space = play/pause
    });
    ctx.chrome = {
      revealPanel() {
        panelUntil = Date.now() + INTRO_MS;
        evaluate();
      },
      toggleAll() {
        showAll = !showAll;
        evaluate();
      },
      hold(names) {
        held = names;
        evaluate();
      },
    };
    // Idle fade with no mouse movement and no frame-driven store broadcasts
    // (paused): this 1 Hz tick lets the 2.5 s rule and the intro window end.
    setInterval(evaluate, 1000);
  },
  onState(s) {
    // Tab can reveal the wedge only when there is a visible session to inspect.
    const inert = !s.open || s.drawerOpen;
    if (widgets.wedge.inert !== inert) widgets.wedge.inert = inert;
    // A newly opened session shows its info for a moment
    // (docs/dev/frontend.md §4) — timed from the end of the
    // load (the session gate), not from `open` flipping.
    const sessionKey = s.open ? `${s.sessionKind}|${s.osrPath}|${s.chartPath}|${s.replayChartPath}|${s.tempId}|${s.title}|${s.version}` : null;
    if (lastSaved !== s.tempSaved) {
      lastSaved = s.tempSaved;
      $('info-temporary').hidden = saveButton.hidden = s.tempSaved;
      $('info-saved').hidden = !s.tempSaved;
    }
    if (sessionKey !== lastSessionKey) {
      lastSessionKey = sessionKey;
      expandObjects(false);
      if (sessionKey) introPending = true;
    }
    if (s.locale !== lastLocale) {
      lastLocale = s.locale;
      refreshLabels();
    }
    evaluate();
  },
};
