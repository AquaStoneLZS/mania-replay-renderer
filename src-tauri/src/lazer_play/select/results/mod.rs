//! lazer's results screen after the play (decision D14): the
//! `SoloResultsScreen` that `SubmittingPlayer.CreateResults` pushes after a
//! local play, with the replay's expanded score panel among the beatmap's
//! local scores.
//!
//! Lazer source: osu.Game/Screens/Ranking/{ResultsScreen,SoloResultsScreen,
//! ScorePanelList,ScorePanel,ScorePanelTrackingContainer,ReplayDownloadButton,
//! RetryButton,CollectionButton,FavouriteButton}.cs,
//! osu.Game/Screens/Play/{Player,SubmittingPlayer}.cs
//! (`CreateResults`, `fadeOut`), osu.Game/OsuGame.cs (`ScreenChanged` shows
//! the toolbar), osu.Game/Screens/Footer/ScreenStackFooter.cs (the legacy back
//! button), osu.Game/Overlays/Toolbar/Toolbar.cs (`PopIn`),
//! osu.Game/Graphics/UserInterface/{GrayButton,DownloadButton,OsuAnimatedButton}.cs
//! and osu-framework osu.Framework/Screens/ScreenStack.cs.
//!
//! All times are real milliseconds; `r` runs from the push. The scores
//! are taken to arrive with the screen (the local fetch is immediate).

pub(super) mod accuracy;
mod panels;
mod legacy;
mod v2_panels;
pub(super) mod v2_rank;

use serde::{Deserialize, Serialize};

use super::{
    TOOLBAR_HEIGHT,
    colours::{WHITE, hex, opacity},
    spec::SelectSpec,
    wedges::Pen,
};
use crate::{
    framework::{easing::Easing, text::TextStyle},
    gpu::{SpriteBlend, quad::{Affine, BlurLayer, Container, EdgeEffect, EdgeEffectKind}},
    lazer_play::{
        assets::{Assets, FontUsage},
        hud::HudViewport,
        replay_overlay::ModIconSpec,
        stage::Canvas,
    },
};

pub use accuracy::{ACCURACY_TRANSFORM_DELAY, ACCURACY_TRANSFORM_DURATION, TEXT_APPEAR_DELAY};
pub(super) use v2_panels::rolling;

/// `Player.RESULTS_DISPLAY_DELAY`, the 50 ms repeat of its results
/// delegate, and `Player.fadeOut`'s 250 ms.
pub const RESULTS_DISPLAY_DELAY: f64 = 1000.0;
pub const PREPARE_REPEAT: f64 = 50.0;
pub const PLAYER_FADE_OUT: f64 = 250.0;
/// `ResultsScreen.BACKGROUND_BLUR`.
pub const BACKGROUND_BLUR: f32 = 10.0;
/// `TwoLayerButton.SIZE_EXTENDED.Y`: the bottom panel's height.
const BOTTOM_HEIGHT: f32 = 50.0;
/// `ResultsScreen.screen_height` (768 − the bottom panel).
const SCREEN_HEIGHT: f32 = 768.0 - BOTTOM_HEIGHT;
/// `ScorePanelList.panel_spacing` and `expanded_panel_spacing`.
const PANEL_SPACING: f32 = 5.0;
const EXPANDED_PANEL_SPACING: f32 = 15.0;
/// `Toolbar.transition_time`.
const TOOLBAR_TRANSITION: f64 = 500.0;

const SEMIBOLD: FontUsage = FontUsage::torus("SemiBold");
const AWESOME: FontUsage = FontUsage { family: "FontAwesome", weight: "Solid" };
const AWESOME_REGULAR: FontUsage = FontUsage { family: "FontAwesome", weight: "Regular" };
/// `FontAwesome.Solid.Download`, `Check`, `Redo`, `Book` and `Regular.Heart`.
const DOWNLOAD: char = '\u{f019}';
const CHECK: char = '\u{f00c}';
const REDO: char = '\u{f01e}';
const BOOK: char = '\u{f02d}';
const HEART: char = '\u{f004}';

/// `ScoreRank` names, D … XH (`strings::RANKS` order).
pub const RANK_NAMES: [&str; 8] = ["D", "C", "B", "A", "S", "SH", "X", "XH"];

/// lazer source (2026.1223.1-lazer): osu.Game/Screens/Play/ReplayPlayer.cs
/// and osu.Game/Skinning/{ArgonSkin,TrianglesSkin,LegacySkin}.cs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResultsLayout {
    #[default]
    Original,
    Argon,
    Legacy,
}

pub use legacy::LegacyAssets;

/// What the results screen shows, resolved natively.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultsSpec {
    pub layout: ResultsLayout,
    pub buttons: [String; 5],
    pub mods_label: String,
    pub ranks: [Option<usize>; 8],
    /// Only files with no other consumers can wait for the final judgement.
    pub deferred_ranks: [bool; 8],
    pub perfect_star: Option<usize>,
    pub perfect_sparkle: Option<usize>,
    pub perfect_text: Option<usize>,
    pub legacy: Option<LegacyAssets>,
    /// `RomanisableString` of the set's metadata, as `ShowUnicode` picks.
    pub title: String,
    pub artist: String,
    pub difficulty: String,
    pub creator: String,
    /// The star rating with the replay's mods, and the stored one
    /// (`DifficultyIcon` colours by it).
    pub stars: f64,
    pub stored_stars: f64,
    /// Whether the PP statistic is dimmed: an unranked status or mod.
    pub pp_dimmed: bool,
    pub username: String,
    /// `PlayedOnText` ("Played on …"), empty without a date.
    pub played_on: String,
    /// `StatisticDisplay` headers, upper-cased: accuracy, max combo, pp.
    pub headers: [String; 3],
    /// The contracted panels' title-cased max combo and accuracy labels.
    pub titles: [String; 2],
    /// Hit result names, Perfect … Miss: upper-cased and title-cased.
    pub results_upper: [String; 6],
    pub results_title: [String; 6],
    pub mods: Vec<ModIconSpec>,
    /// The beatmap's other local scores, best first.
    pub others: Vec<OtherScore>,
    /// Whether a collection holds the beatmap, and whether the set has an
    /// online ID (the favourite button).
    pub in_collection: bool,
    pub favourite: bool,
}

/// A local score shown as a contracted panel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OtherScore {
    pub username: String,
    pub total: i64,
    pub rank: String,
    pub max_combo: i64,
    pub accuracy: f64,
    /// Perfect … Miss.
    pub counts: [u32; 6],
    pub mods: Vec<ModIconSpec>,
}

/// The replay's final score, from the session's judgement (D14 ③).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Final {
    pub score: i64,
    pub accuracy: f64,
    pub max_combo: u32,
    /// Perfect … Miss.
    pub counts: [u32; 6],
    /// Index into [`RANK_NAMES`].
    pub rank: usize,
    pub pp: Option<f64>,
}

impl Final {
    /// `ScoreInfo.GetMaximumAchievableCombo`: every judged object breaks
    /// or extends the combo in mania.
    pub fn maximum_combo(&self) -> u32 {
        self.counts.iter().sum()
    }

    pub fn rank_name(&self) -> &'static str {
        RANK_NAMES[self.rank.min(RANK_NAMES.len() - 1)]
    }
}

/// The text the results screen draws.
pub fn texts(spec: &ResultsSpec) -> Vec<(FontUsage, String)> {
    match spec.layout {
        ResultsLayout::Original => {}
        ResultsLayout::Legacy => return legacy::texts(spec),
        ResultsLayout::Argon => {
            let mut texts = v2_panels::texts(spec);
            texts.extend(v2_rank::texts());
            return texts;
        }
    }
    let torus = |weight| FontUsage::torus(weight);
    let mut out = vec![
        (SEMIBOLD, spec.title.clone()),
        (SEMIBOLD, spec.artist.clone()),
        (SEMIBOLD, spec.difficulty.clone()),
        (SEMIBOLD, spec.creator.clone()),
        (SEMIBOLD, spec.username.clone()),
        (SEMIBOLD, spec.played_on.clone()),
        (SEMIBOLD, "…PERFECT".into()),
        (SEMIBOLD, "0123456789,.%x/".into()),
        (torus("Regular"), "mapped by …0123456789,.%/m".into()),
        (torus("Light"), "0123456789,m".into()),
        (torus("Medium"), "0123456789,m".into()),
        (torus("Bold"), "#0123456789".into()),
        (FontUsage { family: "Venera", weight: "Bold" }, "SABCDm".into()),
        (AWESOME, format!("{DOWNLOAD}{CHECK}{REDO}{BOOK}")),
        (AWESOME_REGULAR, HEART.to_string()),
    ];
    out.extend(spec.headers.iter().chain(&spec.titles).chain(&spec.results_upper).chain(&spec.results_title)
        .map(|s| (SEMIBOLD, s.clone())));
    for other in &spec.others {
        out.push((SEMIBOLD, other.username.clone()));
    }
    out.extend(spec.mods.iter().chain(spec.others.iter().flat_map(|o| &o.mods)).map(|m| (torus("Bold"), m.extended.clone())));
    out
}

pub(super) fn progress(elapsed: f64, duration: f64, easing: Easing) -> f32 {
    super::timeline::progress(elapsed, duration, easing)
}

pub(super) fn place(at: Affine, x: f32, y: f32) -> Affine {
    at.compose(&Affine::rect(x, y, 1.0, 1.0))
}

pub(super) fn style(size: f32) -> TextStyle<'static> {
    TextStyle { size, ..Default::default() }
}

/// `OsuSpriteText`'s default fixed-width exclusions
/// (`SpriteText.default_never_fixed_width_characters`).
pub(super) const NEVER_FIXED: &[char] = &['.', ',', ':', ' ', '\u{a0}', '\u{202f}'];

/// `ToString("N0")`.
pub(super) fn n0(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::new();
    if value < 0 {
        out.push('-');
    }
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `FormatUtils.FormatAccuracy`: floored to four decimals, `0.00%`.
pub(super) fn format_accuracy(accuracy: f64) -> String {
    format!("{:.2}%", (accuracy * 10000.0).floor() / 100.0)
}

/// `Toolbar.PopIn` after the player hid it: down from −40 over 500 ms
/// (OutQuint), in over 125. The screens sit below its bottom edge.
fn toolbar_state(r: f64) -> (f32, f32) {
    let y = -TOOLBAR_HEIGHT * (1.0 - progress(r, TOOLBAR_TRANSITION, Easing::OutQuint));
    (y, progress(r, TOOLBAR_TRANSITION / 4.0, Easing::OutQuint))
}

/// A panel slot in `ScorePanelList`'s flow: its left edge (UI) and
/// whether it is the expanded one, for the replay at `own` among
/// `count` panels, the expanded one scrolled to the centre.
fn slot_x(width: f32, own: usize, index: usize) -> f32 {
    use panels::{CONTRACTED_WIDTH, EXPANDED_WIDTH};
    let pitch = CONTRACTED_WIDTH + PANEL_SPACING;
    let expanded_left = width / 2.0 - EXPANDED_WIDTH / 2.0;
    if index < own {
        expanded_left - EXPANDED_PANEL_SPACING - (own - index) as f32 * pitch
    } else if index == own {
        expanded_left
    } else {
        expanded_left + EXPANDED_WIDTH + EXPANDED_PANEL_SPACING + PANEL_SPACING + (index - own - 1) as f32 * pitch
    }
}

/// `SoloResultsScreen.FetchScores` ordering (`OrderByTotalScore`; the
/// replay's panel was added first, so it leads equal totals): the
/// replay's index among all panels.
pub fn own_index(others: &[OtherScore], score: i64) -> usize {
    others.iter().filter(|o| o.total > score).count()
}

/// Draws the results screen `r` ms after the push: the background is the
/// caller's. `clock` is song select's clock (the toolbar's); `beat` is the
/// track's position in song select's clock (the back button's beats).
#[allow(clippy::too_many_arguments)]
pub fn draw(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, white: u32, viewport: HudViewport, pixel_ratio: f32,
    spec: &SelectSpec, results: &ResultsSpec, fin: &Final, assets: &Assets, r: f64, clock: f64, beat: f64,
) {
    let [width, height] = viewport.size;
    let (toolbar_y, toolbar_alpha) = toolbar_state(r);
    let top = TOOLBAR_HEIGHT + toolbar_y;
    let ui = viewport.to_screen;
    if results.layout == ResultsLayout::Original {
        draw_original(canvas, layers, white, viewport, pixel_ratio, spec, results, fin, assets, r, top);
    } else {
        // lazer source: osu.Game/Screens/RankingV2/SoloResultsScreenV2.cs, OnEntering.
        let scale = 1.01 - 0.01 * progress(r, 1000.0, Easing::OutQuint);
        let origin = [width * 0.5, (height + top) * 0.5];
        let screen = ui.compose(&Affine::rect(origin[0] * (1.0 - scale), origin[1] * (1.0 - scale), scale, scale));
        canvas.tinted(opacity(WHITE, progress(r, 400.0, Easing::OutQuint)), |canvas| {
            let mut pen = Pen { canvas, assets, white };
            if results.layout == ResultsLayout::Legacy {
                legacy::draw(&mut pen, screen, viewport.size, top, spec, results, fin, r);
            } else {
                let (body, size) = fit_score_and_rank(screen, viewport.size, top);
                v2_rank::draw(&mut pen, layers, body, size, pixel_ratio, results, fin, r);
                v2_panels::draw(&mut pen, body, spec, results, fin, r, beat);
                v2_panels::footer(&mut pen, screen, viewport.size, spec, results, r);
            }
        });
    }

    let mut pen = Pen { canvas, assets, white };
    if results.layout != ResultsLayout::Argon {
        if let Some(loader) = &spec.loader {
            super::loader::draw_back_popping_in(&mut pen, spec, loader, viewport, beat, r);
        }
    }
    if let Some(chrome) = &spec.chrome {
        if toolbar_alpha > 0.0 {
            let moved = HudViewport { to_screen: ui.compose(&Affine::rect(0.0, toolbar_y, 1.0, 1.0)), ..viewport };
            pen.canvas.tinted([1.0, 1.0, 1.0, toolbar_alpha], |canvas| {
                let mut pen = Pen { canvas, assets, white };
                chrome.draw_toolbar(&mut pen, spec, moved, clock);
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_original(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, white: u32, viewport: HudViewport, pixel_ratio: f32,
    spec: &SelectSpec, results: &ResultsSpec, fin: &Final, assets: &Assets, r: f64, top: f32,
) {
    let [width, height] = viewport.size;
    let ui = viewport.to_screen;
    // The scroll content is at least `screen_height` tall; the score
    // panel list fills it and centres its flow.
    let content = (height - top - BOTTOM_HEIGHT).max(SCREEN_HEIGHT);
    let centre_y = top + content / 2.0;
    let own = own_index(&results.others, fin.score);
    let ctx = panels::Ctx { assets, spec, results, pixel_ratio };
    for (i, other) in results.others.iter().enumerate() {
        let index = if i < own { i } else { i + 1 };
        let x = slot_x(width, own, index) + panels::CONTRACTED_WIDTH / 2.0;
        let mut pen = Pen { canvas, assets, white };
        panels::draw_contracted(&mut pen, &ctx, ui, [x, centre_y], other, index + 1, r);
    }
    let x = slot_x(width, own, own) + panels::EXPANDED_WIDTH / 2.0;
    {
        let mut pen = Pen { canvas, assets, white };
        panels::draw_expanded(&mut pen, layers, &ctx, ui, [x, centre_y], fin, r);
    }

    // The bottom panel: #333 under the buttons, in over 250 ms.
    let bottom = height - BOTTOM_HEIGHT;
    let alpha = progress(r, 250.0, Easing::None);
    let (assets_ref, white_ref) = (assets, white);
    canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        canvas.rect(ui, [0.0, bottom, width, BOTTOM_HEIGHT], hex(0x333333), SpriteBlend::Normal);
        let mut pen = Pen { canvas, assets: assets_ref, white: white_ref };
        draw_buttons(&mut pen, results, ui, [width / 2.0, bottom + BOTTOM_HEIGHT / 2.0], r);
    });
}

/// `GrayButton`: a 10-radius masked box (corner exponent 2.5, a faint
/// shadow) with a 13 px icon in the middle.
fn button_frame(at: Affine, size: [f32; 2]) -> Container {
    let mut frame = Container::new([0.0, 0.0, size[0], size[1]], at);
    frame.corner_radius = 10.0;
    frame.corner_exponent = 2.5;
    frame
}

/// `osu.Game/Graphics/OsuColour.cs`: `Gray4`, `Green`, `Gray9`.
const GRAY4: [f32; 4] = hex(0x444444);
const GREEN: [f32; 4] = hex(0x88b300);
const GRAY9: [f32; 4] = hex(0x999999);

/// The buttons flow, centred at `centre` (5 apart): the replay button
/// (300 wide; the replay is local, so `LocallyAvailable`), the retry
/// button (300 wide, green: `SubmittingPlayer.CreateResults` allows retry
/// after a local play), the collection button and, for an online set, the
/// favourite button (a guest's, disabled).
fn draw_buttons(pen: &mut Pen<'_, '_>, results: &ResultsSpec, ui: Affine, centre: [f32; 2], r: f64) {
    let mut widths = vec![300.0, 300.0, 75.0];
    if results.favourite {
        widths.push(75.0);
    }
    let total = widths.iter().sum::<f32>() + 5.0 * (widths.len() - 1) as f32;
    let mut x = centre[0] - total / 2.0;
    let y = centre[1] - 15.0;
    let shadow = EdgeEffect {
        kind: EdgeEffectKind::Shadow, colour: [0.0, 0.0, 0.0, 0.04], radius: 5.0, roundness: 0.0, offset: [0.0; 2], hollow: false,
    };
    // `DownloadButton.updateState(LocallyAvailable)`: green, the icon 8
    // left and the check grown to 13, over 500 ms (InOutExpo).
    let p = progress(r, 500.0, Easing::InOutExpo);
    for (i, &w) in widths.iter().enumerate() {
        let frame = button_frame(place(ui, x, y), [w, 30.0]);
        pen.canvas.edge(&frame, &shadow, 1.0);
        let (background, dim) = match i {
            0 => (crate::framework::transforms::mix(GRAY4, GREEN, p), WHITE),
            1 => (GREEN, WHITE),
            2 => (if results.in_collection { crate::framework::transforms::mix(GRAY4, GREEN, p) } else { GRAY4 }, WHITE),
            // Disabled: the content fades to Gray9 over 200 ms (OutQuint).
            _ => (GRAY4, crate::framework::transforms::mix(WHITE, GRAY9, progress(r, 200.0, Easing::OutQuint))),
        };
        let tint = |c: [f32; 4]| [c[0] * dim[0], c[1] * dim[1], c[2] * dim[2], c[3]];
        pen.canvas.masked_rect(&frame, frame.rect, tint(background), SpriteBlend::Normal);
        let (cx, cy) = (x + w / 2.0, y + 15.0);
        match i {
            0 => {
                icon(pen, ui, AWESOME, DOWNLOAD, [cx - 8.0 * p, cy], 13.0, tint(WHITE));
                let size = 13.0 * p;
                if size > 0.0 {
                    icon(pen, ui, AWESOME, CHECK, [cx + 8.0, cy], size, tint(WHITE));
                }
            }
            1 => icon(pen, ui, AWESOME, REDO, [cx, cy], 13.0, tint(WHITE)),
            2 => icon(pen, ui, AWESOME, BOOK, [cx, cy], 13.0, tint(WHITE)),
            _ => icon(pen, ui, AWESOME_REGULAR, HEART, [cx, cy], 13.0, tint(WHITE)),
        }
        x += w + 5.0;
    }
}

/// A `SpriteIcon` of `size` centred at `centre` (UI).
fn icon(pen: &mut Pen<'_, '_>, ui: Affine, font: FontUsage, symbol: char, centre: [f32; 2], size: f32, colour: [f32; 4]) {
    // The glyph stores are named `Family-Weight` (`FONT_STORES`).
    let name = format!("{}-{}", font.family, font.weight);
    let store = pen.assets.text.iter().find(|(n, _)| *n == name).map(|(_, f)| f)
        .or(pen.assets.awesome_solid.as_ref().filter(|_| font.weight == "Solid"));
    let to_screen = place(ui, centre[0] - size / 2.0, centre[1] - size / 2.0).compose(&Affine::rect(0.0, 0.0, size, size));
    if let Some(q) = store.and_then(|f| crate::lazer_play::replay_overlay::icon_quad(f, symbol, to_screen)) {
        pen.canvas.push(q.colour(colour));
    }
}

/// `opacity` re-exported for the panels.
pub(super) fn with_alpha(c: [f32; 4], alpha: f32) -> [f32; 4] {
    opacity(c, c[3] * alpha)
}

// Fit the two fixed-width panels together on narrow frames. Keep the
// toolbar and footer edge-to-edge and the rank centred between them.
fn fit_score_and_rank(screen: Affine, [width, height]: [f32; 2], top: f32) -> (Affine, [f32; 2]) {
    let min_width = v2_panels::SCORE_RIGHT + v2_rank::PANEL_WIDTH;
    if width >= min_width {
        return (screen, [width, height]);
    }
    let scale = width / min_width;
    let centre = (height + top - 50.0) / 2.0;
    let body = screen.compose(&Affine::rect(0.0, centre * (1.0 - scale), scale, scale));
    (body, [min_width, height])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_results_fit_the_rank_beside_the_score_without_stretching() {
        for width in [1024.0, 1228.8, 1365.333] {
            let (body, [w, _]) = fit_score_and_rank(Affine::IDENTITY, [width, 768.0], 50.0);
            assert!(body.apply(v2_panels::SCORE_RIGHT, 0.0).0 <= body.apply(w - v2_rank::PANEL_WIDTH, 0.0).0);
            assert_eq!(body.a, body.d);
            assert!((body.apply(w, 384.0).0 - width).abs() < 0.001);
            assert!((body.apply(w, 384.0).1 - 384.0).abs() < 0.001);
            if width > 1024.0 { assert_eq!(body, Affine::IDENTITY); }
        }
    }

    #[test]
    fn expanded_panel_is_centred_between_its_neighbours() {
        let w = 1365.333;
        assert!((slot_x(w, 2, 2) + 180.0 - w / 2.0).abs() < 1e-3);
        // The panel before ends 5 + 15 left of the expanded one's margin.
        assert!((slot_x(w, 2, 1) + 130.0 + 5.0 + 15.0 - slot_x(w, 2, 2)).abs() < 1e-3);
        assert!((slot_x(w, 2, 3) - (slot_x(w, 2, 2) + 360.0 + 15.0 + 5.0)).abs() < 1e-3);
        assert!((slot_x(w, 2, 4) - slot_x(w, 2, 3) - 135.0).abs() < 1e-3);
    }

    #[test]
    fn replay_follows_higher_totals_and_leads_ties() {
        let other = |total| OtherScore { total, ..Default::default() };
        let others = [other(900), other(800), other(700)];
        assert_eq!(own_index(&others, 850), 1);
        assert_eq!(own_index(&others, 800), 1);
        assert_eq!(own_index(&others, 1000), 0);
    }

    #[test]
    fn number_formats_match_lazer() {
        assert_eq!(n0(1_234_567), "1,234,567");
        assert_eq!(n0(999), "999");
        assert_eq!(format_accuracy(0.98765), "98.76%");
        assert_eq!(format_accuracy(1.0), "100.00%");
    }

    #[test]
    fn toolbar_returns_over_half_a_second() {
        assert_eq!(toolbar_state(0.0), (-TOOLBAR_HEIGHT, 0.0));
        let (y, alpha) = toolbar_state(125.0);
        assert_eq!(alpha, 1.0);
        assert!(y < 0.0);
        assert_eq!(toolbar_state(500.0).0, 0.0);
    }
}
