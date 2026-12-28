//! What the native side resolves from the lazer skin chain for the
//! gameplay screen: per-column settings and who draws each component.
//! Serialised to the WASM preview; the export builds it directly.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{hud::HudLayout, settings::Settings};

/// Who draws a component (the chain's `Provider`, minus the source index).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Piece {
    /// The ruleset's default drawable (Triangles).
    Default,
    Argon,
    Legacy,
    /// Provided, but draws nothing.
    Empty,
}

/// One column's lookups (`ColumnFlow.updateColumnSize`, `Column.onSourceChanged`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub width: f32,
    pub left_spacing: f32,
    pub right_spacing: f32,
    /// `ColumnBackgroundColour`, straight RGBA.
    pub accent: [u8; 4],
    /// `StageDefinition.IsSpecialColumn`.
    pub special: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pieces {
    pub column_background: Piece,
    pub hit_target: Piece,
    pub key_area: Piece,
    pub note: Piece,
    pub hold_note_head: Piece,
    pub hold_note_tail: Piece,
    pub hold_note_body: Piece,
    pub hit_explosion: Piece,
    pub stage_background: Piece,
    pub stage_foreground: Piece,
    pub bar_line: Piece,
}

impl Default for Pieces {
    fn default() -> Self {
        let d = Piece::Default;
        Pieces {
            column_background: d,
            hit_target: d,
            key_area: d,
            note: d,
            hold_note_head: d,
            hold_note_tail: d,
            hold_note_body: d,
            hit_explosion: d,
            stage_background: d,
            // `Stage` gives the foreground no default implementation, so
            // its default draws nothing.
            stage_foreground: d,
            bar_line: d,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StageSpec {
    pub columns: Vec<ColumnSpec>,
    /// `HitPosition`, else `Stage.HIT_TARGET_POSITION`.
    pub hit_position: f32,
    pub padding_top: f32,
    pub padding_bottom: f32,
    pub pieces: Pieces,
}

/// `Column.COLUMN_WIDTH`, `Column.SPECIAL_COLUMN_WIDTH`.
pub const COLUMN_WIDTH: f32 = 80.0;
pub const SPECIAL_COLUMN_WIDTH: f32 = 70.0;
/// `Stage.COLUMN_SPACING`, `Stage.HIT_TARGET_POSITION`.
pub const COLUMN_SPACING: f32 = 1.0;
pub const HIT_TARGET_POSITION: f32 = 110.0;

/// `StageDefinition.IsSpecialColumn`.
pub fn is_special(columns: usize, column: usize) -> bool {
    columns % 2 == 1 && column == columns / 2
}

impl StageSpec {
    /// The stage with no skin answering any lookup.
    pub fn unskinned(keys: usize) -> Self {
        StageSpec {
            columns: (0..keys)
                .map(|i| {
                    let special = is_special(keys, i);
                    ColumnSpec {
                        width: if special { SPECIAL_COLUMN_WIDTH } else { COLUMN_WIDTH },
                        left_spacing: COLUMN_SPACING,
                        right_spacing: COLUMN_SPACING,
                        accent: [0, 0, 0, 255],
                        special,
                    }
                })
                .collect(),
            hit_position: HIT_TARGET_POSITION,
            padding_top: 0.0,
            padding_bottom: 0.0,
            pieces: Pieces::default(),
        }
    }
}

/// One texture the scene draws: a file of [`SceneSpec::files`] and lazer's
/// `ScaleAdjust` (display size = pixel size ÷ scale).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextureRef {
    pub file: String,
    pub scale: f32,
}

/// A skin animation (`LegacySkinExtensions.GetAnimation`): a single
/// texture is a one-frame animation (a `Sprite`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anim {
    /// Indices into [`SceneSpec::textures`].
    pub frames: Vec<usize>,
    /// `DefaultFrameLength`, ms.
    pub frame_length: f64,
    pub looping: bool,
}

impl Anim {
    /// The frame shown `elapsed` ms after the animation started
    /// (osu-framework `AnimationClockComposite.PlaybackPosition`, then
    /// `Animation`'s frame search: a non-looping animation holds its last
    /// frame).
    pub fn frame(&self, elapsed: f64) -> usize {
        let n = self.frames.len();
        if n <= 1 || self.frame_length <= 0.0 {
            return self.frames.first().copied().unwrap_or(0);
        }
        let duration = self.frame_length * n as f64;
        let mut position = elapsed;
        if self.looping {
            position %= duration;
        }
        let position = position.clamp(0.0, duration);
        let index = ((position / self.frame_length) as usize).min(n - 1);
        self.frames[index]
    }

    pub fn first(&self) -> usize {
        self.frames[0]
    }
}

/// A BMFont glyph store: the `.bin` file and its pages as textures (only
/// the pages the scene's text uses).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FontRef {
    pub file: String,
    pub pages: Vec<Option<usize>>,
}

/// The fonts the scene's text needs (`None` when unused or missing).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fonts {
    /// `OsuFont.Default` at `FontWeight.Regular`.
    pub torus_regular: Option<FontRef>,
    #[serde(default)]
    pub torus_semibold: Option<FontRef>,
    #[serde(default)]
    pub torus_bold: Option<FontRef>,
    /// `OsuFont.Numeric` (Venera, `FontWeight.Bold`).
    pub venera_bold: Option<FontRef>,
    /// osu-framework `FontAwesome.Solid`.
    pub awesome_solid: Option<FontRef>,
    /// The glyph stores the overlays' text resolves to, fallbacks included
    /// (Noto for CJK), in `FontStore` order with their `FontName`s.
    #[serde(default)]
    pub text: Vec<(String, FontRef)>,
}

/// Who draws one judgement (`SkinComponentLookup<HitResult>`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum JudgementPiece {
    /// `DefaultManiaJudgementPiece`.
    Default,
    Argon,
    /// `LegacyManiaJudgementPiece` with its animation.
    Legacy(Anim),
    Empty,
}

/// Everything the lazer gameplay scene needs besides the chart and replay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneSpec {
    pub stage: StageSpec,
    pub settings: Settings,
    #[serde(default)]
    pub hud: HudLayout,
    #[serde(default)]
    pub legacy_hud: Option<super::hud::legacy::LegacyHud>,
    #[serde(default)]
    pub leaderboard: Option<super::hud::leaderboard::Leaderboard>,
    #[serde(default)]
    pub modern_hud: Option<super::hud::triangles::ModernAssets>,
    #[serde(default)]
    pub argon_hud: Option<super::hud::argon::ArgonAssets>,
    #[serde(default)]
    pub textures: Vec<TextureRef>,
    /// First registration wins for shared textures. Boundaries for select
    /// and its nested results range, without sending asset paths to diagnostics.
    #[serde(default)]
    pub texture_boundaries: [usize; 3],
    #[serde(default)]
    pub fonts: Fonts,
    /// Per hit result, worst first (Miss, Meh, Ok, Good, Great, Perfect).
    #[serde(default = "default_judgements")]
    pub judgements: Vec<JudgementPiece>,
    /// The legacy lookups, when any piece is a legacy piece.
    #[serde(default)]
    pub legacy: Option<super::legacy::LegacyStage>,
    /// The storyboard timing, read with the set's `.osb` on the native side.
    #[serde(default)]
    pub storyboard: super::storyboard::StoryboardTimes,
    /// The background texture (`WorkingBeatmap.GetBackground`, else the
    /// default `Backgrounds/bg1`).
    #[serde(default)]
    pub background: Option<usize>,
    /// lazer's culture (`ResourceManagerLocalisationStore.EffectiveCulture`).
    #[serde(default)]
    pub culture: String,
    /// The replay player's overlays, for a replay session.
    #[serde(default)]
    pub replay: Option<super::replay_overlay::ReplaySpec>,
    /// The replay's Hidden / Fade In / Cover / Flashlight.
    #[serde(default)]
    pub visual_mods: super::visual_mods::VisualMods,
    /// Song select, when lazer's library has the chart.
    #[serde(default)]
    pub select: Option<super::select::SelectSpec>,
    /// Translations by lookup (`namespace:key`); missing ones use the
    /// string's English fallback.
    #[serde(default)]
    pub strings: BTreeMap<String, String>,
    /// Gameplay samples; their bytes are among `files`.
    #[serde(default)]
    pub sounds: super::samples::SoundSpec,
    /// The chart's `BeatmapUserSettings.Offset` (ms, beatmap time).
    #[serde(default)]
    pub beatmap_offset: f64,
    /// File bytes by name (base64 in JSON); the session decodes and
    /// uploads them, then drops them.
    #[serde(default, with = "files_base64")]
    pub files: BTreeMap<String, Vec<u8>>,
}

fn default_judgements() -> Vec<JudgementPiece> {
    vec![JudgementPiece::Default; 6]
}

/// A `TranslatableString`: its lookup and English fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Translatable {
    pub lookup: &'static str,
    pub fallback: &'static str,
}

impl SceneSpec {
    /// The string as lazer shows it in the user's language.
    pub fn text(&self, s: Translatable) -> &str {
        self.strings.get(s.lookup).map_or(s.fallback, String::as_str)
    }
}

impl SceneSpec {
    pub fn new(stage: StageSpec, settings: Settings) -> Self {
        SceneSpec {
            stage,
            settings,
            hud: HudLayout::default(),
            legacy_hud: None,
            leaderboard: None,
            modern_hud: None,
            argon_hud: None,
            textures: Vec::new(),
            texture_boundaries: [0; 3],
            fonts: Fonts::default(),
            judgements: default_judgements(),
            legacy: None,
            storyboard: Default::default(),
            background: None,
            culture: String::new(),
            replay: None,
            visual_mods: Default::default(),
            select: None,
            strings: BTreeMap::new(),
            sounds: Default::default(),
            beatmap_offset: 0.0,
            files: BTreeMap::new(),
        }
    }
}

mod files_base64 {
    use std::collections::BTreeMap;

    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(files: &BTreeMap<String, Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        let engine = base64::engine::general_purpose::STANDARD;
        files.iter().map(|(k, v)| (k.clone(), engine.encode(v))).collect::<BTreeMap<_, _>>().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, Vec<u8>>, D::Error> {
        let engine = base64::engine::general_purpose::STANDARD;
        BTreeMap::<String, String>::deserialize(d)?
            .into_iter()
            .map(|(k, v)| engine.decode(v).map(|b| (k, b)).map_err(serde::de::Error::custom))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animations_loop_or_hold_their_last_frame() {
        let looping = Anim { frames: vec![4, 5, 6], frame_length: 10.0, looping: true };
        assert_eq!(looping.frame(-5.0), 4);
        assert_eq!(looping.frame(25.0), 6);
        assert_eq!(looping.frame(31.0), 4);
        let once = Anim { looping: false, ..looping };
        assert_eq!(once.frame(1000.0), 6);
    }
}
