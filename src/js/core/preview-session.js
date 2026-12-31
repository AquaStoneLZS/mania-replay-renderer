// Shared WASM host, current preview and constructors for both session kinds.
import store, { effectiveBgBrightness } from './store.js';
import { invoke, unwrap } from './ipc.js';
import { requestedTextureMode } from './aspect.js';
import { renderSettings } from './render-settings.js';

// Glue module + linear memory. The Memory OBJECT's identity survives
// memory.grow (only .buffer is replaced), so it is stored once and .buffer
// is re-read every frame. wasmMod is assigned only after a successful
// instantiate — a failed init must not short-circuit the retry with a
// half-set module.
export let wasmMod = null;
export let wasmMemory = null;
export let compiledWasm = null;
let wasmInit = null;
export let preview = null; // current WasmPreview session; a rebuild replaces it

export function ensureWasm() {
  if (!wasmInit) {
    wasmInit = (async () => {
      const mod = await import('/wasm/preview.js');
      const response = await fetch('/wasm/preview_bg.wasm');
      if (!response.ok) throw new Error(`Wasm HTTP ${response.status}`);
      compiledWasm = await WebAssembly.compile(await response.arrayBuffer());
      const exports = await mod.default({ module_or_path: compiledWasm });
      wasmMemory = exports.memory;
      wasmMod = mod;
    })().catch(error => {
      wasmInit = null;
      throw error;
    });
  }
  return wasmInit;
}

export function getSession() {
  return preview;
}

// Content keys of the files the preview has decoded: every load command
// gets them, and sends those files as cache markers instead of their bytes.
export function cachedContentKeys() {
  return wasmMod ? wasmMod.cachedContentKeys() : [];
}

// The scene fonts (Microsoft YaHei takes seconds to parse) are parsed once,
// right after start-up, and reused by every session. Loads wait for it so
// the font files are never shipped twice.
let sceneFontsWarm = null;
export function warmSceneFonts() {
  if (!sceneFontsWarm) {
    sceneFontsWarm = (async () => {
      await ensureWasm();
      const { images } = unwrap(await invoke('scene_fonts', { cached: cachedContentKeys() }));
      const { names, bytes } = imageTable(images);
      wasmMod.warmSceneFonts(names, bytes);
    })().catch((e) => {
      // Font warm-up is optional. A later open can retry a failed request.
      sceneFontsWarm = null;
      console.warn(`scene fonts: ${e?.message ?? e}`);
    });
  }
  return sceneFontsWarm;
}

export function b64ToBytes(b64) {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) out[i] = bin.charCodeAt(i);
  return out;
}

// Skin bytes → wasm probe map (name → Uint8Array), shared by every loader.
function imageTable(images) {
  const names = [];
  const bytes = [];
  for (const [name, b64] of Object.entries(images || {})) {
    names.push(name);
    bytes.push(b64ToBytes(b64));
  }
  return { names, bytes };
}

// A slow load may overlap a manual change or client detection. Publish the
// resolved defaults only when this load becomes the new preview.
export async function loadPreviewData(ctx, source, skinNames) {
  for (;;) {
    await ctx.aspectSettled?.();
    const textureMode = requestedTextureMode(store.get());
    const { stableSkinSource, previewHeight } = store.get();
    const data = unwrap(await invoke(source.chartPath ? 'preview_load_chart' : 'preview_load_bytes', {
      ...source, skinNames, textureMode, stableSkinSource, previewHeight, cached: cachedContentKeys(),
    }));
    const now = store.get();
    if (textureMode !== requestedTextureMode(now) || stableSkinSource !== now.stableSkinSource
        || previewHeight !== now.previewHeight) continue;
    const loadedSkin = {
      activePreviewHeight: previewHeight,
      textureMode, activeStableSkinSource: stableSkinSource, stableDefaults: data.stable_defaults === true,
    };
    return { data, loadedSkin };
  }
}

// Explicit replay scoring takes precedence over the live setting on a new open.
// Rebuilds and Auto use the current score mode. Restore edits before settings.
function configurePreview(next, data, actions, scoreMode) {
  try {
    // Use the same scene validator as export, including for a missing payload.
    next.setSongselect(JSON.stringify(data.songselect ?? null));
    if (actions.length) next.restoreIntro(JSON.stringify(actions));
    const state = store.get();
    next.applySettings(JSON.stringify({ aspectRatio: state.aspectRatio, render: renderSettings(state, scoreMode) }));
    return next;
  } catch (error) {
    // The caller never received this allocation and cannot retire it.
    next.free();
    throw error;
  }
}

export function createReplayPreview(data, introActions = [], scoreMode) {
  const { names, bytes } = imageTable(data.images);
  // Reserve the deferred skin slots before loadSkinElement receives the bytes.
  const next = new wasmMod.WasmPreview(
    b64ToBytes(data.osr),
    data.chart,
    names,
    bytes,
    data.deferred_names || [],
    data.date_text ?? '',
    data.preview_height ?? store.get().previewHeight,
  );
  return configurePreview(next, data, introActions, scoreMode);
}

export function createAutoPreview(data, rate, introActions = []) {
  const { names, bytes } = imageTable(data.images);
  // wasm-bindgen named constructor: a STATIC factory on the exported class,
  // not its own class — call it without `new` (it throws on Err).
  const next = wasmMod.WasmPreview.newAuto(
    data.chart,
    names,
    bytes,
    data.deferred_names || [],
    rate,
    data.date_text ?? '',
    data.preview_height ?? store.get().previewHeight,
  );
  return configurePreview(next, data, introActions);
}

// Return the previous owner so the playback loop can retire it after
// cancelling any dependent render and audio work.
export function replaceSession(next, scrollOverride, renderMode = store.get().renderMode) {
  if (scrollOverride !== null) next.setScrollSetting(scrollOverride);
  const old = preview;
  if (old === next) return old;
  // Finish fallible settings before moving the renderer. The incoming
  // session has no lazer scene yet, even when the previous one did.
  const state = store.get();
  next.setBgBrightness(effectiveBgBrightness({ ...state, renderMode, lazerDimLevel: null }));
  if (state.laneColours.mode !== 'skin') next.setLaneColours(JSON.stringify(state.laneColours));
  // A GPU session hands its renderer (device, surface, pipelines) on, so
  // reattachAfterReload skips the bring-up.
  if (old && state.pipeline === 'gpu') old.gpuTransferTo(next);
  preview = next;
  return old;
}
