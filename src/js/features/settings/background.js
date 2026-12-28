// The quick panel and display settings share a live value and one redraw timer.
import { $ } from '../../core/dom.js';
import { errorMessage, saveConfig } from '../../core/ipc.js';
import { applyBgBrightness } from '../../core/loop.js';
import { DEFAULT_BG_BRIGHTNESS, effectiveBgBrightness, normalizeBgBrightness } from '../../core/store.js';

let store;
let controls;
let timer = null;
let lastMode;
let lastBrightness;
let lastLocale;

function showDim(dim) {
  for (const { slider, value } of controls) {
    if (slider.value !== dim) slider.value = dim;
    value.textContent = `${dim}%`;
    slider.setAttribute('aria-valuetext', value.textContent);
  }
}

function apply(brightness, persist = false) {
  clearTimeout(timer);
  timer = null;
  const lazer = store.get().renderMode === 'lazer';
  const key = lazer ? 'lazerBgBrightness' : 'bgBrightness';
  if (store.get()[key] !== brightness) {
    store.set({ [key]: brightness });
    applyBgBrightness();
  }
  if (persist) {
    const patch = lazer ? { lazer_bg_brightness: brightness } : { bg_brightness: brightness };
    void saveConfig(patch).catch(error => store.setStatus(errorMessage(error)));
  }
}

function bind(prefix) {
  const slider = $(`${prefix}-slider`);
  const value = $(`${prefix}-value`);
  const reset = $(`${prefix}-reset`);
  const brightness = () => normalizeBgBrightness(1 - Number(slider.value) / 100);
  slider.addEventListener('input', () => {
    showDim(slider.value);
    if (store.get().renderMode === 'lazer') {
      apply(brightness());
    } else if (timer === null) {
      // Stable rebuilds and uploads the static stage. Throttle only that work.
      timer = setTimeout(() => apply(brightness()), 100);
    }
  });
  slider.addEventListener('change', () => apply(brightness(), true));
  slider.addEventListener('pointerup', () => slider.blur());
  reset.addEventListener('click', () => {
    apply(store.get().renderMode === 'lazer' ? null : DEFAULT_BG_BRIGHTNESS, true);
    reset.blur();
  });
  return { slider, value, reset };
}

export default {
  init(ctx) {
    store = ctx.store;
    controls = [bind('bg-dim'), bind('settings-bg-dim')];
    lastMode = null;
  },
  onState(s) {
    const changed = lastMode !== s.renderMode;
    if (changed) {
      // A pending stable redraw must never read the new mode's slider.
      clearTimeout(timer);
      timer = null;
    }
    const lazer = s.renderMode === 'lazer';
    if (changed || s.locale !== lastLocale) {
      lastMode = s.renderMode;
      lastLocale = s.locale;
      const label = window.I18N.t(lazer ? 'background.reset' : 'background.resetStable');
      for (const { reset } of controls) {
        reset.title = label;
        reset.setAttribute('aria-label', label);
      }
    }
    const atDefault = lazer ? s.lazerBgBrightness === null : s.bgBrightness === DEFAULT_BG_BRIGHTNESS;
    for (const { reset } of controls) {
      if (reset.disabled !== atDefault) reset.disabled = atDefault;
    }
    const brightness = effectiveBgBrightness(s);
    if (changed || brightness !== lastBrightness) {
      lastBrightness = brightness;
      showDim(String(Math.round((1 - brightness) * 100)));
    }
  },
};
