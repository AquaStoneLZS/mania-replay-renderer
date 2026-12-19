// Lazer-style slider fill (docs/dev/frontend-redesign-spec.md §1): the track
// paints its travelled part in the accent colour through the --fill custom
// property (components-v2.css). Dragging fires 'input'; programmatic value
// changes happen inside other modules' onState, so every state change
// re-syncs all ranges — main.js registers this module last for that reason.

function sync(input) {
  const min = Number(input.min || 0);
  const max = Number(input.max || 100);
  const pct = max > min ? ((Number(input.value) - min) / (max - min)) * 100 : 0;
  const fill = `${Math.min(100, Math.max(0, pct))}%`;
  if (input.style.getPropertyValue('--fill') !== fill) input.style.setProperty('--fill', fill);
}

function syncAll() {
  for (const input of document.querySelectorAll('input[type="range"]')) sync(input);
}

export default {
  id: 'range-fill',
  init() {
    document.addEventListener('input', (e) => {
      if (e.target instanceof HTMLInputElement && e.target.type === 'range') sync(e.target);
    });
    syncAll();
  },
  onState() {
    syncAll();
  },
};
