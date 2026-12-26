// The page's side of the diagnostic log: page errors, console errors /
// warnings and error toasts go to the backend's log file (log_write). The
// hooks install on import, so main.js imports this module first.

import { invoke } from './ipc.js';

const MAX_CHARS = 4000;
const MAX_LINES = 500; // a per-frame error must not flood the file

let lines = 0;
let last = '';

// Never throws; a repeat of the previous entry is dropped.
export function logLine(level, message) {
  try {
    const text = String(message).slice(0, MAX_CHARS);
    const key = `${level}:${text}`;
    if (key === last || lines >= MAX_LINES) return;
    last = key;
    lines += 1;
    // A failed write is ignored: reporting it would come straight back here.
    invoke('log_write', { level, message: text }).catch(() => {});
  } catch (e) { /* the log must never break the page */ }
}

function describe(value) {
  try {
    if (value instanceof Error) return value.stack || `${value.name}: ${value.message}`;
    if (typeof value === 'object' && value !== null) return JSON.stringify(value);
    return String(value);
  } catch (e) {
    return '[unprintable]';
  }
}

const engine = navigator.userAgent.match(/Edg\/[\d.]+/) ?? navigator.userAgent.match(/Chrome\/[\d.]+/);
if (engine) logLine('status', `WebView engine: ${engine[0]}`);

window.addEventListener('error', (e) => {
  logLine('error', e.error ? describe(e.error) : `${e.message} (${e.filename}:${e.lineno}:${e.colno})`);
});
window.addEventListener('unhandledrejection', (e) => {
  logLine('error', `unhandled rejection: ${describe(e.reason)}`);
});
for (const level of ['error', 'warn']) {
  const original = console[level].bind(console);
  console[level] = (...args) => {
    original(...args);
    logLine(level, args.map(describe).join(' '));
  };
}
