// Keyboard shortcuts (docs/dev/frontend.md §14): Space
// play/pause, ←/→ ±5s, Shift+←/→ ±1s, G GPU/CPU pipeline, D perf HUD,
// Esc closes the settings panel, Ctrl+O toggles it, Shift+Tab shows/hides
// every floating widget (only while no control has focus, so it never
// steals the browser's focus-back), Home/End jump to gameplay head
// (playStartMs) / results-segment start. The song-select segment has no
// keyboard entry (drag the timeline).
// Keys yield to select/input focus so native combobox/range keys keep
// working (the skin search owns its own ↑/↓/Enter/Esc); Space also yields
// to a focused button (native activation) — dock buttons blur themselves on
// click, so a mouse click never steals the Space shortcut.
import { applyScoreboard } from './loop.js';
import { sceneOf } from './segments.js';

export default {
  id: 'keys',
  init(ctx) {
    window.addEventListener('keydown', (e) => {
      if (e.repeat) return;
      if (ctx.store.get().exporting) return; // export overlay owns the window
      const t = e.target;
      const plain = !e.ctrlKey && !e.altKey && !e.metaKey;
      if (e.key === 'Tab' && e.shiftKey && plain) {
        // Focus on a control (button, tab, field…) = native focus-back.
        if (t !== document.body && t !== document.getElementById('preview-canvas-gpu')) return;
        e.preventDefault();
        ctx.chrome.toggleAll();
        return;
      }
      if (t instanceof HTMLSelectElement || t instanceof HTMLInputElement) return;
      if ((e.key === 'o' || e.key === 'O') && e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
        e.preventDefault();
        ctx.drawer.toggle();
        return;
      }
      if (!(t instanceof HTMLButtonElement)) {
        const introKey = { ArrowUp: 'previous', ArrowDown: 'next', Enter: 'toggle' }[e.key];
        if (introKey && ctx.transport.editIntro(introKey)) {
          e.preventDefault();
          return;
        }
      }
      switch (e.key) {
        case 'Tab': {
          const s = ctx.store.get();
          if (e.shiftKey || e.ctrlKey || e.altKey || e.metaKey || s.drawerOpen) break;
          if (t !== document.getElementById('preview-canvas-gpu') || !s.open
              || sceneOf(s.nowMs, s.durationMs, s.playStartMs) !== 'play') break;
          e.preventDefault();
          ctx.store.set({ scoreboard: !s.scoreboard });
          applyScoreboard();
          break;
        }
        case ' ':
          if (t instanceof HTMLButtonElement) return; // native activation
          e.preventDefault();
          ctx.transport.toggle();
          break;
        case 'ArrowLeft':
        case 'ArrowRight':
          e.preventDefault();
          ctx.transport.nudge((e.key === 'ArrowLeft' ? -1 : 1) * (e.shiftKey ? 1000 : 5000));
          break;
        case 'Home':
          e.preventDefault();
          ctx.transport.nudge(ctx.store.get().playStartMs - ctx.store.get().nowMs);
          break;
        case 'End':
          e.preventDefault();
          // 成片时间轴上 durationMs = 结算段起点（nudge
          // 内部 clampToTimeline 兜底）。
          ctx.transport.nudge(ctx.store.get().durationMs - ctx.store.get().nowMs);
          break;
        case 'Escape': {
          // One Esc closes one layer: only the settings drawer is handled
          // here (the results scene lives on the canvas).
          if (ctx.store.get().drawerOpen) ctx.drawer.escape();
          break;
        }
        case 'd':
        case 'D':
          ctx.perf.toggleHud();
          break;
        case 'g':
        case 'G':
          void ctx.gpu.toggle();
          break;
        default:
          break;
      }
    });
  },
};
