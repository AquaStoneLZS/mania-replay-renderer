//! Mania skin layout — resolution of the per-key-count `[Mania]` section
//! into concrete stage geometry and per-column element names.
//!
//! Port of YAVSRG prelude `Skins/Conversions/osu!/Parser.fs` (F#, MIT):
//! field defaults, comma-list parsing, the `KeyImage{i}`/`NoteImage{i}{H,L,T}`
//! (0-based column) element keys, and the `mania-*` default-name mapping via
//! the default key-colour table (`key_texture`).

use crate::ini_reader::Section;

const DEFAULT_COLUMN_WIDTH: f32 = 30.0;

/// Default skin element naming per column, matching the osu! default skin's
/// key-colour grouping (4K = 1-2-2-1, 7K = 1-2-1-S-1-2-1, ...). Ported
/// verbatim from prelude `key_texture`.
pub fn key_texture(keycount: usize, key: usize) -> &'static str {
    let table: &[&str] = match keycount {
        1 => &["S"],
        2 => &["1"],
        3 => &["1", "S", "1"],
        4 => &["1", "2", "2", "1"],
        5 => &["1", "2", "S", "2", "1"],
        6 => &["1", "2", "1", "1", "2", "1"],
        7 => &["1", "2", "1", "S", "1", "2", "1"],
        8 => &["1", "2", "1", "2", "2", "1", "2", "1"],
        9 => &["1", "2", "1", "2", "S", "2", "1", "2", "1"],
        10 => &["1", "2", "1", "2", "1", "1", "2", "1", "2", "1"],
        _ => &[],
    };
    table.get(key).copied().unwrap_or("")
}

/// osu 官方 wiki: Skinning/skin.ini, KeyFlipWhenUpsideDown and
/// NoteFlipWhenUpsideDown. These switches affect the art, not the motion.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ColumnFlips {
    key: bool,
    pressed: bool,
    pub tap: bool,
    pub head: bool,
    pub body: bool,
    pub tail: bool,
}

impl ColumnFlips {
    fn all(value: bool) -> Self {
        Self { key: value, pressed: value, tap: value, head: value, body: value, tail: value }
    }
}

/// Resolved `[Mania]` section for one key count.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ManiaLayout {
    pub keys: usize,
    pub column_start: f32,
    pub column_right: f32,
    /// Per-gap spacing, length keys−1. A single entry applies to all gaps.
    pub column_spacing: Vec<f32>,
    /// Per-column width, length keys. A single entry applies to all columns.
    pub column_width: Vec<f32>,
    pub column_line_width: Vec<f32>,
    pub hit_position: f32,
    pub light_position: f32,
    pub score_position: f32,
    pub combo_position: f32,
    pub judgement_line: bool,
    pub judgement_line_colour: [u8; 4],
    pub special_style: u8,
    pub stage_separation: f32,
    pub keys_under_notes: bool,
    pub upside_down: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    flip_settings: Vec<ColumnFlips>,
    /// lazer 源码: osu.Game/Skinning/LegacyManiaSkinDecoder.cs.
    /// Keep the original skin.ini units in the 480-unit playfield.
    pub width_for_note_height_scale: Option<f32>,
    /// Per-column background colour from `Colour{1..n}` (RGBA, 3-value form
    /// → alpha 255; default black — the osu! default skin's column floor).
    pub column_colours: Vec<[u8; 4]>,
    /// `ColourColumnLine` (single RGBA form; default white).
    pub column_line_colour: [u8; 4],
    /// `BarlineHeight` — scrolling measure-line thickness. wiki default
    /// 1.2; the ONE skin.ini size key consumed WITHOUT the stable ×1.6
    /// scale (lazer stores it raw in the 768-unit stage), so our 480-unit
    /// renderer divides by 1.6 at draw time.
    pub barline_height: f32,
    /// `ColourBarline` (RGBA, default white) — measure line colour.
    pub barline_colour: [u8; 4],
    /// stable `NoteBodyStyle` (skin version ≥ 2.5): 0 = stretch the body
    /// texture head→tail, 1 (default) = tile from NoteT to NoteH,
    /// 2 = tile from NoteH to NoteT. Troll skins ("投皮") rely on the
    /// tiling modes keeping the texture's own aspect. **Version-gated**:
    /// skins declaring Version < 2.5 force 0 (stretch) — the tiling
    /// engine did not exist before 2.5.
    pub note_body_style: i32,
    /// Whether the LN tail cap draws vertically flipped (the v2.5+
    /// engine default; skin key `NoteFlipWhenUpsideDownT: 0` disables).
    /// **Version-gated**: skins below 2.5 never flip (the flip behaviour
    /// shipped with 2.5 — unconditional flipping mis-renders legacy
    /// skins).
    pub note_tail_flipped: bool,
    /// `[General] AnimationFramerate`: None = unset/≤0 — the stable `-1`
    /// semantic, all frames of an animation play within one second;
    /// Some(n) = n fps (n>0 only). Consumed by the looping note-family
    /// animations (note/head/tail/key), NOT by the mania-specific rates
    /// (body is fixed 30ms/frame, lights ~170ms total — lazer
    /// LegacySkinExtensions.getFrameLength and per-piece call sites).
    pub animation_framerate: Option<i32>,
    /// `[Mania] LightFramePerSecond`: stage-light animation fps. Default
    /// 60; an explicitly-parsed non-positive value means 24 (lazer
    /// LegacyManiaSkinConfiguration / LegacyManiaSkinDecoder).
    pub light_frame_per_second: i32,
    /// `[General] Version` — the skin's declared ini version. Missing →
    /// f32::MAX ("latest", new keys apply — lazer's decoder behaviour).
    /// Gates the pre-2.5 legacy light scaling in [`Self::light_draw_units`].
    pub skin_version: f32,
    /// Per-column `LightingNWidth` (lightingN draw scale base in
    /// default-column units of 30; 0 = unset). Consumed by
    /// [`Self::light_draw_units`]. NOTE: the wiki key is `LightingNWidth` —
    /// "ExplosionWidth"/"HoldNoteLightWidth" are lazer's internal field
    /// names and no skin.ini uses them.
    pub lighting_n_width: Vec<f32>,
    /// Per-column `LightingLWidth` (lightingL, same convention).
    pub lighting_l_width: Vec<f32>,
    /// `[Fonts] ScorePrefix` — score digit font base name (digits
    /// `{prefix}-0..9`, punctuation `{prefix}-comma/dot/percent` — all
    /// follow the prefix; lazer LegacySpriteText 逐字). Default `score`.
    /// Consumed by the hub HUD (score + accuracy share this font).
    pub score_prefix: String,
    /// `[Fonts] ComboPrefix` — combo digit font base name. **Default
    /// `score`** (combo reuses the score digits unless the skin overrides
    /// — wiki "Default: score").
    pub combo_prefix: String,
    /// `[Fonts] ScoreOverlap` — px the next glyph overlaps the previous
    /// (positive = closer, negative = gap). Default 0.
    pub score_overlap: i32,
    /// `[Fonts] ComboOverlap` — same semantics, combo digits. Default 0.
    pub combo_overlap: i32,
    /// `[Mania] ColourHold` — combo counter colour while an LN is held
    /// (stable-only nicety lazer never ported). Default 255,191,51.
    pub colour_hold: [u8; 4],
    /// `[Mania] ColourBreak` — combo counter colour on break. Default red.
    pub colour_break: [u8; 4],
    /// `[Colours] SongSelectActiveText` — text tint of the selected carousel
    /// panel (osu 官方 wiki; default 0,0,0).
    pub song_select_active_text: [u8; 4],
    /// `[Colours] SongSelectInactiveText` — text tint of the other panels
    /// (osu 官方 wiki; default 255,255,255).
    pub song_select_inactive_text: [u8; 4],
    /// `[General] CursorCentre` — cursor.png is centred on the pointer
    /// (default) or anchored by its top-left corner (osu 官方 wiki).
    pub cursor_centre: bool,

    // Per-column element names (values from skin.ini, defaults mania-*).
    pub key_image: Vec<String>,
    pub key_image_down: Vec<String>,
    pub note_image: Vec<String>,
    pub note_head: Vec<String>,
    pub note_body: Vec<String>,
    pub note_tail: Vec<String>,
    // Stage / lighting / judgement images.
    pub stage_left: String,
    pub stage_right: String,
    pub stage_bottom: String,
    pub stage_hint: String,
    pub warning_arrow: String,
    pub stage_light: String,
    pub lighting_n: String,
    pub lighting_l: String,
    pub hit_0: String,
    pub hit_50: String,
    pub hit_100: String,
    pub hit_200: String,
    pub hit_300: String,
    pub hit_300g: String,
}

fn int_or(props: &dyn Fn(&str) -> Option<String>, key: &str, default: i32) -> i32 {
    props(key)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

fn string_or(props: &dyn Fn(&str) -> Option<String>, key: &str, default: &str) -> String {
    props(key)
        .map(|v| v.trim().to_string())
        .unwrap_or_else(|| default.to_string())
}

fn bool_or(props: &dyn Fn(&str) -> Option<String>, key: &str, default: bool) -> bool {
    props(key).map(|v| v.trim() != "0").unwrap_or(default)
}

// JSON would turn infinities and NaN into null in the session selection.
fn finite_float(value: &str) -> Option<f32> {
    value.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

fn float_or(props: &dyn Fn(&str) -> Option<String>, key: &str, default: f32) -> f32 {
    props(key).as_deref().and_then(finite_float).unwrap_or(default)
}

/// `R,G,B[,A]` → RGBA (missing alpha = 255). Unparsable → default.
fn colour_or(props: &dyn Fn(&str) -> Option<String>, key: &str, default: [u8; 4]) -> [u8; 4] {
    let Some(v) = props(key) else { return default };
    let mut c = [0u8; 4];
    c[3] = 255;
    for (i, part) in v.split(',').take(4).enumerate() {
        match part.trim().parse::<u8>() {
            Ok(n) => c[i] = n,
            Err(_) => return default,
        }
    }
    c
}

/// Port of prelude `parse_comma_ints_or`, upgraded to FLOATS per stable:
/// lazer's `parseArrayValue` uses `float.TryParse` (with 0 on failure —
/// ppy/osu#26464 pins that as stable behaviour), and real skins ship
/// fractional widths (a 5K skin's `66.66×5` — integer parsing would zero
/// all five columns). Empty string → the default list. A single value
/// yields a one-entry list — callers expand it per column/gap.
fn comma_floats_or(props: &dyn Fn(&str) -> Option<String>, key: &str, default: &[f32]) -> Vec<f32> {
    match props(key) {
        Some(v) if !v.trim().is_empty() => v
            .split(',')
            .map(|p| finite_float(p).unwrap_or(0.0))
            .collect(),
        _ => default.to_vec(),
    }
}

/// Expand a comma list to `n` entries: one entry covers all, otherwise the
/// list is used as-is (missing entries fall back to the last value).
fn expand<T: Copy + Default>(list: &[T], n: usize) -> Vec<T> {
    match list.len() {
        0 => vec![T::default(); n],
        1 => vec![list[0]; n],
        len if len >= n => list[..n].to_vec(),
        _ => {
            let mut out = list.to_vec();
            let last = *list.last().unwrap();
            out.resize(n, last);
            out
        }
    }
}

/// Per-column element names: ini key `{plural}{i}{suffix}`, default name
/// `{default_prefix}{key_texture}{suffix}`（单一来源——key/note 及
/// 其 D/H/L/T 变体共用，default_for 与 resolve 用同一份默认名）。
fn column_names(
    props: &dyn Fn(&str) -> Option<String>,
    keys: usize,
    plural: &str,
    suffix: &str,
    default_prefix: &str,
) -> Vec<String> {
    (0..keys)
        .map(|i| {
            string_or(
                props,
                &format!("{plural}{i}{suffix}"),
                &format!("{default_prefix}{}{suffix}", key_texture(keys, i)),
            )
        })
        .collect()
}

impl ManiaLayout {
    pub(crate) fn flips(&self, column: usize) -> ColumnFlips {
        if !self.upside_down {
            return ColumnFlips::all(false);
        }
        self.flip_settings.get(column).copied().unwrap_or_else(|| ColumnFlips::all(true))
    }

    pub fn key_flipped(&self, column: usize, pressed: bool) -> bool {
        let flips = self.flips(column);
        if pressed { flips.pressed } else { flips.key }
    }

    /// Port of prelude `ManiaKeysSettings.Default keys version` — the
    /// osu! default skin's mania layout.
    pub fn default_for(keys: usize) -> ManiaLayout {
        ManiaLayout {
            keys,
            column_start: 136.0,
            column_right: 19.0,
            column_spacing: vec![0.0],
            column_width: vec![DEFAULT_COLUMN_WIDTH],
            column_line_width: vec![2.0],
            hit_position: 402.0,
            light_position: 413.0,
            score_position: 300.0, // stable 实值（lazer LegacyManiaSkinConfiguration；wiki"居中"说法与源码不符）
            combo_position: 111.0, // 同上
            judgement_line: false,
            judgement_line_colour: [255; 4],
            special_style: 0,
            stage_separation: 40.0,
            keys_under_notes: false,
            upside_down: false,
            flip_settings: Vec::new(),
            width_for_note_height_scale: None,
            column_colours: vec![[0, 0, 0, 255]],
            column_line_colour: [255, 255, 255, 255],
            barline_height: 1.2,
            barline_colour: [255, 255, 255, 255],
            note_body_style: 1,
            note_tail_flipped: true,
            animation_framerate: None,
            light_frame_per_second: 60,
            skin_version: f32::MAX,
            lighting_n_width: vec![0.0; keys],
            lighting_l_width: vec![0.0; keys],
            score_prefix: "score".into(),
            combo_prefix: "score".into(),
            score_overlap: 0,
            combo_overlap: 0,
            colour_hold: [255, 191, 51, 255],
            colour_break: [255, 0, 0, 255],
            song_select_active_text: [0, 0, 0, 255],
            song_select_inactive_text: [255, 255, 255, 255],
            cursor_centre: true,
            // 默认名走与 resolve 同一 column_names 单源（props 恒 None = 纯
            // 默认名）。
            key_image: column_names(&|_| None, keys, "KeyImage", "", "mania-key"),
            key_image_down: column_names(&|_| None, keys, "KeyImage", "D", "mania-key"),
            note_image: column_names(&|_| None, keys, "NoteImage", "", "mania-note"),
            note_head: column_names(&|_| None, keys, "NoteImage", "H", "mania-note"),
            note_body: column_names(&|_| None, keys, "NoteImage", "L", "mania-note"),
            note_tail: column_names(&|_| None, keys, "NoteImage", "T", "mania-note"),
            stage_left: "mania-stage-left".into(),
            stage_right: "mania-stage-right".into(),
            stage_bottom: "mania-stage-bottom".into(),
            stage_hint: "mania-stage-hint".into(),
            warning_arrow: "mania-warningarrow".into(),
            stage_light: "mania-stage-light".into(),
            lighting_n: "lightingN".into(),
            lighting_l: "lightingL".into(),
            hit_0: "mania-hit0".into(),
            hit_50: "mania-hit50".into(),
            hit_100: "mania-hit100".into(),
            hit_200: "mania-hit200".into(),
            hit_300: "mania-hit300".into(),
            hit_300g: "mania-hit300g".into(),
        }
    }

    /// Resolve the layout for `keys` from parsed skin.ini sections: the
    /// first `[Mania]` section whose `Keys` equals `keys` overrides the
    /// defaults; a single-value ColumnWidth/Spacing entry covers all
    /// columns/gaps. No matching section → pure default layout (what
    /// stable does by falling back to the default skin's stage).
    /// Whether the ini has a `[Mania]` section for this key count (the
    /// skin-stack layout pick).
    pub fn has_section(sections: &[Section], keys: usize) -> bool {
        sections.iter().any(|s| {
            s.section.eq_ignore_ascii_case("Mania")
                && s.keys.get("Keys").and_then(|v| v.trim().parse::<usize>().ok()) == Some(keys)
        })
    }

    pub fn resolve(sections: &[Section], keys: usize) -> ManiaLayout {
        let mut layout = ManiaLayout::default_for(keys);

        // [General] AnimationFramerate applies regardless of whether a
        // matching [Mania] section exists (a skin can animate the default
        // layout's elements). Unset / unparsable / ≤0 all collapse to the
        // "-1" semantic: all frames within one second (lazer getFrameLength
        // treats only a positive ini value as an fps override).
        layout.animation_framerate = sections
            .iter()
            .find(|s| s.section.eq_ignore_ascii_case("General"))
            .and_then(|s| s.keys.get("AnimationFramerate"))
            .and_then(|v| v.trim().parse::<i32>().ok())
            .filter(|n| *n > 0);

        // [Fonts]：hub 数字字体前缀与间距（无该段 → 全默认）。
        let fonts = sections
            .iter()
            .find(|s| s.section.eq_ignore_ascii_case("Fonts"));
        if let Some(f) = fonts {
            if let Some(v) = f.keys.get("ScorePrefix") {
                let v = v.trim();
                if !v.is_empty() {
                    layout.score_prefix = v.to_string();
                }
            }
            if let Some(v) = f.keys.get("ComboPrefix") {
                let v = v.trim();
                if !v.is_empty() {
                    layout.combo_prefix = v.to_string();
                }
            }
            if let Some(v) = f.keys.get("ScoreOverlap") {
                if let Some(n) = v.trim().parse::<i32>().ok() {
                    layout.score_overlap = n;
                }
            }
            if let Some(v) = f.keys.get("ComboOverlap") {
                if let Some(n) = v.trim().parse::<i32>().ok() {
                    layout.combo_overlap = n;
                }
            }
        }

        // [Colours] song-select text tints and [General] CursorCentre apply
        // with or without a matching [Mania] section.
        let section_keys = |name: &str| {
            sections
                .iter()
                .find(|s| s.section.eq_ignore_ascii_case(name))
                .map(|s| s.keys.clone())
                .unwrap_or_default()
        };
        let colours = section_keys("Colours");
        let colour_get = |key: &str| colours.get(key).cloned();
        layout.song_select_active_text =
            colour_or(&colour_get, "SongSelectActiveText", layout.song_select_active_text);
        layout.song_select_inactive_text =
            colour_or(&colour_get, "SongSelectInactiveText", layout.song_select_inactive_text);
        let general = section_keys("General");
        layout.cursor_centre = bool_or(&|key: &str| general.get(key).cloned(), "CursorCentre", true);

        // [General] Version: declared ini version; missing/unparsable stays
        // "latest" (f32::MAX) so the ≥2.5 key semantics apply.
        if let Some(v) = sections
            .iter()
            .find(|s| s.section.eq_ignore_ascii_case("General"))
            .and_then(|s| s.keys.get("Version"))
            .and_then(|v| finite_float(v))
        {
            layout.skin_version = v;
        }

        let section = sections.iter().find(|s| {
            s.section.eq_ignore_ascii_case("Mania")
                && s.keys
                    .get("Keys")
                    .and_then(|v| v.trim().parse::<usize>().ok())
                    == Some(keys)
        });
        let Some(section) = section else {
            // 无匹配 [Mania] 段：版本门是引擎级的，不吃段匹配（无段时
            // 无 ini 键可读，纯版本判定）。
            if layout.skin_version < 2.5 {
                layout.note_body_style = 0;
                layout.note_tail_flipped = false;
            }
            return layout;
        };
        let get = |key: &str| section.keys.get(key).cloned();

        // Unset / unparsable → 60 (lazer's GetConfig<int> returns null →
        // default); explicitly parsed ≤0 → 24.
        layout.light_frame_per_second = match get("LightFramePerSecond") {
            Some(v) => match v.trim().parse::<i32>() {
                Ok(n) if n > 0 => n,
                Ok(_) => 24,
                Err(_) => 60,
            },
            None => 60,
        };
        layout.lighting_n_width = expand(&comma_floats_or(&get, "LightingNWidth", &[]), keys);
        layout.lighting_l_width = expand(&comma_floats_or(&get, "LightingLWidth", &[]), keys);

        layout.column_start = float_or(&get, "ColumnStart", layout.column_start);
        layout.column_right = float_or(&get, "ColumnRight", layout.column_right);
        layout.column_spacing = expand(
            &comma_floats_or(&get, "ColumnSpacing", &layout.column_spacing),
            keys.saturating_sub(1),
        );
        layout.column_width = expand(&comma_floats_or(&get, "ColumnWidth", &layout.column_width), keys);
        layout.column_line_width = expand(
            &comma_floats_or(&get, "ColumnLineWidth", &layout.column_line_width),
            keys,
        );
        // stable clamps HitPosition into [240, 480] (top-measured in the
        // 480-unit playfield): lazer's decoder ports it verbatim and its
        // source states it "matches osu-stable"; stable replays confirm
        // "0 reads as 240". Unclamped 0/negatives zero the scroll speed
        // and pin every note above the canvas (a 4K chart plays empty).
        layout.hit_position = float_or(&get, "HitPosition", layout.hit_position).clamp(240.0, 480.0);
        layout.light_position = float_or(&get, "LightPosition", layout.light_position);
        layout.score_position = float_or(&get, "ScorePosition", layout.score_position);
        layout.combo_position = float_or(&get, "ComboPosition", layout.combo_position);
        layout.judgement_line = get("JudgementLine").is_some_and(|v| v.trim() == "1");
        layout.judgement_line_colour = colour_or(&get, "ColourJudgementLine", [255; 4]);
        // osu 官方 wiki (Skinning/skin.ini) and lazer 源码:
        // osu.Game/Skinning/LegacyManiaSkinDecoder.cs accepts the enum names too.
        layout.special_style = match get("SpecialStyle").as_deref().map(str::trim) {
            Some("1" | "Left") => 1,
            Some("2" | "Right") => 2,
            _ => 0,
        };
        layout.stage_separation = float_or(&get, "StageSeparation", layout.stage_separation);
        layout.keys_under_notes = bool_or(&get, "KeysUnderNotes", layout.keys_under_notes);
        layout.upside_down = bool_or(&get, "UpsideDown", layout.upside_down);
        if layout.skin_version >= 2.5 && section.keys.keys().any(|key| {
            key.starts_with("KeyFlipWhenUpsideDown") || key.starts_with("NoteFlipWhenUpsideDown")
        }) {
            let keys_flip = bool_or(&get, "KeyFlipWhenUpsideDown", true);
            let notes_flip = bool_or(&get, "NoteFlipWhenUpsideDown", true);
            layout.flip_settings = (0..keys).map(|i| {
                let key = bool_or(&get, &format!("KeyFlipWhenUpsideDown{i}"), keys_flip);
                let note = |suffix: &str| bool_or(&get, &format!("NoteFlipWhenUpsideDown{i}{suffix}"), notes_flip);
                ColumnFlips {
                    key,
                    pressed: bool_or(&get, &format!("KeyFlipWhenUpsideDown{i}D"), key),
                    tap: note(""),
                    head: note("H"),
                    body: note("L"),
                    tail: note("T"),
                }
            }).collect();
        }
        layout.width_for_note_height_scale = section
            .keys
            .get("WidthForNoteHeightScale")
            .and_then(|v| finite_float(v))
            .filter(|w| *w > 0.0);
        layout.note_body_style = int_or(&get, "NoteBodyStyle", layout.note_body_style);
        // Version gates (stable behaviour): the body-tiling engine and the
        // tail-flip default both shipped with 2.5 — older skins force
        // stretch / no flip regardless of their ini values.
        if layout.skin_version < 2.5 {
            layout.note_body_style = 0;
        }
        layout.note_tail_flipped = if layout.skin_version < 2.5 {
            false
        } else {
            bool_or(&get, "NoteFlipWhenUpsideDownT", layout.note_tail_flipped)
        };
        layout.column_colours = (0..keys)
            .map(|i| colour_or(&get, &format!("Colour{}", i + 1), [0, 0, 0, 255]))
            .collect();
        layout.column_line_colour = colour_or(&get, "ColourColumnLine", [255, 255, 255, 255]);
        layout.barline_height = float_or(&get, "BarlineHeight", 1.2);
        layout.barline_colour = colour_or(&get, "ColourBarline", [255, 255, 255, 255]);
        layout.colour_hold = colour_or(&get, "ColourHold", [255, 191, 51, 255]);
        layout.colour_break = colour_or(&get, "ColourBreak", [255, 0, 0, 255]);

        // 六族列名全走 column_names 单源（suffix 拼接 ini 键与默认名）。
        layout.key_image = column_names(&get, keys, "KeyImage", "", "mania-key");
        // Pressed keys: prelude reads `KeyImage{i}D` (a common skin dialect).
        layout.key_image_down = column_names(&get, keys, "KeyImage", "D", "mania-key");
        layout.note_image = column_names(&get, keys, "NoteImage", "", "mania-note");
        layout.note_head = column_names(&get, keys, "NoteImage", "H", "mania-note");
        layout.note_body = column_names(&get, keys, "NoteImage", "L", "mania-note");
        layout.note_tail = column_names(&get, keys, "NoteImage", "T", "mania-note");
        layout.stage_left = string_or(&get, "StageLeft", &layout.stage_left);
        layout.stage_right = string_or(&get, "StageRight", &layout.stage_right);
        layout.stage_bottom = string_or(&get, "StageBottom", &layout.stage_bottom);
        layout.stage_hint = string_or(&get, "StageHint", &layout.stage_hint);
        layout.warning_arrow = string_or(&get, "WarningArrow", &layout.warning_arrow);
        layout.stage_light = string_or(&get, "StageLight", &layout.stage_light);
        layout.lighting_n = string_or(&get, "LightingN", &layout.lighting_n);
        layout.lighting_l = string_or(&get, "LightingL", &layout.lighting_l);
        layout.hit_0 = string_or(&get, "Hit0", &layout.hit_0);
        layout.hit_50 = string_or(&get, "Hit50", &layout.hit_50);
        layout.hit_100 = string_or(&get, "Hit100", &layout.hit_100);
        layout.hit_200 = string_or(&get, "Hit200", &layout.hit_200);
        layout.hit_300 = string_or(&get, "Hit300", &layout.hit_300);
        layout.hit_300g = string_or(&get, "Hit300g", &layout.hit_300g);

        layout
    }

    /// Column widths expanded to `keys` entries.
    pub fn widths(&self) -> Vec<f32> {
        expand(&self.column_width, self.keys)
    }

    /// lazer 源码: osu.Game/Skinning/LegacySkin.cs (lookupForMania).
    /// Ignore unusable columns so one malformed width cannot hide all notes.
    pub(crate) fn note_height_width(&self, widths: &[f32]) -> f32 {
        let valid = |w: &f32| w.is_finite() && *w > 0.0;
        self.width_for_note_height_scale
            .filter(valid)
            .or_else(|| widths.iter().copied().filter(valid).reduce(f32::min))
            .unwrap_or(DEFAULT_COLUMN_WIDTH)
    }

    /// Column spacings expanded to `keys − 1` entries.
    pub fn spacings(&self) -> Vec<f32> {
        expand(&self.column_spacing, self.keys.saturating_sub(1))
    }

    /// Legacy light draw width (lazer LegacyBodyPiece / LegacyHitExplosion):
    /// the light sprite's BASE size is its own texture in 1x pixels —
    /// scaled by `Width / 30` where Width is the column's
    /// `LightingNWidth`/`LightingLWidth` ini value or, unset, the column
    /// width; skins declaring Version < 2.5 keep scale 1 (native size).
    /// lazer lives in a 1.6×-taller unit space where 1 texture px = 1 unit,
    /// so our 480-unit width divides by 1.6. Example anchor: 52 px × (75/30)
    /// / 1.6 = 81.25 units ≈ 1.08 columns — pixel-verified against stable
    /// (glow/column ratio measured 1.00–1.04).
    pub fn light_draw_units(&self, tex_w_1x_px: f32, ini_width: f32, column: usize) -> f32 {
        let scale = if self.skin_version < 2.5 {
            1.0
        } else if ini_width != 0.0 {
            ini_width / 30.0
        } else {
            self.column_width.get(column).copied().unwrap_or(30.0) / 30.0
        };
        tex_w_1x_px / 1.6 * scale
    }
}

#[cfg(test)]
mod tests {
    use super::ManiaLayout;
    use crate::ini_reader::parse_ini;

    #[test]
    fn upside_down_flip_settings_are_per_piece_and_version_gated() {
        let resolve = |version, up| ManiaLayout::resolve(&parse_ini(&format!(
            "[General]\nVersion: {version}\n[Mania]\nKeys: 4\nUpsideDown: {up}\n\
             KeyFlipWhenUpsideDown: 0\nKeyFlipWhenUpsideDown1: 1\nKeyFlipWhenUpsideDown1D: 0\n\
             NoteFlipWhenUpsideDown: 0\nNoteFlipWhenUpsideDown0: 1\nNoteFlipWhenUpsideDown1H: 1\n\
             NoteFlipWhenUpsideDown2L: 1\nNoteFlipWhenUpsideDown3T: 1"
        )), 4);
        let up = resolve(2.5, 1);
        assert!(up.key_flipped(1, false));
        assert!(!up.key_flipped(1, true));
        assert!(!up.key_flipped(2, false));
        for i in 0..4 {
            let f = up.flips(i);
            assert_eq!([f.tap, f.head, f.body, f.tail], std::array::from_fn(|j| j == i));
            assert_eq!(resolve(2.4, 1).flips(i), super::ColumnFlips::all(true));
            assert_eq!(resolve(2.5, 0).flips(i), super::ColumnFlips::all(false));
        }
        let encoded = serde_json::to_value(&up).unwrap();
        assert_eq!(serde_json::from_value::<ManiaLayout>(encoded).unwrap(), up);
    }

    #[test]
    fn mania_stage_fields_keep_their_values_per_key_count() {
        for (value, expected) in [("0", 0), ("None", 0), ("1", 1), ("Left", 1), ("2", 2), ("Right", 2), ("3", 0)] {
            let ini = parse_ini(&format!(
                "[Mania]\nKeys: 6\nColumnRight: 33\nStageSeparation: 57\nSpecialStyle: {value}\n\
                 [Mania]\nKeys: 8\nJudgementLine: 1\nColourJudgementLine: 11,22,33"
            ));
            let six = ManiaLayout::resolve(&ini, 6);
            assert_eq!(six.special_style, expected);
            assert_eq!((six.column_right, six.stage_separation), (33.0, 57.0));
            assert!(!six.judgement_line);
            let eight = ManiaLayout::resolve(&ini, 8);
            assert_eq!((eight.column_right, eight.stage_separation), (19.0, 40.0));
            assert_eq!(eight.special_style, 0);
            assert!(eight.judgement_line);
            assert_eq!(eight.judgement_line_colour, [11, 22, 33, 255]);
        }
    }

    #[test]
    fn note_height_uses_the_first_matching_mania_section_in_ini_units() {
        let sections = parse_ini(
            "[Mania]\nKeys: 7\nWidthForNoteHeightScale: 42\n\
             [Mania]\nKeys: 4\nColumnWidth: 50,36.5,48,50\nWidthForNoteHeightScale: 62.25 // custom\n\
             [Mania]\nKeys: 4\nWidthForNoteHeightScale: 10",
        );
        let four = ManiaLayout::resolve(&sections, 4);
        let widths = four.widths();
        assert_eq!(widths, [50.0, 36.5, 48.0, 50.0]);
        assert_eq!(four.note_height_width(&widths), 62.25);
        let seven = ManiaLayout::resolve(&sections, 7);
        assert_eq!(seven.note_height_width(&seven.widths()), 42.0);
        let five = ManiaLayout::resolve(&sections, 5);
        assert_eq!(five.note_height_width(&five.widths()), 30.0);
    }

    #[test]
    fn note_height_falls_back_to_the_narrowest_valid_expanded_column() {
        let ini = "[Mania]\nKeys: 4\nColumnWidth: 58,42.5,51,60,12\n";
        for value in ["", "0", "-0.25", "bad", "NaN", "inf", "-inf", "1e99"] {
            let text = format!("{ini}WidthForNoteHeightScale: {value}");
            let layout = ManiaLayout::resolve(&parse_ini(&text), 4);
            assert_eq!(layout.note_height_width(&layout.widths()), 42.5, "{value}");
        }
        let mut layout = ManiaLayout::resolve(&parse_ini(ini), 4);
        assert_eq!(layout.note_height_width(&layout.widths()), 42.5);
        assert_eq!(layout.note_height_width(&[0.0, f32::NAN, -1.0, 35.5]), 35.5);
        assert_eq!(layout.note_height_width(&[0.0, f32::INFINITY]), 30.0);
        assert_eq!(layout.note_height_width(&[]), 30.0);
        layout.width_for_note_height_scale = Some(f32::INFINITY);
        assert_eq!(layout.note_height_width(&layout.widths()), 42.5);
    }
}
