import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import store from '../../src/js/core/store.js';
import { renderSettings } from '../../src/js/core/render-settings.js';
import { exportRequest } from '../../src/js/features/export/request.js';

test('preview and export use the same effective settings and freeze the selected video format', () => {
  const state = {
    ...store.get(), renderMode: 'lazer', scoreMode: 'v2', aspectRatio: '4:3',
    lazerDimLevel: 0.75, lazerOffsets: { globalMs: -10, localMs: 21 }, localOffsetOverride: 0,
    stageFollowSkin: false, stagePanX: -17, scoreMeterSize: 2, scoreboard: false,
    skipMode: 'at', skipAtSec: 1.25, scrollOverride: 19.2,
    sessionKind: 'replay', osrPath: 'sample.osr', replayChartPath: 'map.osu',
  };
  const settings = { height: 1200, fps: 60, bitrateMbps: 8, fullPower: false, preset: 'standard' };
  const request = exportRequest(state, [], 'sample.mp4', '4:3', settings);
  const fixture = new URL('./fixtures/export-request.json', import.meta.url);
  assert.deepEqual(request, JSON.parse(readFileSync(fixture, 'utf8')));
  assert.deepEqual(request.render, renderSettings(state));
  assert.equal(renderSettings(state, 'v1').scoreMode, 'v1');
  state.aspectRatio = '16:9';
  assert.equal(exportRequest(state, [], 'sample.mp4', '4:3', settings).video.aspectRatio, '4:3');
});

test('queued replay and Auto jobs freeze the client mix without preview mute or interface sounds', () => {
  assert.equal(store.get().stableBeatmapHitsounds, true);
  for (const sessionKind of ['replay', 'auto']) {
    const state = { ...store.get(), sessionKind, volume: 0.75, musicVolume: 0, effectVolume: 1,
      stableBeatmapHitsounds: false, muted: true, uiVolume: 0.3 };
    const { playback } = exportRequest(state, [], 'out.mp4', '16:9', {});
    Object.assign(state, { volume: 0.1, musicVolume: 0.95, effectVolume: 0, stableBeatmapHitsounds: true });
    assert.equal(playback.masterVolume, 0.75);
    assert.equal(playback.musicVolume, 0);
    assert.equal(playback.effectVolume, 1);
    assert.equal(playback.stableBeatmapHitsounds, false);
    assert.ok(!('muted' in playback || 'uiVolume' in playback || 'stableHitVolume' in playback));
    assert.equal(exportRequest(state, [], 'next.mp4', '16:9', {}).playback.effectVolume, 0);
  }
});

test('export limits volume fields and uses the client fallback for invalid values', () => {
  const state = { ...store.get(), volume: NaN, musicVolume: -0.01, effectVolume: 2 };
  const { playback } = exportRequest(state, [], 'out.mp4', '16:9', {});
  assert.deepEqual([playback.masterVolume, playback.musicVolume, playback.effectVolume], [0.5, 0, 1]);
});

test('Auto uses the chart, rate and date even when a replay is available', () => {
  const state = {
    ...store.get(), sessionKind: 'auto', chartPath: 'auto.osu', osrPath: 'previous.osr',
    rate: 1.5, dateText: 'Auto', osuGlobalOffsetMs: 11, osuLocalOffsetMs: -8,
  };
  const request = exportRequest(state, [], 'out.mp4', state.aspectRatio, {});
  assert.deepEqual(request.source, { kind: 'auto', chart: 'auto.osu', rate: 1.5, dateText: 'Auto' });
  assert.equal(request.playback.scrollSetting, null);
  assert.equal(request.playback.globalOffsetMs, 11);
  assert.equal(request.playback.localOffsetMs, -8);
  assert.equal(request.playback.bgBrightness, 0);
});

test('native low-resolution export keeps the effective preview textures for both clients', () => {
  for (const [renderMode, textureMode] of [['stable', 'hd'], ['stable', 'sd-strict'], ['lazer', 'hd'], ['lazer', 'sd']]) {
    const state = { ...store.get(), renderMode, textureMode };
    const request = exportRequest(state, [], 'out.mp4', '16:9', { height: 720, textureMode: 'follow' });
    state.textureMode = 'sd';
    assert.equal(request.textureMode, textureMode);
    assert.equal(request.video.height, 720);
    assert.equal(request.video.supersample, false);
  }
});

test('queued jobs retain the loaded default skin even if a pending preference or availability changes', () => {
  for (const [activeStableSkinSource, stableDefaults, expected] of [
    ['auto', true, 'auto'], ['auto', false, 'builtin'], ['builtin', false, 'builtin'],
  ]) {
    const state = {
      ...store.get(), activeStableSkinSource, stableDefaults, stableSkinSource: stableDefaults ? 'builtin' : 'auto',
    };
    const request = exportRequest(state, [], 'out.mp4', '16:9', { height: 720, textureMode: 'sd' });
    state.stableDefaults = !stableDefaults;
    assert.equal(request.stableSkinSource, expected);
  }
});

test('texture overrides and supersampling only affect the requested export', () => {
  const state = { ...store.get(), textureMode: 'sd-strict' };
  const options = { textureMode: 'hd', fullPower: true, supersample: true };
  for (const [aspect, height] of [['16:9', 720], ['4:3', 768], ['16:10', 1050], ['16:9', 1080], ['4:3', 1200]]) {
    const request = exportRequest(state, [], 'out.mp4', aspect, { ...options, height });
    assert.equal(request.textureMode, 'hd');
    assert.equal(request.video.fullPower, true);
    assert.equal(request.video.supersample, height < 1080);
    const next = exportRequest(state, [], 'next.mp4', aspect, { height });
    assert.equal(next.textureMode, 'sd-strict');
    assert.equal(next.video.supersample, false);
  }
  state.textureMode = 'hd';
  assert.equal(exportRequest(state, [], 'sd.mp4', '16:9', { height: 2160, textureMode: 'sd' }).textureMode, 'sd');
  assert.equal(state.textureMode, 'hd');
});

test('replay and Auto export keep the matching temporary pack and chart together', () => {
  for (const sessionKind of ['replay', 'auto']) {
    const state = { ...store.get(), sessionKind, tempId: 'pack', osrPath: 'r.osr',
      chartPath: sessionKind === 'auto' ? 'pack/map.osu' : null, replayChartPath: 'pack/map.osu' };
    const request = exportRequest(state, [], 'out.mp4', '16:9', {});
    state.tempId = null;
    assert.equal(request.tempId, 'pack');
    assert.equal(request.source.kind, sessionKind);
    assert.equal(request.source.chart, 'pack/map.osu');
  }
});
