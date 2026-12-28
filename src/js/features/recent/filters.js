import { $, el } from '../../core/dom.js';

const t = (key, vars) => window.I18N.t(key, vars);
const empty = () => ({ text: '', keys: '', min: '', max: '', unknown: false });

// Keep the user's text intact. Both tabs send the same space-separated
// conditions to Rust, where filtering happens before pagination.
export function chartQuery({ text, keys, min, max, unknown }) {
  return [
    text.trim(), keys && `keys=${keys}`, min && `stars>=${min}`, max && `stars<=${max}`,
    unknown && (min || max) && 'stars=?',
  ].filter(Boolean).join(' ');
}

export function createFilters(input, onChange) {
  const toggle = $('chart-filter-toggle');
  const panel = $('chart-filters');
  const chips = $('chart-chips');
  const keyCount = $('chart-keys');
  const min = $('chart-min');
  const max = $('chart-max');
  const unknown = $('chart-unknown');
  const error = $('chart-range-error');
  const reset = $('chart-reset');
  const tabs = { recent: empty(), songs: empty() };
  let current = tabs.recent;
  for (let k = 1; k <= 16; k++) keyCount.append(el('option', { value: k, text: `${k}K` }));

  function chip(label, clear) {
    chips.append(el('button', {
      type: 'button', text: label + ' ×', 'aria-label': t('recent.removeFilter', { filter: label }),
      onclick: () => {
        clear();
        restore();
        toggle.focus();
        onChange();
      },
    }));
  }

  function paint() {
    const { keys, min: low, max: high } = current;
    unknown.disabled = !low && !high;
    reset.disabled = !keys && !low && !high && error.hidden;
    toggle.setAttribute('aria-expanded', String(!panel.hidden));
    chips.replaceChildren();
    if (panel.hidden) {
      if (keys) chip(`${keys}K`, () => { current.keys = ''; });
      if (low || high) {
        const range = low && high ? `${low} – ${high}` : low ? `≥ ${low}` : `≤ ${high}`;
        chip(range + ' ★' + (current.unknown ? ' · ' + t('recent.unknownStars') : ''), () => {
          current.min = current.max = '';
          current.unknown = false;
        });
      }
    }
    chips.hidden = !chips.childElementCount;
  }

  function restore() {
    keyCount.value = current.keys;
    min.value = current.min;
    max.value = current.max;
    unknown.checked = current.unknown;
    error.hidden = true;
    paint();
  }

  function change() {
    const valid = [min, max].every(field => field.validity.valid && !/[e+-]/i.test(field.value))
      && !(min.valueAsNumber > max.valueAsNumber);
    error.hidden = valid;
    if (!valid) {
      reset.disabled = false;
      return;
    }
    if (!min.value && !max.value) unknown.checked = false;
    Object.assign(current, { keys: keyCount.value, min: min.value, max: max.value, unknown: unknown.checked });
    paint();
    onChange();
  }

  panel.addEventListener('input', change);
  toggle.addEventListener('click', () => {
    panel.hidden = !panel.hidden;
    restore();
  });
  reset.addEventListener('click', () => {
    Object.assign(current, empty(), { text: input.value });
    restore();
    onChange();
  });
  return {
    query: () => chartQuery({ ...current, text: input.value }),
    switchTo(songs, clear) {
      current.text = input.value;
      current = songs ? tabs.songs : tabs.recent;
      if (clear) Object.assign(current, empty());
      input.value = current.text;
      restore();
    },
    close() {
      if (panel.hidden) return false;
      panel.hidden = true;
      restore();
      toggle.focus();
      return true;
    },
    labels() {
      for (const [node, key] of [[toggle, 'recent.filters'], [keyCount, 'songs.keys'],
        [min, 'recent.minStars'], [max, 'recent.maxStars']]) {
        node.title = t(key);
        node.setAttribute('aria-label', node.title);
      }
      min.placeholder = t('recent.min');
      max.placeholder = t('recent.max');
      paint();
    },
  };
}
