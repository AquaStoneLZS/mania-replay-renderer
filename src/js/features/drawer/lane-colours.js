import { $, el } from '../../core/dom.js';
import { errorMessage, saveConfig } from '../../core/ipc.js';
import { applyLaneColours, getSession } from '../../core/loop.js';
import store, { effectiveBgBrightness } from '../../core/store.js';

let mode, picker, opacity, channels, buttons;
let selected = 0;
let skin = [];
let session, lastPalette, lastMode, lastLocale, lastBrightness, lastRevision;
let redrawTimer;

function colourAt(palette, index) {
  if (palette.mode === 'uniform') return palette.uniform;
  if (palette.mode === 'individual') return palette.individual[skin.length]?.[index] ?? skin[index];
  return skin[index];
}

function laneButton(_, index) {
  return el('button', {
    type: 'button',
    class: 'qs-btn',
    text: index + 1,
    onclick() {
      selected = index;
      render(store.get());
    },
  });
}

function renderLanes(palette, t) {
  const label = i => t('lane.current', { keys: skin.length, n: i + 1 });
  $('lane-current').textContent = label(selected);
  $('lane-reset').disabled = !palette.individual[skin.length]?.[selected];
  if (buttons.children.length !== skin.length) {
    buttons.style.setProperty('--lane-count', Math.min(8, skin.length));
    buttons.replaceChildren(...skin.map(laneButton));
  }
  skin.forEach((_, i) => {
    const button = buttons.children[i];
    const [r, g, b, a] = colourAt(palette, i);
    button.style.setProperty('--lane-colour', `rgba(${r}, ${g}, ${b}, ${a / 255})`);
    button.setAttribute('aria-pressed', String(i === selected));
    button.setAttribute('aria-label', label(i));
    button.title = `${label(i)} · RGBA(${r}, ${g}, ${b}, ${a})`;
  });
}

function laneHint(s) {
  const palette = s.laneColours;
  if (palette.mode === 'individual' && !skin.length) return 'lane.empty';
  if (effectiveBgBrightness(s) > 0) return null;
  const transparent = palette.mode === 'uniform'
    ? palette.uniform[3] < 255
    : skin.some((_, i) => colourAt(palette, i)[3] < 255);
  return transparent ? 'lane.dim' : null;
}

function render(s) {
  const t = window.I18N.t;
  const palette = s.laneColours;
  const individual = palette.mode === 'individual';
  const empty = individual && !skin.length;
  mode.value = palette.mode;
  $('lane-editor').hidden = palette.mode === 'skin' || empty;
  $('lane-selection').hidden = !individual;
  const hint = laneHint(s);
  $('lane-hint').hidden = !hint;
  $('lane-hint').textContent = hint ? t(hint) : '';
  if ($('lane-editor').hidden) return;

  if (individual) renderLanes(palette, t);
  const colour = colourAt(palette, selected);
  const hex = '#' + colour.slice(0, 3).map(c => c.toString(16).padStart(2, '0')).join('');
  picker.setAttribute('aria-label', t('lane.picker'));
  if (picker.value !== hex) picker.value = hex;
  channels.forEach((field, i) => {
    if (field.valueAsNumber !== colour[i]) field.value = colour[i];
  });
  opacity.value = colour[3];
  $('lane-opacity-value').value = Math.round(colour[3] * 100 / 255) + '%';
}

function redraw() {
  redrawTimer = null;
  applyLaneColours();
}

function commit() {
  clearTimeout(redrawTimer);
  redraw();
  void saveConfig({ lane_colours: store.get().laneColours })
    .catch(error => store.setStatus(errorMessage(error)));
}

function edit(colour) {
  const palette = store.get().laneColours;
  if (palette.mode === 'uniform') {
    store.set({ laneColours: { ...palette, uniform: colour } });
  } else {
    const lanes = skin.map((_, i) => palette.individual[skin.length]?.[i] ?? null);
    lanes[selected] = colour;
    const individual = { ...palette.individual, [skin.length]: lanes };
    store.set({ laneColours: { ...palette, individual } });
  }
  redrawTimer ??= setTimeout(redraw, 100);
}

function updateColour({ target: input }) {
  const colour = [...colourAt(store.get().laneColours, selected)];
  if (input === picker) {
    const rgb = input.value.slice(1).match(/../g).map(h => parseInt(h, 16));
    edit([...rgb, colour[3]]);
    return;
  }
  if (!Number.isFinite(input.valueAsNumber)) return;
  const channel = input === opacity ? 3 : channels.indexOf(input);
  colour[channel] = Math.min(255, Math.max(0, Math.round(input.valueAsNumber)));
  edit(colour);
}

function readSkin(next, s) {
  const bytes = next?.skinLaneColours(s.renderMode === 'lazer') ?? [];
  skin = Array.from({ length: bytes.length / 4 }, (_, i) => Array.from(bytes.slice(i * 4, i * 4 + 4)));
  if (session !== next || selected >= skin.length) selected = 0;
  session = next;
  lastMode = s.renderMode;
  lastRevision = s.lazerSceneRevision;
}

export default {
  id: 'lane-colours',
  init() {
    mode = $('lane-mode');
    picker = $('lane-picker');
    opacity = $('lane-opacity');
    channels = ['r', 'g', 'b', 'a'].map(c => $('lane-' + c));
    buttons = $('lane-buttons');
    mode.addEventListener('change', () => {
      store.set({ laneColours: { ...store.get().laneColours, mode: mode.value } });
      commit();
    });
    $('lane-reset').addEventListener('click', () => {
      edit(null);
      commit();
    });
    for (const input of [picker, opacity, ...channels]) {
      input.addEventListener('input', updateColour);
      input.addEventListener('change', commit);
      input.addEventListener('blur', () => render(store.get()));
    }
  },
  onState(s) {
    const next = getSession();
    const brightness = effectiveBgBrightness(s);
    const skinChanged = session !== next || lastMode !== s.renderMode || lastRevision !== s.lazerSceneRevision;
    if (!skinChanged && lastPalette === s.laneColours && lastLocale === s.locale && lastBrightness === brightness) return;
    if (skinChanged) readSkin(next, s);
    lastPalette = s.laneColours;
    lastLocale = s.locale;
    lastBrightness = brightness;
    render(s);
  },
};
