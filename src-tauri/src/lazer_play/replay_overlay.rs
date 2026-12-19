//! The HUD's mod display (top-right elements) as a local play shows it:
//! the replay player's own overlay (the scrolling "Watching … play … on …"
//! message and the replay settings cog) is not drawn, so the render looks
//! like the player playing (lazer 源码: osu.Game/Screens/Play/HUDOverlay.cs,
//! osu.Game/Screens/Play/HUD/ModDisplay.cs,
//! osu.Game/Rulesets/UI/ModIcon.cs, osu.Game/Graphics/OsuIcon.cs, osu.Game/Graphics/OsuColour.cs,
//! osu.Game/Graphics/UserInterface/{IconButton,OsuAnimatedButton}.cs,
//! osu.Game/Rulesets/Mods/{ModType,ModExtensions}.cs, osu.Game.Rulesets.Mania/ManiaRuleset.cs,
//! osu.Game.Rulesets.Mania/Mods/*.cs, osu.Game/Scoring/Legacy/LegacyScoreDecoder.cs).
//!
//! All of it sits on the game clock (real ms since play started). The
//! cursor rests at the screen centre, so the mod display is not hovered.

use serde::{Deserialize, Serialize};

use crate::framework::{easing::Easing, text::TextStyle, transforms::{mix, Track}};
use crate::gpu::{quad::{Affine, Quad}, SpriteBlend};

use super::{assets::{Assets, FontUsage}, hud::HudViewport, stage::Canvas};

/// `ModType`, in its declaration order (`AsOrdered` sorts by it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ModType {
    DifficultyReduction,
    DifficultyIncrease,
    Conversion,
    Automation,
    Fun,
    System,
}

impl ModType {
    /// `OsuColour.ForModType`.
    fn colour(self) -> [f32; 4] {
        let hex: [u8; 3] = match self {
            ModType::Automation => [0x66, 0xcc, 0xff],
            ModType::DifficultyIncrease => [0xff, 0x66, 0x66],
            ModType::DifficultyReduction => [0xb2, 0xff, 0x66],
            ModType::Conversion => [0x8c, 0x66, 0xff],
            ModType::Fun => [0xff, 0x66, 0xab],
            ModType::System => [0xff, 0xcc, 0x22],
        };
        [f32::from(hex[0]) / 255.0, f32::from(hex[1]) / 255.0, f32::from(hex[2]) / 255.0, 1.0]
    }
}

/// A mania mod: acronym, type and `OsuIcon` texture (`Icons/Mods/…`).
pub struct ModDef {
    pub acronym: &'static str,
    pub kind: ModType,
    pub icon: &'static str,
}

const fn def(acronym: &'static str, kind: ModType, icon: &'static str) -> ModDef {
    ModDef { acronym, kind, icon }
}

/// `ManiaRuleset.GetModsFor`, every type.
pub const MANIA_MODS: [ModDef; 40] = {
    use ModType::*;
    [
        def("EZ", DifficultyReduction, "mod-easy"),
        def("NF", DifficultyReduction, "mod-no-fail"),
        def("HT", DifficultyReduction, "mod-half-time"),
        def("DC", DifficultyReduction, "mod-daycore"),
        def("NR", DifficultyReduction, "mod-no-release"),
        def("HR", DifficultyIncrease, "mod-hard-rock"),
        def("SD", DifficultyIncrease, "mod-sudden-death"),
        def("PF", DifficultyIncrease, "mod-perfect"),
        def("DT", DifficultyIncrease, "mod-double-time"),
        def("NC", DifficultyIncrease, "mod-nightcore"),
        def("FI", DifficultyIncrease, "mod-fade-in"),
        def("HD", DifficultyIncrease, "mod-hidden"),
        def("CO", DifficultyIncrease, "mod-cover"),
        def("FL", DifficultyIncrease, "mod-flashlight"),
        def("AC", DifficultyIncrease, "mod-accuracy-challenge"),
        def("RD", Conversion, "mod-random"),
        def("DS", Conversion, "mod-dual-stages"),
        def("MR", Conversion, "mod-mirror"),
        def("DA", Conversion, "mod-difficulty-adjust"),
        def("CL", Conversion, "mod-classic"),
        def("IN", Conversion, "mod-invert"),
        def("CS", Conversion, "mod-constant-speed"),
        def("HO", Conversion, "mod-hold-off"),
        def("1K", Conversion, "mod-one-key"),
        def("2K", Conversion, "mod-two-keys"),
        def("3K", Conversion, "mod-three-keys"),
        def("4K", Conversion, "mod-four-keys"),
        def("5K", Conversion, "mod-five-keys"),
        def("6K", Conversion, "mod-six-keys"),
        def("7K", Conversion, "mod-seven-keys"),
        def("8K", Conversion, "mod-eight-keys"),
        def("9K", Conversion, "mod-nine-keys"),
        def("10K", Conversion, "mod-ten-keys"),
        def("AT", Automation, "mod-autoplay"),
        def("CN", Automation, "mod-cinema"),
        def("WU", Fun, "mod-wind-up"),
        def("WD", Fun, "mod-wind-down"),
        def("MU", Fun, "mod-muted"),
        def("AS", Fun, "mod-adaptive-speed"),
        def("SV2", System, "mod-score-v2"),
    ]
};

pub fn find(acronym: &str) -> Option<&'static ModDef> {
    MANIA_MODS.iter().find(|m| m.acronym == acronym)
}

/// `LegacyScoreEncoder.FIRST_LAZER_VERSION`.
pub(crate) const FIRST_LAZER_VERSION: i32 = 30_000_000;

/// The replay's mods as `LegacyScoreDecoder` reads them, `AsOrdered`:
/// the legacy mask through `ManiaRuleset.ConvertFromLegacyMods` (stable
/// replays also get Classic), replaced by the mods of lazer's score info.
pub fn replay_mods(bits: u32, version: i32, score_info: Option<&str>) -> Vec<&'static ModDef> {
    let lazer = score_info
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .and_then(|info| {
            let mods = info.get("mods")?.as_array()?.iter()
                .filter_map(|m| find(m.get("acronym")?.as_str()?))
                .collect::<Vec<_>>();
            Some(mods)
        });
    let mut mods = lazer.unwrap_or_else(|| {
        use crate::mods::bits::*;
        let has = |bit| bits & bit != 0;
        let mut acronyms = Vec::new();
        if has(NIGHTCORE) { acronyms.push("NC") } else if has(DOUBLE_TIME) { acronyms.push("DT") }
        if has(PERFECT) { acronyms.push("PF") } else if has(SUDDEN_DEATH) { acronyms.push("SD") }
        if has(CINEMA) { acronyms.push("CN") } else if has(AUTOPLAY) { acronyms.push("AT") }
        for (bit, acronym) in [
            (EASY, "EZ"), (FADE_IN, "FI"), (FLASHLIGHT, "FL"), (HALF_TIME, "HT"), (HARD_ROCK, "HR"), (HIDDEN, "HD"),
            (KEY1, "1K"), (KEY2, "2K"), (KEY3, "3K"), (KEY4, "4K"), (KEY5, "5K"), (KEY6, "6K"), (KEY7, "7K"),
            (KEY8, "8K"), (KEY9, "9K"), (KEY_COOP, "DS"), (NO_FAIL, "NF"), (RANDOM, "RD"), (MIRROR, "MR"),
            (SCORE_V2, "SV2"),
        ] {
            if has(bit) {
                acronyms.push(acronym);
            }
        }
        if version < FIRST_LAZER_VERSION {
            acronyms.push("CL");
        }
        acronyms.into_iter().filter_map(find).collect()
    });
    mods.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.acronym.cmp(b.acronym)));
    mods
}

/// `HasNonDefaultSettings` of a lazer score info mod: `APIMod` only
/// serialises settings that differ from their defaults.
pub fn has_non_default_settings(score_info: Option<&str>, acronym: &str) -> bool {
    score_info
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .and_then(|info| {
            let mods = info.get("mods")?.as_array()?.clone();
            let entry = mods.into_iter().find(|m| m.get("acronym").and_then(|a| a.as_str()) == Some(acronym))?;
            Some(!entry.get("settings")?.as_object()?.is_empty())
        })
        .unwrap_or(false)
}

/// `ModRateAdjust.ExtendedIconInformation`: a changed rate as "1.20x".
pub fn rate_information(rate: Option<crate::osr::RateMod>, acronym: &str) -> String {
    rate.filter(|m| m.acronym == acronym && !m.default_speed())
        .map_or_else(String::new, |m| format!("{:.2}x", m.speed))
}

/// One `ModIcon`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModIconSpec {
    pub kind: ModType,
    /// `Icons/Mods/…`.
    pub icon: Option<usize>,
    /// `ExtendedIconInformation`, shown in the extender when not empty.
    pub extended: String,
    /// `HasNonDefaultSettings`: the cog marker.
    pub adjusted: bool,
}

/// The replay's part of the scene, resolved on the native side.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplaySpec {
    /// The mods, in display order.
    pub mods: Vec<ModIconSpec>,
    /// `Icons/BeatmapDetails/mod-icon`.
    pub mod_background: Option<usize>,
    /// `Icons/BeatmapDetails/mod-icon-extender`.
    pub mod_extender: Option<usize>,
}

/// `HUDOverlay.TopRightElements`' margin and spacing.
const TOP_RIGHT_MARGIN: f32 = 10.0;
/// `ModDisplay.MOD_ICON_SCALE` of the 80 px `ModIcon`.
const ICON_SCALE: f32 = 0.6;
const ICON_SIZE: f32 = 80.0 * ICON_SCALE;
/// `ModIcon`'s extended content: 116 x 80 from x = 80 - 22, its text
/// (Torus Bold 34) 6 right of centre.
const EXTENDER_X: f32 = 80.0 - 22.0;
const EXTENDER_WIDTH: f32 = 116.0;
const EXTENDED_TEXT_SIZE: f32 = 34.0;
/// `ModIcon`'s adjustment marker: 20 px, centred at (64, 14).
const MARKER_SIZE: f32 = 20.0;
const MARKER_CENTRE: [f32; 2] = [64.0, 14.0];
/// `ModDisplay` spacing: expanded (5) and contracted (−25).
const EXPANDED_SPACING: f32 = 5.0;
const CONTRACTED_SPACING: f32 = -25.0;
/// `HUDOverlay.LoadComplete`: expanded for 1200 ms, then contracting over
/// 500 ms (OutQuint) as it is not hovered.
const EXPANDED_FOR: f64 = 1200.0;
const CONTRACT_DURATION: f64 = 500.0;
/// `HUDOverlay.LoadComplete` without a replay loaded: the mod display
/// stays for 2000 ms, then fades out over 200 ms.
const SHOWN_FOR: f64 = 2000.0;
const HIDE_DURATION: f64 = 200.0;
/// `FontAwesome.Solid.Cog` and `Circle`.
pub const COG: char = '\u{f013}';
pub const CIRCLE: char = '\u{f111}';

/// The mod display's horizontal spacing at `real`.
fn mod_spacing(real: f64) -> f32 {
    let mut track = Track::new(EXPANDED_SPACING);
    track.push(EXPANDED_FOR, CONTRACT_DURATION, CONTRACTED_SPACING, Easing::OutQuint);
    track.value(real)
}

/// The mod display's own alpha at `real`.
fn mod_alpha(real: f64) -> f32 {
    let mut track = Track::new(1.0f32);
    track.push(SHOWN_FOR, HIDE_DURATION, 0.0, Easing::None);
    track.value(real)
}

impl ReplaySpec {
    /// The top-right elements (the mod display) under the lowest
    /// top-right HUD component (`lowest_top`, HUD units).
    pub fn draw(
        &self, canvas: &mut Canvas<'_>, viewport: HudViewport, assets: &Assets,
        lowest_top: Option<f32>, hud_alpha: f32, real: f64,
    ) {
        let alpha = hud_alpha * mod_alpha(real);
        if alpha <= 0.0 {
            return;
        }
        let [w, h] = viewport.size;
        // `HUDOverlay.Update`: clamped to keep the elements on screen.
        let count = self.mods.len() as f32;
        let spacing = mod_spacing(real);
        let widths: f32 = self.mods.iter().map(icon_width).sum();
        let width = if count > 0.0 { widths + (count - 1.0) * spacing } else { 0.0 };
        let height = if count > 0.0 { ICON_SIZE } else { 0.0 };
        let top = lowest_top.filter(|_| h - height > 0.0).map_or(0.0, |y| y.clamp(0.0, h - height));
        let origin = [w - TOP_RIGHT_MARGIN - width, top + TOP_RIGHT_MARGIN];
        // `ReverseChildIDFillFlowContainer`: earlier icons are drawn on top.
        // The top-right elements are one of the HUD's hidden targets.
        canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            let mut x = origin[0];
            let xs: Vec<f32> = self.mods.iter().map(|m| {
                let at = x;
                x += icon_width(m) + spacing;
                at
            }).collect();
            for (m, x) in self.mods.iter().zip(xs).rev() {
                let at = viewport.to_screen.compose(&Affine::rect(x, origin[1], ICON_SCALE, ICON_SCALE));
                self.draw_icon(canvas, assets, at, m);
            }
        });

    }

    /// One `ModIcon` (80×80 before scale): the extender behind, then the
    /// hexagon tinted by type, the mod's icon at a tenth of the way from
    /// black to that colour, and the adjustment marker.
    pub(crate) fn draw_icon(&self, canvas: &mut Canvas<'_>, assets: &Assets, at: Affine, m: &ModIconSpec) {
        let colour = m.kind.colour();
        let dark = mix([0.0, 0.0, 0.0, 1.0], colour, 0.1);
        if !m.extended.is_empty() {
            if let Some(tex) = self.mod_extender.and_then(|i| assets.get(i)) {
                let rect = fit([EXTENDER_X, 0.0, EXTENDER_WIDTH, 80.0], tex.width, tex.height);
                canvas.sprite(at, rect, tex, super::stage::darken(colour, 2.8), SpriteBlend::Normal);
            }
            let style = TextStyle { size: EXTENDED_TEXT_SIZE, ..Default::default() };
            let bold = FontUsage::torus("Bold");
            let layout = assets.layout_text(bold, &m.extended, style);
            if let Some([top, bottom]) = glyph_extent(&layout) {
                // `UseFullGlyphHeight = false`: centred on the glyphs' own extent.
                let centre = [EXTENDER_X + EXTENDER_WIDTH / 2.0 + 6.0, 40.0];
                let text_at = at.compose(&Affine::rect(
                    centre[0] - layout.bounds[0] / 2.0, centre[1] - (bottom - top) / 2.0 - top, 1.0, 1.0,
                ));
                assets.draw_lazer_text(canvas, bold, text_at, &m.extended, style, colour, SpriteBlend::Normal);
            }
        }
        if let Some(tex) = self.mod_background.and_then(|i| assets.get(i)) {
            let rect = fit([0.0, 0.0, 80.0, 80.0], tex.width, tex.height);
            canvas.sprite(at, rect, tex, colour, SpriteBlend::Normal);
        }
        if let Some(tex) = m.icon.and_then(|i| assets.get(i)) {
            let (w, h) = (80.0 * 131.0 / 135.0, 80.0 * 92.0 / 135.0);
            let rect = fit([(80.0 - w) / 2.0, (80.0 - h) / 2.0, w, h], tex.width, tex.height);
            canvas.sprite(at, rect, tex, dark, SpriteBlend::Normal);
        }
        if let (true, Some(font)) = (m.adjusted, &assets.awesome_solid) {
            let [cx, cy] = MARKER_CENTRE;
            let marker = |size: f32| at.compose(&Affine::rect(cx - size / 2.0, cy - size / 2.0, size, size));
            if let Some(q) = icon_quad(font, CIRCLE, marker(MARKER_SIZE)) {
                canvas.push(Quad { colours: [dark; 4], ..q });
            }
            if let Some(q) = icon_quad(font, COG, marker(0.6 * MARKER_SIZE)) {
                canvas.push(Quad { colours: [colour; 4], ..q });
            }
        }
    }
}

/// `ModIcon` auto-sizes: the extender widens it only when shown.
pub(crate) fn unscaled_icon_width(m: &ModIconSpec) -> f32 {
    if m.extended.is_empty() { 80.0 } else { EXTENDER_X + EXTENDER_WIDTH }
}

fn icon_width(m: &ModIconSpec) -> f32 {
    unscaled_icon_width(m) * ICON_SCALE
}

/// The glyphs' vertical extent (top, bottom) in a full-height layout:
/// `TextBuilder` without `useFontSizeAsHeight` is the same layout moved up
/// to the top, as tall as this extent.
pub(crate) fn glyph_extent(layout: &crate::framework::text::TextLayout) -> Option<[f32; 2]> {
    let top = layout.glyphs.iter().map(|g| g.dst[1]).reduce(f32::min)?;
    let bottom = layout.glyphs.iter().map(|g| g.dst[1] + g.dst[3]).reduce(f32::max)?;
    Some([top, bottom])
}

/// `FillMode.Fit` of a texture into `rect`, centred.
fn fit(rect: [f32; 4], tex_w: f32, tex_h: f32) -> [f32; 4] {
    let scale = (rect[2] / tex_w).min(rect[3] / tex_h);
    let (w, h) = (tex_w * scale, tex_h * scale);
    [rect[0] + (rect[2] - w) / 2.0, rect[1] + (rect[3] - h) / 2.0, w, h]
}

/// A `SpriteIcon` glyph fitted into the unit square `to_screen` maps.
pub(crate) fn icon_quad(font: &super::assets::Font, glyph: char, to_screen: Affine) -> Option<Quad> {
    let g = font.font.glyph(glyph)?;
    let tex = font.pages.get(usize::from(g.page)).copied().flatten()?;
    let (w, h) = (f32::from(g.width), f32::from(g.height));
    let s = (1.0 / w).min(1.0 / h);
    let (dw, dh) = (w * s, h * s);
    let uv = [
        f32::from(g.x) / tex.width, f32::from(g.y) / tex.height,
        (f32::from(g.x) + w) / tex.width, (f32::from(g.y) + h) / tex.height,
    ];
    let q = Quad::new(tex.slot, to_screen.compose(&Affine::rect((1.0 - dw) / 2.0, (1.0 - dh) / 2.0, dw, dh)));
    Some(Quad { uv, ..q })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::bits::{DOUBLE_TIME, HIDDEN, KEY4, NIGHTCORE};

    fn acronyms(mods: &[&ModDef]) -> Vec<&'static str> {
        mods.iter().map(|m| m.acronym).collect()
    }

    #[test]
    fn stable_replays_convert_their_mask_and_gain_classic() {
        let mods = replay_mods(DOUBLE_TIME | NIGHTCORE | HIDDEN | KEY4, 20_260_101, None);
        assert_eq!(acronyms(&mods), ["HD", "NC", "4K", "CL"]);
        let lazer = replay_mods(DOUBLE_TIME, 30_000_019, None);
        assert_eq!(acronyms(&lazer), ["DT"]);
    }

    #[test]
    fn lazer_score_info_mods_replace_the_mask() {
        let json = r#"{"mods":[{"acronym":"MR"},{"acronym":"DT","settings":{"speed_change":1.3}},{"acronym":"NF"}]}"#;
        assert_eq!(acronyms(&replay_mods(DOUBLE_TIME, 30_000_019, Some(json))), ["NF", "DT", "MR"]);
    }

    #[test]
    fn rate_information_and_settings_marker_follow_the_score_info() {
        use crate::osr::RateMod;
        let dt = |speed, adjust_pitch| Some(RateMod { acronym: "DT", speed, adjust_pitch });
        assert_eq!(rate_information(dt(1.2, true), "DT"), "1.20x");
        assert_eq!(rate_information(dt(1.35, false), "DT"), "1.35x");
        assert_eq!(rate_information(dt(1.5, true), "DT"), "");
        assert_eq!(rate_information(dt(1.2, false), "MR"), "");
        let json = r#"{"mods":[{"acronym":"DT","settings":{"adjust_pitch":true}},{"acronym":"MR"},{"acronym":"CL","settings":{}}]}"#;
        assert!(has_non_default_settings(Some(json), "DT"));
        assert!(!has_non_default_settings(Some(json), "MR"));
        assert!(!has_non_default_settings(Some(json), "CL"));
        assert!(!has_non_default_settings(None, "DT"));
        let extended = ModIconSpec { kind: ModType::DifficultyIncrease, icon: None, extended: "1.20x".into(), adjusted: true };
        assert!((icon_width(&extended) - 174.0 * 0.6).abs() < 1e-4);
        assert_eq!(icon_width(&ModIconSpec { extended: String::new(), ..extended }), 48.0);
    }

    #[test]
    fn mod_display_contracts_after_1200_ms() {
        assert_eq!(mod_spacing(0.0), 5.0);
        assert_eq!(mod_spacing(1200.0), 5.0);
        assert_eq!(mod_spacing(1700.0), -25.0);
    }

    #[test]
    fn mod_display_fades_out_after_2000_ms() {
        assert_eq!(mod_alpha(0.0), 1.0);
        assert_eq!(mod_alpha(2000.0), 1.0);
        assert!((mod_alpha(2100.0) - 0.5).abs() < 1e-6);
        assert_eq!(mod_alpha(2200.0), 0.0);
    }
}
