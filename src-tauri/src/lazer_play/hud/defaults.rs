//! Lazily evaluated default positions. Lazer source: MainHUDComponents in
//! osu.Game/Skinning/{ArgonSkin,LegacySkin,TrianglesSkin}.cs and
//! osu.Game.Rulesets.Mania/Skinning/{Argon/ManiaArgonSkinTransformer,
//! Legacy/ManiaLegacySkinTransformer}.cs.

use super::{HudSkin, Placement};

pub const BOX: &str = "osu.Game.Skinning.Components.BoxElement";
pub(super) const BOARD: &str = "osu.Game.Screens.Play.HUD.DrawableGameplayLeaderboard";
const SPECTATORS: &str = "osu.Game.Screens.Play.HUD.SpectatorList";
pub(super) const ERROR: &str = "osu.Game.Screens.Play.HUD.HitErrorMeters.BarHitErrorMeter";
pub(super) const LEGACY_ERROR: &str = "osu.Game.Screens.Play.HUD.HitErrorMeters.LegacyBarHitErrorMeter";
pub(super) const LEGACY_COMBO: &str = "osu.Game.Rulesets.Mania.Skinning.Legacy.LegacyManiaComboCounter";
pub(super) const ARGON_COMBO: &str = "osu.Game.Rulesets.Mania.Skinning.Argon.ArgonManiaComboCounter";
pub(super) const ARGON_GLOBAL_COMBO: &str = "osu.Game.Screens.Play.HUD.ArgonComboCounter";
pub(super) const LEGACY_SCORE: &str = "osu.Game.Skinning.LegacyScoreCounter";
pub(super) const LEGACY_ACCURACY: &str = "osu.Game.Skinning.LegacyAccuracyCounter";
pub(super) const LEGACY_PROGRESS: &str = "osu.Game.Skinning.LegacySongProgress";
pub(super) const LEGACY_HEALTH: &str = "osu.Game.Skinning.LegacyHealthDisplay";
pub(super) const DEFAULT_SCORE: &str = "osu.Game.Screens.Play.HUD.DefaultScoreCounter";
pub(super) const DEFAULT_ACCURACY: &str = "osu.Game.Screens.Play.HUD.DefaultAccuracyCounter";
pub(super) const DEFAULT_COMBO: &str = "osu.Game.Screens.Play.HUD.DefaultComboCounter";
pub(super) const DEFAULT_HEALTH: &str = "osu.Game.Screens.Play.HUD.DefaultHealthDisplay";
pub(super) const DEFAULT_PROGRESS: &str = "osu.Game.Screens.Play.HUD.DefaultSongProgress";
pub(super) const DEFAULT_KEYS: &str = "osu.Game.Screens.Play.HUD.DefaultKeyCounterDisplay";
pub(crate) const FLOW_KEYS: &str = "osu.Game.Screens.Play.HUD.FlowKeyCounterDisplay";
pub(super) const TRIANGLES_PP: &str = "osu.Game.Skinning.Triangles.TrianglesPerformancePointsCounter";
pub(super) const ARGON_WEDGE: &str = "osu.Game.Screens.Play.HUD.ArgonWedgePiece";
pub(super) const ARGON_SCORE: &str = "osu.Game.Screens.Play.HUD.ArgonScoreCounter";
pub(super) const ARGON_ACCURACY: &str = "osu.Game.Screens.Play.HUD.ArgonAccuracyCounter";
pub(super) const ARGON_HEALTH: &str = "osu.Game.Screens.Play.HUD.ArgonHealthDisplay";
pub(super) const ARGON_PROGRESS: &str = "osu.Game.Screens.Play.HUD.ArgonSongProgress";
pub(super) const ARGON_KEYS: &str = "osu.Game.Screens.Play.ArgonKeyCounterDisplay";
pub(super) const ARGON_PP: &str = "osu.Game.Screens.Play.HUD.ArgonPerformancePointsCounter";
pub(crate) const JUDGEMENT_COUNTER: &str =
    "osu.Game.Screens.Play.HUD.JudgementCounter.JudgementCounterDisplay";
pub(crate) const ARGON_JUDGEMENT_COUNTER: &str =
    "osu.Game.Skinning.Components.ArgonJudgementCounterDisplay";

const TOP_LEFT: u32 = 9;
const TOP_CENTRE: u32 = 17;
const TOP_RIGHT: u32 = 33;
const CENTRE_LEFT: u32 = 10;
const CENTRE: u32 = 18;
const CENTRE_RIGHT: u32 = 34;
const BOTTOM_LEFT: u32 = 12;
const BOTTOM_CENTRE: u32 = 20;
const BOTTOM_RIGHT: u32 = 36;

/// Measurements taken after a default component loads, in HUD parent
/// coordinates. Lazer source: osu.Game/Skinning/DefaultSkinComponentsContainer.cs.
#[derive(Clone, Copy, Debug, Default)]
pub struct Measurements {
    /// Score's local screen-space quad size after applying its default scale.
    pub score_draw_size: Option<[f32; 2]>,
    /// Accuracy's local screen-space quad size after applying its default scale.
    pub accuracy_draw_size: Option<[f32; 2]>,
    pub legacy_combo_y: f32,
}

impl HudSkin {
    /// The back-to-front insertion order of each default container.
    pub fn default_components(self, global: bool) -> &'static [&'static str] {
        match (self, global) {
            (Self::Legacy, true) => &[LEGACY_SCORE, LEGACY_ACCURACY, LEGACY_PROGRESS, LEGACY_HEALTH],
            (Self::Legacy, false) => &[LEGACY_COMBO, SPECTATORS, BOARD, LEGACY_ERROR],
            (Self::Triangles, true) => &[
                DEFAULT_COMBO, DEFAULT_SCORE, DEFAULT_ACCURACY, DEFAULT_HEALTH,
                DEFAULT_PROGRESS, DEFAULT_KEYS, TRIANGLES_PP,
            ],
            (Self::Triangles, false) => &[BOARD, SPECTATORS, ERROR, ERROR],
            (Self::Argon, true) => &[
                ARGON_WEDGE, ARGON_WEDGE, ARGON_SCORE, ARGON_HEALTH,
                BOX, ARGON_ACCURACY, ARGON_PP, ARGON_PROGRESS, ARGON_KEYS,
            ],
            (Self::Argon, false) => &[BOARD, ARGON_COMBO, SPECTATORS, ERROR, ERROR],
        }
    }

    /// Apply the adjustments after intrinsic sizes are known. The
    /// duplicate wedges and error meters differ by their list index.
    pub fn default_placement(self, global: bool, index: usize, measures: Measurements) -> Option<Placement> {
        let kind = *self.default_components(global).get(index)?;
        let place = |anchor, origin, position| Placement {
            anchor, origin, position, uses_fixed_anchor: true, ..Placement::default()
        };
        let mut placement = match (self, kind) {
            (Self::Legacy, LEGACY_SCORE) => place(TOP_RIGHT, TOP_RIGHT, [0.0; 2]),
            (Self::Legacy, LEGACY_ACCURACY) => {
                place(TOP_RIGHT, TOP_RIGHT, [0.0, measures.score_draw_size?[1]])
            }
            (Self::Legacy, LEGACY_PROGRESS) => {
                let [accuracy_width, accuracy_height] = measures.accuracy_draw_size?;
                let accuracy_y = measures.score_draw_size?[1] + 9.0 * (0.6 * 0.96);
                place(TOP_RIGHT, CENTRE_RIGHT, [-accuracy_width - 18.0, accuracy_y + accuracy_height / 2.0])
            }
            (Self::Legacy, LEGACY_COMBO) => place(TOP_CENTRE, CENTRE, [0.0, measures.legacy_combo_y]),
            (Self::Legacy, BOARD) => place(CENTRE_LEFT, CENTRE_LEFT, [10.0, 0.0]),
            (Self::Legacy, SPECTATORS) => place(BOTTOM_LEFT, BOTTOM_LEFT, [10.0, -10.0]),
            (Self::Legacy, LEGACY_ERROR) => place(BOTTOM_CENTRE, BOTTOM_CENTRE, [0.0; 2]),
            (Self::Triangles, DEFAULT_SCORE) => place(TOP_CENTRE, TOP_CENTRE, [0.0, 30.0]),
            (Self::Triangles, DEFAULT_ACCURACY) => {
                place(TOP_CENTRE, TOP_RIGHT, [-measures.score_draw_size?[0] / 2.0 - 20.0, 35.0])
            }
            (Self::Triangles, DEFAULT_COMBO) => {
                place(TOP_CENTRE, TOP_LEFT, [measures.score_draw_size?[0] / 2.0 + 20.0, 35.0])
            }
            (Self::Triangles, TRIANGLES_PP) => {
                place(TOP_CENTRE, TOP_CENTRE, [0.0, 30.0 + measures.score_draw_size?[1] - 4.0])
            }
            (Self::Triangles, DEFAULT_PROGRESS) => place(BOTTOM_RIGHT, BOTTOM_RIGHT, [0.0; 2]),
            (Self::Triangles, DEFAULT_KEYS) => place(BOTTOM_RIGHT, BOTTOM_RIGHT, [-10.0, -83.0]),
            (Self::Triangles, BOARD) => place(TOP_LEFT, TOP_LEFT, [40.0, 60.0]),
            (Self::Triangles, SPECTATORS) => place(BOTTOM_LEFT, BOTTOM_LEFT, [10.0, -83.0]),
            (Self::Argon, ARGON_WEDGE) => {
                let position = if index == 0 { [-50.0, 15.0] } else { [-46.0, 20.0] };
                place(TOP_LEFT, TOP_LEFT, position)
            }
            (Self::Argon, ARGON_SCORE) => place(TOP_LEFT, TOP_RIGHT, [250.0, 50.0]),
            (Self::Argon, ARGON_HEALTH) => place(TOP_LEFT, TOP_LEFT, [50.0, 20.0]),
            (Self::Argon, BOX) => place(TOP_LEFT, CENTRE_LEFT, [0.0, 30.0]),
            (Self::Argon, ARGON_ACCURACY) => place(TOP_RIGHT, TOP_RIGHT, [-20.0, 20.0]),
            (Self::Argon, ARGON_PP) => {
                place(TOP_RIGHT, TOP_RIGHT, [-20.0, 20.0 + measures.accuracy_draw_size?[1] + 10.0])
            }
            (Self::Argon, ARGON_PROGRESS) => place(BOTTOM_CENTRE, BOTTOM_CENTRE, [0.0, -10.0]),
            (Self::Argon, ARGON_KEYS) => place(BOTTOM_RIGHT, BOTTOM_RIGHT, [-36.0, -66.0]),
            (Self::Argon, BOARD) => place(TOP_LEFT, TOP_LEFT, [36.0, 115.0]),
            (Self::Argon, ARGON_COMBO) => place(TOP_CENTRE, CENTRE, [0.0, 200.0]),
            (Self::Argon, SPECTATORS) => place(BOTTOM_LEFT, BOTTOM_LEFT, [36.0, -66.0]),
            (_, ERROR) if self.default_components(global).get(index + 1) == Some(&ERROR) => {
                place(CENTRE_LEFT, CENTRE_LEFT, [0.0; 2])
            }
            (_, ERROR) => place(CENTRE_RIGHT, CENTRE_LEFT, [0.0; 2]),
            _ => place(TOP_LEFT, TOP_LEFT, [0.0; 2]),
        };
        match kind {
            LEGACY_SCORE => placement.scale = [0.96; 2],
            LEGACY_ACCURACY => placement.scale = [0.6 * 0.96; 2],
            ARGON_WEDGE => {
                placement.width = Some(380.0);
                placement.height = Some(72.0);
            }
            ARGON_HEALTH => placement.width = Some(300.0),
            BOX => {
                placement.width = Some(45.0);
                placement.height = Some(3.0);
            }
            ARGON_PP => placement.scale = [0.8; 2],
            ARGON_PROGRESS => placement.scale = [0.9, 1.0],
            ERROR if placement.anchor == CENTRE_RIGHT => placement.scale = [-1.0, 1.0],
            _ => {}
        }
        Some(placement)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_progress_uses_scaled_accuracy_and_the_score_bottom_edge() {
        let measurements = Measurements {
            score_draw_size: Some([110.0, 32.0]),
            accuracy_draw_size: Some([80.0, 25.0]),
            legacy_combo_y: 288.0,
        };
        let legacy = HudSkin::Legacy;
        let accuracy = legacy.default_placement(true, 1, measurements).unwrap();
        assert_eq!(accuracy.position, [0.0, 32.0]);
        let progress = legacy.default_placement(true, 2, measurements).unwrap();
        assert_eq!(progress.position[0], -98.0);
        assert!((progress.position[1] - (32.0 + 5.184 + 12.5)).abs() < 1e-5);
        let combo = legacy.default_placement(false, 0, measurements).unwrap();
        assert_eq!((combo.position, combo.anchor, combo.origin), ([0.0, 288.0], 17, 18));
    }

    #[test]
    fn right_error_bar_is_mirrored_in_both_modern_skins() {
        for (skin, left, right) in [(HudSkin::Argon, 3, 4), (HudSkin::Triangles, 2, 3)] {
            let left = skin.default_placement(false, left, Measurements::default()).unwrap();
            let right = skin.default_placement(false, right, Measurements::default()).unwrap();
            assert_eq!((left.anchor, left.origin, left.scale), (10, 10, [1.0, 1.0]));
            assert_eq!((right.anchor, right.origin, right.scale), (34, 10, [-1.0, 1.0]));
        }
    }
}
