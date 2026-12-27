// Serializable settings shared by WASM session creation and native export.
// A new replay knows its score mode before it replaces the current session.
export function renderSettings(s, scoreMode = s.scoreMode || 'v1') {
  return {
    renderMode: s.renderMode,
    scoreMode,
    stage: { followSkin: s.stageFollowSkin, panX: s.stagePanX },
    hud: {
      scoreMeter: s.scoreMeter,
      scoreMeterSize: s.scoreMeterSize,
      progressBar: s.progressBar,
      scoreboard: s.scoreboard,
    },
    skip: { mode: s.skipMode, atMs: s.skipAtSec * 1000 },
  };
}
