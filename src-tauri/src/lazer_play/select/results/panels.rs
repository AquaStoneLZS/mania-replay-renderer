//! The score panels: the replay's expanded panel and the local scores'
//! contracted ones.
//!
//! Lazer source: osu.Game/Screens/Ranking/ScorePanel.cs,
//! osu.Game/Screens/Ranking/Expanded/{ExpandedPanelTopContent,ExpandedPanelMiddleContent,
//! PlayedOnText,TotalScoreCounter}.cs, osu.Game/Screens/Ranking/Expanded/Statistics/
//! {StatisticDisplay,CounterStatistic,StatisticCounter,AccuracyStatistic,ComboStatistic,
//! HitResultStatistic,PerformanceStatistic}.cs, osu.Game/Screens/Ranking/Contracted/
//! {ContractedPanelTopContent,ContractedPanelMiddleContent}.cs, osu.Game/Users/CoverBackground.cs,
//! osu.Game/Users/Drawables/{UpdateableAvatar,ClickableUsername}.cs,
//! osu.Game/Beatmaps/Drawables/DifficultyIcon.cs, osu.Game/Screens/Play/HUD/ModDisplay.cs,
//! osu.Game/Graphics/UserInterface/RollingCounter.cs, osu.Game/Rulesets/Ruleset.cs
//! (`GetHitResultsForDisplay`) and osu.Game/Graphics/OsuColour.cs (`ForHitResult`).

use super::{
    Final, OtherScore, ResultsSpec, accuracy, format_accuracy, n0, place, progress, style, with_alpha, NEVER_FIXED,
};
use crate::{
    framework::{easing::{Easing, value_at}, text::TextStyle},
    gpu::{SpriteBlend, quad::{Affine, BlurLayer, Container, EdgeEffect, EdgeEffectKind, Quad}},
    lazer_play::{
        assets::FontUsage,
        judgement,
        replay_overlay::{ReplaySpec, glyph_extent, unscaled_icon_width},
        select::{
            colours::{WHITE, for_star_difficulty, hex, opacity},
            details::truncate,
            panels::{RankTriangles, rank_pill},
            spec::SelectSpec,
            wedges::{self, Pen},
        },
        stage::Canvas,
    },
};

/// `ScorePanel` sizes and timings.
pub const CONTRACTED_WIDTH: f32 = 130.0;
const CONTRACTED_HEIGHT: f32 = 385.0;
pub const EXPANDED_WIDTH: f32 = 360.0;
const EXPANDED_HEIGHT: f32 = 586.0;
const EXPANDED_TOP_LAYER_HEIGHT: f32 = 53.0;
const CONTRACTED_TOP_LAYER_HEIGHT: f32 = 30.0;
const RESIZE_DURATION: f64 = 200.0;
const TOP_LAYER_EXPAND_DELAY: f64 = 100.0;
const TOP_LAYER_EXPAND_DURATION: f64 = 200.0;
const CONTENT_FADE_DURATION: f64 = 50.0;
/// The panel's `vertical_fudge`.
const VERTICAL_FUDGE: f32 = 20.0;
/// `ExpandedPanelMiddleContent.padding`.
const PADDING: f32 = 10.0;
/// The top layer's height (its content anchors to its top).
const TOP_LAYER_HEIGHT: f32 = 120.0;

const SEMIBOLD: FontUsage = FontUsage::torus("SemiBold");
const REGULAR: FontUsage = FontUsage::torus("Regular");
const LIGHT: FontUsage = FontUsage::torus("Light");
const MEDIUM: FontUsage = FontUsage::torus("Medium");
const BOLD: FontUsage = FontUsage::torus("Bold");
const NORMAL: SpriteBlend = SpriteBlend::Normal;

pub(super) struct Ctx<'a> {
    pub assets: &'a crate::lazer_play::assets::Assets,
    pub spec: &'a SelectSpec,
    pub results: &'a ResultsSpec,
    pub pixel_ratio: f32,
}

/// The panel's size `r` ms after it loaded: `audioContent` resizes from
/// 40 over `RESIZE_DURATION` (OutQuint).
fn panel_size(r: f64, size: [f32; 2]) -> [f32; 2] {
    let p = progress(r, RESIZE_DURATION, Easing::OutQuint);
    [40.0 + (size[0] - 40.0) * p, 40.0 + (size[1] - 40.0) * p]
}

/// The layers part by `height` from `RESIZE_DURATION + TOP_LAYER_EXPAND_DELAY`.
fn layer_offset(r: f64, height: f32) -> f32 {
    height / 2.0 * progress(r - RESIZE_DURATION - TOP_LAYER_EXPAND_DELAY, TOP_LAYER_EXPAND_DURATION, Easing::OutQuint)
}

/// The contents fade in with the parting (`FadeIn(content_fade_duration)`).
fn content_alpha(r: f64) -> f32 {
    progress(r - RESIZE_DURATION - TOP_LAYER_EXPAND_DELAY, CONTENT_FADE_DURATION, Easing::None)
}

fn layer(at: Affine, rect: [f32; 4]) -> Container {
    let mut frame = Container::new(rect, at);
    frame.corner_radius = 20.0;
    frame.corner_exponent = 2.5;
    frame
}

/// `CoverBackground` without a cover URL: a black gradient (0.1 → 0.75)
/// under the panel's own tint (white at half alpha → #444 clear), loaded
/// 300 ms in and faded in over 400.
fn cover(pen: &mut Pen<'_, '_>, frame: &Container, r: f64) {
    let fade = progress(r - 300.0, 400.0, Easing::None);
    if fade <= 0.0 {
        return;
    }
    let [x, y, w, h] = frame.rect;
    let q = Quad::new(pen.white, frame.to_screen.compose(&Affine::rect(x, y, w, h)));
    let top = [0.0, 0.0, 0.0, 0.1 * 0.5 * fade];
    let bottom = [0.0, 0.0, 0.0, 0.0];
    pen.canvas.push(q.gradient_vertical(top, bottom).masked(frame.mask()));
}

/// `UpdateableAvatar` (guest): loaded 200 ms after its content shows,
/// faded in as the select leaderboard's rows do.
fn avatar(pen: &mut Pen<'_, '_>, ctx: &Ctx<'_>, frame: &Container, r: f64) {
    let Some(texture) = ctx.spec.guest_avatar.and_then(|i| ctx.assets.get(i)) else { return };
    let elapsed = r - RESIZE_DURATION - TOP_LAYER_EXPAND_DELAY - 200.0;
    if elapsed <= 0.0 {
        return;
    }
    let alpha = (elapsed / 200.0).min(1.0) as f32 * progress(elapsed, 300.0, Easing::OutQuint);
    let [x, y, w, h] = frame.rect;
    let q = Quad::new(texture.slot, frame.to_screen.compose(&Affine::rect(x, y, w, h)));
    pen.canvas.push(q.colour(opacity(WHITE, alpha)).masked(frame.mask()));
}

/// Text top-centred at (x, y) in `at`; returns its size.
fn centred(pen: &mut Pen<'_, '_>, at: Affine, x: f32, y: f32, font: FontUsage, text: &str, style: TextStyle, colour: [f32; 4]) -> [f32; 2] {
    let [w, _] = pen.measure(font, text, style);
    pen.text(place(at, x - w / 2.0, y), font, text, style, colour, true, None)
}

/// `RollingCounter` at `r`: from 0 to `value`, set at `start`, over
/// `duration` (integers round half to even).
fn rolled(r: f64, start: f64, duration: f64, value: f64, easing: Easing, integer: bool) -> f64 {
    if r < start {
        return 0.0;
    }
    let v = value_at(r.min(start + duration), 0.0, value, start, start + duration, easing);
    if integer { v.round_ties_even() } else { v }
}

/// The replay's expanded panel, its `audioContent` centred at `centre`
/// before the fudge.
pub(super) fn draw_expanded(
    pen: &mut Pen<'_, '_>, layers: &mut Vec<BlurLayer>, ctx: &Ctx<'_>, ui: Affine, centre: [f32; 2], fin: &Final, r: f64,
) {
    let [w, h] = panel_size(r, [EXPANDED_WIDTH, EXPANDED_HEIGHT]);
    let (cx, cy) = (centre[0], centre[1] + VERTICAL_FUDGE);
    let (left, top) = (cx - w / 2.0, cy - h / 2.0);
    let offset = layer_offset(r, EXPANDED_TOP_LAYER_HEIGHT);
    let alpha = content_alpha(r);
    // The top layer shows (at once) when the layers part, behind the
    // middle layer.
    let top_layer = top - offset;
    let (assets, white) = (pen.assets, pen.white);
    if r >= RESIZE_DURATION + TOP_LAYER_EXPAND_DELAY {
        let frame = layer(ui, [left, top_layer, w, TOP_LAYER_HEIGHT]);
        let q = Quad::new(pen.white, ui.compose(&Affine::rect(left, top_layer, w, TOP_LAYER_HEIGHT)));
        pen.canvas.push(q.gradient_vertical(hex(0x444444), hex(0x333333)).masked(frame.mask()));
        pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            draw_expanded_top(&mut Pen { canvas, assets, white }, ctx, ui, [cx, top_layer], r);
        });
    }
    let middle = top + offset;
    let frame = layer(ui, [left, middle, w, h]);
    let q = Quad::new(pen.white, ui.compose(&Affine::rect(left, middle, w, h)));
    pen.canvas.push(q.gradient_vertical(hex(0x555555), hex(0x333333)).masked(frame.mask()));
    cover(pen, &frame, r);
    if alpha <= 0.0 {
        return;
    }
    pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        // `Masking = true` on the content: clipped to the middle layer.
        let (x0, y0) = ui.apply(left, middle);
        let (x1, y1) = ui.apply(left + w, middle + h);
        canvas.clipped([x0, y0, x1, y1], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            draw_expanded_middle(&mut pen, layers, ctx, ui, [left, middle, w, h], fin, r);
        });
    });
}

/// `ExpandedPanelTopContent`: the avatar (80, corner 20) over the
/// username, centred on the top layer's top edge.
fn draw_expanded_top(pen: &mut Pen<'_, '_>, ctx: &Ctx<'_>, ui: Affine, anchor: [f32; 2], r: f64) {
    let name = truncate(pen, SEMIBOLD, &ctx.results.username, style(16.0), EXPANDED_WIDTH - 2.0 * PADDING);
    let [_, name_h] = pen.measure(SEMIBOLD, &name, style(16.0));
    let height = 80.0 + name_h;
    let y = anchor[1] - height / 2.0;
    let frame = layer(ui, [anchor[0] - 40.0, y, 80.0, 80.0]);
    avatar(pen, ctx, &frame, r);
    centred(pen, ui, anchor[0], y + 80.0, SEMIBOLD, &name, style(16.0), WHITE);
}

fn draw_expanded_middle(
    pen: &mut Pen<'_, '_>, layers: &mut Vec<BlurLayer>, ctx: &Ctx<'_>, ui: Affine, rect: [f32; 4], fin: &Final, r: f64,
) {
    let results = ctx.results;
    let [left, top, w, h] = rect;
    let cx = left + w / 2.0;
    let inner = EXPANDED_WIDTH - PADDING * 2.0;
    let mut y = top + PADDING;
    // `ClickableMetadata`: title (20) and artist (14), truncated.
    let title = truncate(pen, SEMIBOLD, &results.title, style(20.0), inner);
    y += centred(pen, ui, cx, y, SEMIBOLD, &title, style(20.0), WHITE)[1];
    let artist = truncate(pen, SEMIBOLD, &results.artist, style(14.0), inner);
    y += centred(pen, ui, cx, y, SEMIBOLD, &artist, style(14.0), WHITE)[1];
    // The circle's 230-high container, 40 below.
    y += 40.0;
    let silver = matches!(fin.rank, 5 | 7);
    accuracy::draw(pen.canvas, layers, pen.assets, ui, [cx, y + 115.0], 230.0, fin, silver, ctx.pixel_ratio, r);
    y += 230.0;
    // `TotalScoreCounter`: shown and rolled at `ACCURACY_TRANSFORM_DELAY`.
    let score_style = TextStyle { size: 60.0, spacing: -5.0, fixed_width: Some(NEVER_FIXED) };
    let delay = accuracy::ACCURACY_TRANSFORM_DELAY;
    let total = rolled(r, delay, accuracy::ACCURACY_TRANSFORM_DURATION, fin.score as f64, Easing::OutPow10, true);
    let text = n0(total as i64);
    let score_h = pen.measure(LIGHT, &text, score_style)[1];
    if r >= delay {
        centred(pen, ui, cx, y, LIGHT, &text, score_style, WHITE);
    }
    y += score_h + 5.0;
    y += draw_difficulty_row(pen, ctx, ui, cx, y, r);
    // The difficulty name (16) and "mapped by" (12).
    let difficulty = truncate(pen, SEMIBOLD, &results.difficulty, style(16.0), inner);
    y += centred(pen, ui, cx, y, SEMIBOLD, &difficulty, style(16.0), WHITE)[1];
    if !results.creator.is_empty() {
        let prefix = "mapped by ";
        let [pw, ph] = pen.measure(REGULAR, prefix, style(12.0));
        let [nw, nh] = pen.measure(SEMIBOLD, &results.creator, style(12.0));
        let x = cx - (pw + nw) / 2.0;
        pen.text(place(ui, x, y), REGULAR, prefix, style(12.0), WHITE, true, None);
        pen.text(place(ui, x + pw, y), SEMIBOLD, &results.creator, style(12.0), WHITE, true, None);
        y += ph.max(nh);
    }
    // The statistics flow, 20 below.
    y += 20.0;
    let maximum = fin.maximum_combo();
    let top_stats = [
        (results.headers[0].as_str(), Stat::Accuracy(fin.accuracy), WHITE),
        (results.headers[1].as_str(), Stat::Combo(fin.max_combo, maximum), WHITE),
        (results.headers[2].as_str(), Stat::Performance(fin.pp), WHITE),
    ];
    let column = inner / 3.0;
    let mut stat_h = 0.0f32;
    for (i, (header, stat, colour)) in top_stats.iter().enumerate() {
        let appear = delay + 200.0 * i as f64;
        let dim = if matches!(stat, Stat::Performance(_)) && results.pp_dimmed { 0.5 } else { 1.0 };
        stat_h = draw_statistic(pen, ui, [left + PADDING + column * i as f32, y], column, header, *colour, stat, dim, r - appear);
    }
    y += stat_h + 5.0;
    let column = inner / 6.0;
    for i in 0..6 {
        let appear = delay + 200.0 * (3 + i) as f64;
        // `ForHitResult`; `judgement::colour` is worst first.
        let colour = judgement::colour(5 - i);
        draw_statistic(pen, ui, [left + PADDING + column * i as f32, y], column, &results.results_upper[i], colour,
            &Stat::Count(fin.counts[i]), 1.0, r - appear);
    }
    // `PlayedOnText` at the bottom centre (10, SemiBold).
    if !results.played_on.is_empty() {
        let [pw, ph] = pen.measure(SEMIBOLD, &results.played_on, style(10.0));
        pen.text(place(ui, cx - pw / 2.0, top + h - PADDING - ph), SEMIBOLD, &results.played_on, style(10.0), WHITE, true, None);
    }
}

/// The star rating, difficulty icon and mods row (5 apart, centred,
/// each vertically centred); returns its height.
fn draw_difficulty_row(pen: &mut Pen<'_, '_>, ctx: &Ctx<'_>, ui: Affine, cx: f32, y: f32, r: f64) -> f32 {
    let results = ctx.results;
    let star_w = wedges::star_pill_width(pen, results.stars);
    // `ModDisplay` always expanded: icons at 0.6, 5 apart, the display at 0.5.
    let mods_w = if results.mods.is_empty() {
        0.0
    } else {
        (results.mods.iter().map(|m| unscaled_icon_width(m) * 0.6).sum::<f32>() + 5.0 * (results.mods.len() - 1) as f32) * 0.5
    };
    let mods_h = if results.mods.is_empty() { 0.0 } else { 80.0 * 0.6 * 0.5 };
    let height = wedges::STAR_PILL_HEIGHT.max(20.0).max(mods_h);
    let total = star_w + 5.0 + 20.0 + 5.0 + mods_w;
    let mut x = cx - total / 2.0;
    let mid = y + height / 2.0;
    // `StarRatingDisplay` fades in over 300 ms (InQuint) on load.
    let star_alpha = progress(r, 300.0, Easing::InQuint);
    let (assets, white) = (pen.assets, pen.white);
    pen.canvas.tinted([1.0, 1.0, 1.0, star_alpha], |canvas| {
        let mut pen = Pen { canvas, assets, white };
        wedges::star_pill(&mut pen, place(ui, x, mid - wedges::STAR_PILL_HEIGHT / 2.0), results.stars);
    });
    x += star_w + 5.0;
    draw_difficulty_icon(pen, ctx, ui, [x, mid - 10.0], 20.0);
    x += 20.0 + 5.0;
    let replay = ReplaySpec { mod_background: ctx.spec.mod_background, mod_extender: ctx.spec.mod_extender, ..Default::default() };
    for m in &results.mods {
        let at = ui.compose(&Affine::rect(x, mid - mods_h / 2.0, 0.3, 0.3));
        replay.draw_icon(pen.canvas, pen.assets, at, m);
        x += unscaled_icon_width(m) * 0.3 + 2.5;
    }
    height
}

/// `DifficultyIcon`: a circle in the stored rating's colour (a faint
/// shadow) under the ruleset icon fitted to it.
fn draw_difficulty_icon(pen: &mut Pen<'_, '_>, ctx: &Ctx<'_>, ui: Affine, at: [f32; 2], size: f32) {
    let mut circle = Container::new([0.0, 0.0, size, size], place(ui, at[0], at[1]));
    circle.corner_radius = size / 2.0;
    let shadow = EdgeEffect {
        kind: EdgeEffectKind::Shadow, colour: [0.0, 0.0, 0.0, 0.06], radius: 3.0, roundness: 0.0, offset: [0.0; 2], hollow: false,
    };
    pen.canvas.edge(&circle, &shadow, 1.0);
    pen.canvas.masked_rect(&circle, circle.rect, for_star_difficulty(ctx.results.stored_stars), NORMAL);
    pen.icon(ctx.spec.ruleset_icon, place(ui, at[0], at[1]), size, WHITE);
}

enum Stat {
    Accuracy(f64),
    Combo(u32, u32),
    Performance(Option<f64>),
    Count(u32),
}

/// A `StatisticDisplay` at `at` (top-left, UI) of `width`: the 12-high
/// header pill (#222) and, from its `Appear` (`elapsed` ≥ 0), the value
/// fading in over 100 ms and rolling up. Returns its height.
#[allow(clippy::too_many_arguments)]
fn draw_statistic(
    pen: &mut Pen<'_, '_>, ui: Affine, at: [f32; 2], width: f32, header: &str, header_colour: [f32; 4], stat: &Stat,
    dim: f32, elapsed: f64,
) -> f32 {
    let duration = accuracy::ACCURACY_TRANSFORM_DURATION;
    let value_style = TextStyle { size: 20.0, spacing: -2.0, fixed_width: Some(NEVER_FIXED) };
    let (assets, white) = (pen.assets, pen.white);
    let mut height = 12.0 + value_style.size;
    pen.canvas.tinted([1.0, 1.0, 1.0, dim], |canvas| {
        let mut pen = Pen { canvas, assets, white };
        let mut pill = Container::new([0.0, 0.0, width, 12.0], place(ui, at[0], at[1]));
        pill.corner_radius = 6.0;
        pen.canvas.masked_rect(&pill, pill.rect, hex(0x222222), NORMAL);
        centred(&mut pen, ui, at[0] + width / 2.0, at[1], SEMIBOLD, header, style(12.0), header_colour);
        if elapsed < 0.0 {
            return;
        }
        let alpha = progress(elapsed, 100.0, Easing::None);
        let (text, max) = match stat {
            // `FormatAccuracy` over half the duration (OutQuad).
            Stat::Accuracy(value) => (format_accuracy(rolled(elapsed, 0.0, duration / 2.0, *value, Easing::OutQuad, false)), None),
            Stat::Combo(combo, maximum) => {
                (format!("{}", rolled(elapsed, 0.0, duration, f64::from(*combo), Easing::OutPow10, true)), Some(format!("/{maximum}")))
            }
            // `Math.Round(pp, MidpointRounding.AwayFromZero)`; no value: 0.
            Stat::Performance(pp) => {
                let target = pp.map_or(0.0, f64::round);
                (format!("{}", rolled(elapsed, 0.0, duration, target, Easing::OutPow10, true)), None)
            }
            Stat::Count(count) => (format!("{}", rolled(elapsed, 0.0, duration, f64::from(*count), Easing::OutPow10, true)), None),
        };
        let max_style = TextStyle { size: 12.0, spacing: -2.0, fixed_width: Some(NEVER_FIXED) };
        let [tw, th] = pen.measure(REGULAR, &text, value_style);
        let [mw, mh] = max.as_ref().map_or([0.0; 2], |m| pen.measure(REGULAR, m, max_style));
        // `ComboStatistic`: "PERFECT" 10 to the right, half the duration in.
        let perfect = match stat {
            Stat::Combo(combo, maximum) if combo == maximum => Some(elapsed - duration / 2.0),
            _ => None,
        };
        let perfect_style = style(11.0);
        let perfect_layout = pen.assets.layout_text(SEMIBOLD, "PERFECT", perfect_style);
        // The PERFECT text starts at `Alpha = 0`; a non-present drawable is
        // skipped by `FlowContainer.FlowingChildren` and by autosize, so it only
        // widens the centred row once it fades in (lazer source:
        // osu.Game/Screens/Ranking/Expanded/Statistics/ComboStatistic.cs,
        // osu-framework osu.Framework/Graphics/Containers/FlowContainer.cs).
        let perfect_alpha = perfect.map_or(0.0, |since| alpha * progress(since, 50.0, Easing::None));
        let perfect_w = if perfect_alpha > 0.0 { 10.0 + perfect_layout.bounds[0] } else { 0.0 };
        let row_w = tw + mw + perfect_w;
        let x = at[0] + (width - row_w) / 2.0;
        let y = at[1] + 12.0;
        pen.text(place(ui, x, y), REGULAR, &text, value_style, with_alpha(WHITE, alpha), true, None);
        if let Some(max) = &max {
            pen.text(place(ui, x + tw, y + th - mh), REGULAR, max, max_style, with_alpha(WHITE, alpha), true, None);
        }
        if perfect.is_some() {
            let a = perfect_alpha;
            if a > 0.0 {
                // `UseFullGlyphHeight = false`, centred on the counter row;
                // a vertical gradient #66FFCC → #FF9AD7.
                let [g0, g1] = glyph_extent(&perfect_layout).unwrap_or([0.0, 11.0]);
                let py = y + th / 2.0 - (g1 - g0) / 2.0 - g0;
                let mut quads = Vec::new();
                let p = place(ui, x + tw + mw + 10.0, py);
                pen.assets.draw_lazer_text(&mut Canvas::new(&mut quads, white), SEMIBOLD, p, "PERFECT", perfect_style, WHITE, NORMAL);
                let (top, bottom) = (hex(0x66ffcc), hex(0xff9ad7));
                let (_, y0) = p.apply(0.0, g0);
                let (_, y1) = p.apply(0.0, g1);
                for mut q in quads {
                    let (_, qy0) = q.xform.apply(0.0, 0.0);
                    let (_, qy1) = q.xform.apply(0.0, 1.0);
                    let f = |y: f32| ((y - y0) / (y1 - y0).max(1e-3)).clamp(0.0, 1.0);
                    let mix = |k: f32| with_alpha(crate::framework::transforms::mix(top, bottom, k), a);
                    let (c0, c1) = (mix(f(qy0)), mix(f(qy1)));
                    q.colours = [c0, c1, c0, c1];
                    pen.canvas.push(q);
                }
            }
        }
        height = 12.0 + th;
    });
    height
}

/// A local score's contracted panel, its `audioContent` centred at
/// `centre` before the fudge, ranked `position`.
pub(super) fn draw_contracted(
    pen: &mut Pen<'_, '_>, ctx: &Ctx<'_>, ui: Affine, centre: [f32; 2], score: &OtherScore, position: usize, r: f64,
) {
    let [w, h] = panel_size(r, [CONTRACTED_WIDTH, CONTRACTED_HEIGHT]);
    let (cx, cy) = (centre[0], centre[1] + VERTICAL_FUDGE);
    let (left, top) = (cx - w / 2.0, cy - h / 2.0);
    let offset = layer_offset(r, CONTRACTED_TOP_LAYER_HEIGHT);
    let alpha = content_alpha(r);
    let colour = hex(0x353535);
    let top_layer = top - offset;
    let (assets, white) = (pen.assets, pen.white);
    if r >= RESIZE_DURATION + TOP_LAYER_EXPAND_DELAY {
        let frame = layer(ui, [left, top_layer, w, TOP_LAYER_HEIGHT]);
        pen.canvas.masked_rect(&frame, frame.rect, colour, NORMAL);
        // `ContractedPanelTopContent`: "#n" (Bold 18) 6 below the top.
        pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            centred(&mut pen, ui, cx, top_layer + 6.0, BOLD, &format!("#{position}"), style(18.0), WHITE);
        });
    }
    let middle = top + offset;
    let frame = layer(ui, [left, middle, w, h]);
    pen.canvas.masked_rect(&frame, frame.rect, colour, NORMAL);
    cover(pen, &frame, r);
    if alpha <= 0.0 {
        return;
    }
    pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        draw_contracted_middle(&mut Pen { canvas, assets, white }, ctx, ui, [left, middle, w, h], score, position, r);
    });
}

/// Keeps the contracted panels' badge triangles apart from other seeds.
const CONTRACTED_TRIANGLES_SEED: u64 = 0x434F_4E54;

fn draw_contracted_middle(
    pen: &mut Pen<'_, '_>, ctx: &Ctx<'_>, ui: Affine, rect: [f32; 4], score: &OtherScore, position: usize, r: f64,
) {
    let results = ctx.results;
    let [left, top, w, h] = rect;
    let cx = left + w / 2.0;
    // The upper cell: a #444 box (corner 20, a 1-radius shadow 2 down)
    // over the 45-high score row.
    let upper = layer(ui, [left, top, w, h - 45.0]);
    let shadow = EdgeEffect {
        kind: EdgeEffectKind::Shadow, colour: [0.0, 0.0, 0.0, 0.25], radius: 1.0, roundness: 0.0, offset: [0.0, 2.0], hollow: false,
    };
    pen.canvas.edge(&upper, &shadow, 1.0);
    pen.canvas.masked_rect(&upper, upper.rect, hex(0x444444), NORMAL);
    cover(pen, &upper, r);
    // The flow: padded 10, 10 apart.
    let inner = w - 20.0;
    let mut y = top + 10.0;
    let mut avatar_frame = layer(ui, [cx - 55.0, y, 110.0, 110.0]);
    avatar_frame.corner_exponent = 2.5;
    let avatar_shadow = EdgeEffect {
        kind: EdgeEffectKind::Shadow, colour: [0.0, 0.0, 0.0, 0.15], radius: 8.0, roundness: 0.0, offset: [0.0, 1.0], hollow: false,
    };
    pen.canvas.edge(&avatar_frame, &avatar_shadow, 1.0);
    avatar(pen, ctx, &avatar_frame, r);
    y += 110.0 + 10.0;
    y += centred(pen, ui, cx, y, SEMIBOLD, &score.username, style(16.0), WHITE)[1] + 10.0;
    let row = |pen: &mut Pen<'_, '_>, y: f32, key: &str, value: &str| {
        let s = style(12.0);
        let [_, kh] = pen.text(place(ui, left + 10.0, y), SEMIBOLD, key, s, WHITE, true, None);
        let [vw, _] = pen.measure(SEMIBOLD, value, s);
        pen.text(place(ui, left + 10.0 + inner - vw, y), SEMIBOLD, value, s, hex(0xffdd55), true, None);
        kh
    };
    // The hit results (none of mania's are bonus), 5 apart.
    for i in 0..6 {
        y += row(pen, y, &results.results_title[i], &score.counts[i].to_string()) + 5.0;
    }
    // 10 below (the flow's 10 and the margin's 10, less the last 5).
    y += 10.0 - 5.0 + 10.0;
    y += row(pen, y, &results.titles[0], &format!("x{}", score.max_combo)) + 5.0;
    y += row(pen, y, &results.titles[1], &format_accuracy(score.accuracy)) + 10.0;
    // The difficulty icon (20, 2 right margin) and mods at 0.3 (6 up),
    // 3 apart, centred.
    let replay = ReplaySpec { mod_background: ctx.spec.mod_background, mod_extender: ctx.spec.mod_extender, ..Default::default() };
    let widths: Vec<f32> = score.mods.iter().map(|m| unscaled_icon_width(m) * 0.3).collect();
    let total = 22.0 + widths.iter().map(|w| w + 3.0).sum::<f32>();
    let mut x = cx - total / 2.0;
    draw_difficulty_icon(pen, ctx, ui, [x, y], 20.0);
    x += 22.0 + 3.0;
    for (m, mw) in score.mods.iter().zip(widths) {
        replay.draw_icon(pen.canvas, pen.assets, ui.compose(&Affine::rect(x, y - 6.0, 0.3, 0.3)), m);
        x += mw + 3.0;
    }
    // The score row: the total (Medium 20, fixed width, −1) and the rank.
    let row_top = top + h - 45.0 + 5.0;
    let total_style = TextStyle { size: 20.0, spacing: -1.0, fixed_width: Some(NEVER_FIXED) };
    let text = n0(score.total);
    let [tw, th] = pen.measure(MEDIUM, &text, total_style);
    pen.text(place(ui, cx - tw / 2.0, row_top), MEDIUM, &text, total_style, WHITE, true, None);
    // `DrawableRank` (Fit, 2:1) in the rest, padded 2 at the top.
    let cell = [left, row_top + th + 2.0, w, 45.0 - 10.0 - th - 2.0];
    let rank_h = cell[3].min(cell[2] / 2.0).max(0.0);
    let rank_w = rank_h * 2.0;
    let at = ui.compose(&Affine::rect(cx - rank_w / 2.0, cell[1] + (cell[3] - rank_h) / 2.0, rank_w / 64.0, rank_h / 32.0));
    let mut pill = Container::new([0.0, 0.0, 64.0, 32.0], at);
    pill.corner_radius = 16.0;
    // `DrawableRank`'s `Triangles` run from the panel content's load; their
    // alpha discrepancy follows the content's fade.
    let triangles = RankTriangles { seed: position as u64 ^ CONTRACTED_TRIANGLES_SEED, alpha: content_alpha(r), elapsed: r };
    rank_pill(pen.canvas, pen.assets, pen.white, at, &score.rank, pill.mask(), Some(triangles));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_grow_then_part_their_layers() {
        assert_eq!(panel_size(0.0, [EXPANDED_WIDTH, EXPANDED_HEIGHT]), [40.0, 40.0]);
        assert_eq!(panel_size(200.0, [EXPANDED_WIDTH, EXPANDED_HEIGHT]), [EXPANDED_WIDTH, EXPANDED_HEIGHT]);
        assert_eq!(layer_offset(300.0, EXPANDED_TOP_LAYER_HEIGHT), 0.0);
        assert_eq!(layer_offset(500.0, EXPANDED_TOP_LAYER_HEIGHT), 26.5);
        assert_eq!(content_alpha(299.0), 0.0);
        assert_eq!(content_alpha(350.0), 1.0);
    }

    #[test]
    fn counters_roll_from_their_appearance() {
        assert_eq!(rolled(100.0, 450.0, 3000.0, 1000.0, Easing::OutPow10, true), 0.0);
        assert_eq!(rolled(3450.0, 450.0, 3000.0, 1000.0, Easing::OutPow10, true), 1000.0);
        let mid = rolled(950.0, 450.0, 3000.0, 1000.0, Easing::OutPow10, true);
        assert!(mid > 800.0 && mid < 1000.0);
    }
}
