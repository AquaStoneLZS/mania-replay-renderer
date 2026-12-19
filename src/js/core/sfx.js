// Interface sounds: lazer's own UI samples, read once from the local lazer
// install (`lazer_ui_samples`, never bundled: osu-resources is CC-BY-NC);
// silent without lazer or with the setting off. Own AudioContext, so the
// sounds never reach the replay's audio graph or an export.
//
// Delegated, like lazer's HoverClickSounds on every clickable (lazer source
// osu.Game/Graphics/UserInterface/HoverSounds.cs, HoverClickSounds.cs,
// HoverSampleDebounceComponent.cs, HoverSampleSet.cs, OsuTextBox.cs;
// osu.Game/Audio/SamplePlaybackHelper.cs):
// - hover plays `UI/{set}-hover`, click `UI/{set}-select`, each falling back
//   to the `default` set; pitch varies ±2% (hover) / ±1% (click); hovers are
//   debounced 20 ms (OsuGameBase.SAMPLE_DEBOUNCE_TIME) and skipped while a
//   mouse button is held.
// - a control's set: `data-sfx` on it or an ancestor, else by kind (dock
//   buttons `button`, settings rail `button-sidebar`, tabs `tabselect`).
//   `data-sfx="silent"` keeps the hover but leaves the click to its module
//   (it plays a more specific sample); `data-sfx="off"` mutes both.
// - checkboxes play check-on/off, selects dropdown-open/close, text fields
//   Keyboard/key-press-1..4 (random, ±2%) and key-delete, debounced 15 ms.

import store from './store.js';
import { invoke, unwrap } from './ipc.js';

const HOVER_DEBOUNCE_MS = 20;
const TYPE_DEBOUNCE_MS = 15;
const CLICKABLE = 'button, [role="button"], [role="tab"], a[href], summary';

let audio = null;
let gain = null;
const buffers = new Map(); // name -> AudioBuffer
let lastHover = null;
let lastHoverAt = -Infinity;
let lastTypeAt = -Infinity;

function context() {
  if (!audio) {
    audio = new AudioContext();
    gain = audio.createGain();
    gain.connect(audio.destination);
    applyVolume(store.get());
  }
  return audio;
}

function applyVolume(s) {
  if (gain) gain.gain.value = s.uiSounds ? s.uiVolume : 0;
}

function b64ToBytes(b64) {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
  return bytes;
}

// Play a lazer UI sample by name (e.g. "UI/overlay-pop-in"); `pitch` is
// the random variation (0.02 = 0.98..1.02). No-op when it is missing or
// the sounds are off.
export function play(name, pitch = 0) {
  const s = store.get();
  const buffer = buffers.get(name);
  if (!buffer || !s.uiSounds || s.uiVolume <= 0) return;
  const ctx = context();
  // Not yet allowed to play (no user gesture so far): drop the sound rather
  // than queue it on a stopped clock, where it would burst out later.
  if (ctx.state !== 'running') {
    void ctx.resume();
    return;
  }
  const src = ctx.createBufferSource();
  src.buffer = buffer;
  if (pitch) src.playbackRate.value = 1 - pitch + Math.random() * 2 * pitch;
  src.connect(gain);
  src.start();
}

function setOf(node) {
  const tagged = node.closest('[data-sfx]');
  if (tagged) return tagged.dataset.sfx;
  if (node.matches('.dock-btn, .dock-export')) return 'button';
  if (node.closest('.drawer-tabs')) return 'button-sidebar';
  if (node.matches('[role="tab"]')) return 'tabselect';
  return 'default';
}

function playSet(set, kind, pitch) {
  const name = `UI/${set}-${kind}`;
  play(buffers.has(name) ? name : `UI/default-${kind}`, pitch);
}

function clickable(target) {
  const node = target instanceof Element ? target.closest(CLICKABLE) : null;
  if (!node || node.disabled || node.getAttribute('aria-disabled') === 'true') return null;
  return node;
}

function onPointerOver(e) {
  const node = clickable(e.target);
  if (node === lastHover) return;
  lastHover = node;
  if (!node || e.buttons !== 0) return;
  const set = setOf(node);
  if (set === 'off') return;
  const now = performance.now();
  if (now - lastHoverAt < HOVER_DEBOUNCE_MS) return;
  lastHoverAt = now;
  playSet(set === 'silent' ? 'default' : set, 'hover', 0.02);
}

function onClick(e) {
  if (e.button !== 0) return;
  const node = clickable(e.target);
  if (!node) return;
  const set = setOf(node);
  if (set === 'off' || set === 'silent') return;
  playSet(set, 'select', 0.01);
}

function onChange(e) {
  const t = e.target;
  if (t instanceof HTMLInputElement && t.type === 'checkbox') play(t.checked ? 'UI/check-on' : 'UI/check-off');
  else if (t instanceof HTMLSelectElement) play('UI/dropdown-close');
}

function onPointerDown(e) {
  if (e.button === 0 && e.target instanceof HTMLSelectElement && !e.target.disabled) play('UI/dropdown-open');
}

function onInput(e) {
  const t = e.target;
  if (!(t instanceof HTMLInputElement) || !['text', 'search', 'number'].includes(t.type)) return;
  const now = performance.now();
  if (now - lastTypeAt < TYPE_DEBOUNCE_MS) return;
  lastTypeAt = now;
  if (String(e.inputType).startsWith('delete')) play('Keyboard/key-delete', 0.02);
  else play(`Keyboard/key-press-${1 + Math.floor(Math.random() * 4)}`, 0.02);
}

async function loadSamples() {
  try {
    const { samples } = unwrap(await invoke('lazer_ui_samples'));
    const ctx = context();
    await Promise.all(Object.entries(samples || {}).map(async ([name, b64]) => {
      try {
        buffers.set(name, await ctx.decodeAudioData(b64ToBytes(b64).buffer));
      } catch {
        /* an undecodable sample stays silent */
      }
    }));
  } catch {
    /* no lazer / backend error: the interface stays silent */
  }
}

export default {
  id: 'sfx',
  init() {
    document.addEventListener('pointerover', onPointerOver);
    // Capture: a handler may disable the control during the click (export's
    // start button does), which would hide it from a bubbling listener.
    document.addEventListener('click', onClick, true);
    document.addEventListener('change', onChange);
    document.addEventListener('pointerdown', onPointerDown);
    document.addEventListener('input', onInput);
    // WebView2 starts an AudioContext suspended until a user gesture.
    window.addEventListener('pointerdown', () => { if (audio?.state === 'suspended') void audio.resume(); }, { capture: true });
    void loadSamples();
  },
  onState(s) {
    applyVolume(s);
  },
};
