import { effectiveBgBrightness, gameVolume, playbackOffsets } from '../../core/store.js';
import { renderSettings } from '../../core/render-settings.js';

// Only the source, scene edits and encoding options are specific to export.
// Keep the aspect that supplied the open dialog's resolution choices.
export function exportRequest(s, skinNames, outPath, aspectRatio, settings) {
  const { height, fps, bitrateMbps, fullPower, textureMode = 'follow' } = settings;
  const source = s.sessionKind === 'auto'
    ? { kind: 'auto', chart: s.chartPath, rate: s.rate, dateText: s.dateText }
    : { kind: 'replay', osr: s.osrPath, chart: s.replayChartPath };
  return {
    source, skinNames, outPath,
    ...(s.tempId ? { tempId: s.tempId } : {}),
    // Follow the loaded skin, even when the output resolution changes.
    textureMode: textureMode === 'follow' ? s.textureMode ?? 'hd' : textureMode,
    stableSkinSource: s.stableDefaults === false ? 'builtin' : s.activeStableSkinSource,
    render: renderSettings(s),
    video: { aspectRatio, height, fps, bitrateMbps, fullPower, supersample: height < 1080 && settings.supersample === true },
    // Preview resolves these after client detection and scene loading.
    playback: {
      bgBrightness: effectiveBgBrightness(s),
      laneColours: s.laneColours,
      scrollSetting: s.scrollOverride,
      masterVolume: gameVolume(s.volume, 'master'),
      musicVolume: gameVolume(s.musicVolume, 'music'),
      effectVolume: gameVolume(s.effectVolume, 'effect'),
      stableBeatmapHitsounds: s.stableBeatmapHitsounds,
      ...playbackOffsets(s),
    },
    // A failed refresh leaves the previous scene visible. Its stack may
    // itself be null when the client default was selected.
    lazerStack: s.lazerSceneRevision ? s.activeLazerSkinStack : s.lazerSkinStack,
    introActions: s.introActions,
    lazerIntroActions: s.lazerIntroActions,
    lazerClockStart: s.lazerClockStart,
  };
}
