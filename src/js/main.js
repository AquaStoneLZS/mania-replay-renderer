// Entry: build the context, pull up every module through the registry, then
// bootstrap the shell. Adding a feature = add its folder + one line here.
// Module contract (docs/dev/frontend.md §19):
//   { id, init(ctx), onState(state), onFrame?(frame), destroy? }

import './core/log.js'; // first: its error hooks must be in place for the rest
import { followGameAspect, normalizeAspect, normalizePreviewHeight, normalizeTextureChoice } from './core/aspect.js';
import store, { DEFAULT_BG_BRIGHTNESS, DEFAULT_UI_VOLUME, RENDER_MODES, normalizeBgBrightness } from './core/store.js';
import { invoke, unwrap, errorMessage } from './core/ipc.js';
import loop, { STAGE_PAN_LIMIT, warmSceneFonts } from './core/loop.js';
import keys from './core/keys.js';
import drop from './features/drop/index.js';
import importer from './features/import/index.js';
import player from './features/player/index.js';
import timeline from './features/timeline/index.js';
import info from './features/info/index.js';
import skins from './features/skins/index.js';
import settings from './features/settings/index.js';
import drawer from './features/drawer/index.js';
import laneColours from './features/drawer/lane-colours.js';
import chrome from './features/chrome/index.js';
import exporter from './features/export/index.js';
import recent from './features/recent/index.js';
import guide from './features/guide/index.js';
import update from './features/update/index.js';
import rangeFill from './core/range-fill.js';
import sfx from './core/sfx.js';

const ctx = { store };

const registry = [loop, keys, drop, importer, player, timeline, info, skins, settings, drawer, laneColours, chrome, exporter, recent, guide, update, sfx, rangeFill];

// The chrome checks idle timers and the recent overlay watches loading,
// both of which can change outside the store between playback frames.
const clockModules = [loop, timeline, chrome, recent];
for (const mod of registry) mod.init(ctx);
store.subscribe((state, clockOnly) => {
  for (const mod of clockOnly ? clockModules : registry) mod.onState?.(state);
});

// Boot order: detect locale → apply → fill the language dropdown →
// status "opening" → (events are already wired) → initShell.
async function bootstrap() {
  await window.I18N.detect();
  window.I18N.apply();
  ctx.settings.fillLangSelect();
  store.setStatus(window.I18N.t('status.starting'));
  // lazer mode needs a local lazer install; without one a saved lazer mode
  // falls back to stable (the saved config is left alone, so installing
  // lazer later brings the choice back).
  let lazerFellBack = false;
  // 轨道位置：从 config.json 恢复开关/平移。缺省 = 跟随皮肤
  // （stable 行为）、平移 0（居中）；clamp 与滑块共用 STAGE_PAN_LIMIT，
  // 取整防手改配置的浮点值与 step=1 滑块每帧回写。
  try {
    const cfg = unwrap(await invoke('config_load'));
    ctx.guide.restore(cfg);
    const lazerInstalled = unwrap(await invoke('lazer_installed')).installed !== false;
    lazerFellBack = cfg.render_mode === 'lazer' && !lazerInstalled;
    store.set({
      lazerInstalled,
      lazerDataPath: cfg.lazer_data_path || null,
      globalOffsetOverride: Number.isInteger(cfg.global_offset_ms)
        ? Math.min(300, Math.max(-300, cfg.global_offset_ms)) : null,
      aspectChoice: normalizeAspect(cfg.aspect_ratio, 'auto'),
      previewHeight: normalizePreviewHeight(cfg.preview_height),
      textureChoice: normalizeTextureChoice(cfg.texture_mode),
      stableSkinSource: cfg.stable_skin_source === 'builtin' ? 'builtin' : 'auto',
      stageFollowSkin: cfg.stage_follow_skin !== false,
      laneColours: cfg.lane_colours ?? store.get().laneColours,
      stagePanX: Number.isFinite(cfg.stage_pan_x)
        ? Math.round(Math.min(STAGE_PAN_LIMIT, Math.max(-STAGE_PAN_LIMIT, cfg.stage_pan_x)))
        : 0,
      scoreMeter: ['off', 'colour'].includes(cfg.score_meter) ? cfg.score_meter : 'error',
      scoreMeterSize: Number.isFinite(cfg.score_meter_size) ? Math.min(5, Math.max(0.5, cfg.score_meter_size)) : 1,
      progressBar: ['topright', 'bottomright', 'bottom'].includes(cfg.progress_bar) ? cfg.progress_bar : 'pie',
      bgBrightness: normalizeBgBrightness(cfg.bg_brightness ?? DEFAULT_BG_BRIGHTNESS),
      lazerBgBrightness: cfg.lazer_bg_brightness == null ? null : normalizeBgBrightness(cfg.lazer_bg_brightness),
      uiSounds: cfg.ui_sounds !== false,
      uiVolume: Number.isFinite(cfg.ui_volume) ? Math.min(1, Math.max(0, cfg.ui_volume)) : DEFAULT_UI_VOLUME,
      renderMode: RENDER_MODES.some((m) => m.value === cfg.render_mode) && !lazerFellBack
        ? cfg.render_mode : 'stable',
    });
  } catch (e) {
    /* 配置不可读——store 缺省值即正确默认 */
  }
  ctx.aspectSettled = followGameAspect(store, ctx.skins.refreshPreferences);
  try {
    await ctx.skins.initShell();
  } catch (e) {
    store.setStatus(errorMessage(e));
  }
  if (lazerFellBack) store.setStatus(window.I18N.t('renderMode.lazerFallback'));
  store.set({ locale: window.I18N.locale });
}

// The scene fonts are parsed once, right after start-up (core/preview-session.js).
void bootstrap().finally(() => void warmSceneFonts());
