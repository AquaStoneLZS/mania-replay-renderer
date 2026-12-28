import { $, el } from '../../core/dom.js';

const t = (key) => window.I18N.t(key);
const historyKey = (mode) => `osr-renderer:recent-skins:${mode}`;

// A stable folder imported into lazer can resolve to a skin already in the stack.
export function replaceTop(stack, id) {
  return id === null ? stack.slice(1) : [id, ...stack.slice(1).filter(x => x !== id)];
}

// The enabled stack and collapsed picker have no separate source column.
// Put the source first for collisions so it survives name truncation.
export function skinLabel(entries, id) {
  const entry = entries.find(e => e.id === id);
  if (!entry) return id;
  const name = entry.name.toLowerCase();
  const duplicate = entries.some(e => e.group !== entry.group && e.name.toLowerCase() === name);
  return duplicate && entry.group ? t('skins.group.' + entry.group) + ' · ' + entry.name : entry.name;
}

function readHistory(mode) {
  try {
    const ids = JSON.parse(localStorage.getItem(historyKey(mode)));
    if (Array.isArray(ids)) return [...new Set(ids.filter(id => typeof id === 'string'))].slice(0, 6);
  } catch {
    // A blocked WebView store still allows in-session history.
  }
  return [];
}

export function quickChoices(entries, stack, history, query) {
  const q = query.trim().toLowerCase();
  const available = entries.filter(e => !stack.includes(e.id) && e.name.toLowerCase().includes(q));
  const recent = history.flatMap(id => available.find(e => e.id === id) ?? []);
  return { recent, others: available.filter(e => !recent.includes(e)) };
}

export function createQuickPicker({ choose, manage, entries }) {
  const picker = $('skin-picker');
  const button = $('skin-quick');
  const menu = $('skin-quick-menu');
  const search = $('skin-quick-search');
  const list = $('skin-quick-list');
  const history = { stable: readHistory('stable'), lazer: readHistory('lazer') };
  let mode, stack, fallback;
  let options = [];
  let active = -1;

  function close() {
    menu.hidden = true;
    button.setAttribute('aria-expanded', 'false');
    search.removeAttribute('aria-activedescendant');
    list.replaceChildren();
    options = [];
    if (picker.contains(document.activeElement)) document.activeElement.blur();
  }

  function select(entry) {
    close();
    choose(entry.id);
  }

  function highlight(index) {
    options[active]?.classList.remove('is-active');
    active = index;
    const row = options[index];
    row.classList.add('is-active');
    search.setAttribute('aria-activedescendant', row.id);
  }

  function renderList() {
    const skins = mode === 'stable' && stack.length === 1
      ? [...entries(), { id: null, name: fallback }] : entries();
    const { recent, others } = quickChoices(skins, stack, history[mode], search.value);
    active = -1;
    options = [];
    const nodes = [];
    function group(label, choices) {
      if (!choices.length) return;
      if (recent.length) nodes.push(el('li', { role: 'presentation', class: 'skin-quick-heading', text: t(label) }));
      for (const entry of choices) {
        const source = entry.group ? t(`skins.group.${entry.group}`) : '';
        const row = el('li', {
          id: `skin-option-${options.length}`, class: 'skin-item', role: 'option',
          title: [entry.name, source].filter(Boolean).join(' · '),
          onmousedown: e => e.preventDefault(),
          onclick: () => select(entry),
        }, [
          el('span', { class: 'skin-item-name', text: entry.name }),
          source && el('span', { class: 'skin-item-meta', text: entry.group === 'stable' ? t('skins.importStable') : source }),
        ]);
        options.push(row);
        nodes.push(row);
      }
    }
    group('skins.recent', recent);
    group('skins.available', others);
    if (options.length) highlight(0);
    else {
      search.removeAttribute('aria-activedescendant');
      nodes.push(el('li', { class: 'skin-empty', text: t('skins.noMatch') }));
    }
    list.replaceChildren(...nodes);
    list.scrollTop = 0;
    $('skin-quick-hint').hidden = stack.length < 2;
  }

  button.addEventListener('click', () => {
    if (!menu.hidden) return close();
    search.value = '';
    renderList();
    menu.hidden = false;
    button.setAttribute('aria-expanded', 'true');
    search.focus({ preventScroll: true });
    picker.scrollIntoView({ block: 'nearest' });
  });
  $('skin-quick-manage').addEventListener('click', () => {
    close();
    manage();
  });
  document.addEventListener('click', e => {
    if (!menu.hidden && !e.composedPath().includes(picker)) close();
  });
  picker.addEventListener('focusout', e => {
    if (e.relatedTarget && !picker.contains(e.relatedTarget)) close();
  });
  search.addEventListener('input', renderList);
  picker.addEventListener('keydown', e => {
    if (menu.hidden || e.isComposing || e.keyCode === 229) return;
    if (e.key === 'Escape') {
      e.stopPropagation();
      e.preventDefault();
      close();
      button.focus();
    } else if (e.target === search && options.length) {
      if (e.key === 'Enter') {
        e.preventDefault();
        options[active].click();
      } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        const step = e.key === 'ArrowDown' ? 1 : -1;
        highlight((active + step + options.length) % options.length);
        options[active].scrollIntoView({ block: 'nearest' });
      }
    }
  });

  return function update(nextMode, applied, name, defaultName) {
    if (mode !== nextMode && !menu.hidden) close();
    mode = nextMode;
    stack = applied;
    fallback = defaultName;
    $('skin-quick-name').textContent = name;
    button.title = name;
    search.placeholder = t('skins.search');
    search.setAttribute('aria-label', search.placeholder);
    const id = stack[0];
    if (id && history[mode][0] !== id) {
      history[mode] = [id, ...history[mode].filter(x => x !== id)].slice(0, 6);
      try {
        localStorage.setItem(historyKey(mode), JSON.stringify(history[mode]));
      } catch {
        // Switching skins never requires persistent storage.
      }
    }
    if (!menu.hidden) renderList();
  };
}
