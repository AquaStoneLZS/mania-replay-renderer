// Session-rebuild mutual exclusion (refactor 2026-10 P0-2): every session
// flow (openReplay / openAutoSession / changeSkin) holds a seconds-long
// chain — Tauri IPC + the synchronous wasm constructor + a gpuInit bring-up.
// Two in-flight rebuilds interleave their store writes and double-init the
// GPU canvas (same canvas, two devices = the documented whole-window
// freeze). drop's `rebuilding` and skins' `switching` were two independent
// flags that could not see each other — a replay dropped inside a skin
// change's await window let both chains run. This module is the ONE gate
// every rebuild flow takes; requests during a rebuild are dropped (retry by
// repeating the action) — except the skin apply, which waits for the gate
// (waitSessionIdle) so an applied skin draft is never silently lost.

let active = false;
let waiters = [];

/** Claim the gate; false = a rebuild is already in flight (caller drops). */
export function beginSessionRebuild() {
  if (active) return false;
  active = true;
  return true;
}

/** Release the gate. Every begin() must pair with exactly one call in finally. */
export function endSessionRebuild() {
  active = false;
  const ready = waiters;
  waiters = [];
  ready.forEach((resolve) => resolve());
}

/** Resolves once no rebuild holds the gate (at once when free). */
export function waitSessionIdle() {
  return active ? new Promise((resolve) => waiters.push(resolve)) : Promise.resolve();
}

/** Non-consuming check for flows that must not even start a claim. */
export function sessionRebuildActive() {
  return active;
}
