//! lazer's break overlay and letterbox
//! (lazer 源码: osu.Game/Screens/Play/BreakOverlay.cs, osu.Game/Screens/Play/Break/{BreakArrows,
//! GlowIcon,BlurredIcon,BreakInfo,BreakInfoLine,RemainingTimeCounter}.cs,
//! osu.Game/Screens/Play/LetterboxOverlay.cs, osu.Game/Screens/Play/BreakTracker.cs,
//! osu.Game/Graphics/Sprites/GlowingDrawable.cs, osu.Game/Graphics/Containers/ParallaxContainer.cs,
//! osu.Game/Rulesets/Scoring/ScoreProcessor.cs, osu.Game.Rulesets.Mania/Scoring/ManiaScoreProcessor.cs,
//! osu.Game/Rulesets/Mods/{ModHidden,ModFlashlight}.cs, osu.Game/Graphics/OsuColour.cs).
//!
//! Both run on the frame-stable clock (`Player`: `Clock =
//! DrawableRuleset.FrameStableClock`), so every time here is chart ms.
//! Each break's transforms are queued in an absolute sequence when the
//! play enters it; a break the play never entered queues nothing.

use std::f64::consts::LN_2;

use crate::framework::{easing::Easing, text::TextStyle, transforms::Track};
use crate::gpu::{quad::{Affine, BlurLayer, Container, EdgeEffect, EdgeEffectKind, Quad, kernel_size}, SpriteBlend};
use crate::hub::HubSnapshot;

use super::{
    assets::{Assets, FontUsage},
    beatmap::{BreakTracker, BREAK_FADE_DURATION},
    hud::{leaderboard::accuracy_text, HudViewport},
    spec::SceneSpec,
    stage::Canvas,
    strings,
};

/// `remaining_time_container_max_size`.
const REMAINING_MAX: f32 = 0.3;
const VERTICAL_MARGIN: f32 = 15.0;
/// `BreakOverlay.Update`: `DampContinuously(…, 40, …)`.
const REMAINING_HALF_TIME: f64 = 40.0;
/// `LetterboxOverlay`: each bar's share of the height.
const LETTERBOX_HEIGHT: f32 = 0.125;

/// `OsuColour.Yellow` (`#ffcc22`), `YellowLight` (`#ffdd55`), `BlueLighter` (`#ddffff`).
const YELLOW: [f32; 4] = [1.0, 204.0 / 255.0, 34.0 / 255.0, 1.0];
const YELLOW_LIGHT: [f32; 4] = [1.0, 221.0 / 255.0, 85.0 / 255.0, 1.0];
const BLUE_LIGHTER: [f32; 4] = [221.0 / 255.0, 1.0, 1.0, 1.0];

/// `BreakArrows`: (size, blur sigma, final X, off-screen X, parallax,
/// alpha, draws the original) for the glow and the blurred pair.
struct ArrowPair {
    size: f32,
    sigma: f32,
    final_x: f32,
    offscreen_x: f32,
    parallax: f32,
    alpha: f32,
    original: bool,
    blend: SpriteBlend,
    slot: u32,
}

const ARROWS: [ArrowPair; 2] = [
    // `GlowIcon`: alpha-blended glow under the icon.
    ArrowPair {
        size: 60.0, sigma: 10.0, final_x: 0.22, offscreen_x: 0.6, parallax: -0.01, alpha: 1.0,
        original: true, blend: SpriteBlend::Normal, slot: u32::MAX - 2,
    },
    // `BlurredIcon`: additive glow only.
    ArrowPair {
        size: 130.0, sigma: 20.0, final_x: 0.38, offscreen_x: 0.7, parallax: -0.02, alpha: 0.7,
        original: false, blend: SpriteBlend::Additive, slot: u32::MAX - 3,
    },
];

/// The breaks the play entered by `now`: `(start, end)` of each
/// `BreakTracker` period (end already less the fade).
fn entered(breaks: &BreakTracker, play_start: f64, now: f64) -> Vec<(f64, f64)> {
    breaks.periods().iter().copied().filter(|&(start, end)| end >= play_start && start <= now).collect()
}

/// `fadeContainer`: in over 325 ms at a break's start, out at its end.
fn fade(periods: &[(f64, f64)], now: f64) -> f32 {
    let mut track = Track::new(0.0f32);
    for &(start, end) in periods {
        track.push(start, BREAK_FADE_DURATION, 1.0, Easing::None);
        track.push(end, BREAK_FADE_DURATION, 0.0, Easing::None);
    }
    track.value(now)
}

/// One arrow's relative X (the right-hand one; the left mirrors it).
fn arrow_x(pair: &ArrowPair, periods: &[(f64, f64)], now: f64) -> f32 {
    let mut track = Track::new(pair.offscreen_x);
    for &(start, end) in periods {
        track.push(start, BREAK_FADE_DURATION, pair.final_x, Easing::OutQuint);
        track.push(end, BREAK_FADE_DURATION, pair.offscreen_x, Easing::OutQuint);
    }
    track.value(now)
}

/// `ParallaxContainer` with the cursor at the centre: no offset, the scale
/// eased towards 1 + |amount| (`ValueAt(elapsed, …, 0, 1000, OutQuint)`
/// each frame, ≈ e^(−5 t / 1000) in the limit). It updates only while
/// the overlay is present (alpha above zero), so the time counts break by
/// break.
fn parallax_scale(amount: f32, periods: &[(f64, f64)], now: f64) -> f32 {
    let present: f64 = periods
        .iter()
        .map(|&(start, end)| (now.min(end + BREAK_FADE_DURATION) - start).max(0.0))
        .sum();
    1.0 + amount.abs() * (1.0 - (-5.0 * present / 1000.0).exp()) as f32
}

/// `remainingTimeAdjustmentBox.Width`: out to 0.3 over 325 ms (OutQuint),
/// back to zero at once when the break ends.
fn adjustment_width(periods: &[(f64, f64)], now: f64) -> f32 {
    let mut track = Track::new(0.0f32);
    for &(start, end) in periods {
        track.push(start, BREAK_FADE_DURATION, REMAINING_MAX, Easing::OutQuint);
        track.push(end, 0.0, 0.0, Easing::None);
    }
    track.value(now)
}

/// `remainingTimeBox.Width`: damped each frame (40 ms half-life) towards
/// `(End − now − 325) / Duration` inside a period and zero outside; taken
/// to its continuous limit from the last entered break (it has decayed to
/// zero long before the next one).
fn remaining_width(periods: &[(f64, f64)], now: f64) -> f32 {
    let Some(&(start, end)) = periods.last() else { return 0.0 };
    if now < start {
        return 0.0;
    }
    let tau = REMAINING_HALF_TIME / LN_2;
    let duration = end - start;
    // Linear from `start` (slope −1/duration) until it reaches zero, then 0.
    let zero = end - BREAK_FADE_DURATION;
    let mut knots: Vec<f64> = [zero].into_iter().filter(|&k| k > start && k < now).collect();
    knots.push(now);
    let (mut a, mut y) = (start, 0.0f64);
    for b in knots {
        let (p, s) = if a < zero { ((end - a - BREAK_FADE_DURATION) / duration, -1.0 / duration) } else { (0.0, 0.0) };
        let dt = b - a;
        y = p + s * dt - s * tau + (y - p + s * tau) * (-dt / tau).exp();
        a = b;
    }
    y.clamp(0.0, 1.0) as f32
}

/// `RemainingTimeCounter`: counted down linearly from `Duration + 325` to
/// zero over the same span, shown as whole seconds rounded up.
fn countdown(periods: &[(f64, f64)], now: f64) -> i64 {
    let Some(&(start, end)) = periods.last() else { return 0 };
    let total = end - start + BREAK_FADE_DURATION;
    ((total - (now - start)).clamp(0.0, total) / 1000.0).ceil() as i64
}

/// A slide in from `from` to 0 over 325 ms (OutQuint) at each break start.
fn slide(from: f32, periods: &[(f64, f64)], now: f64) -> f32 {
    let mut track = Track::new(0.0f32);
    for &(start, _) in periods {
        track.push(start, 0.0, from, Easing::None);
        track.push(start, BREAK_FADE_DURATION, 0.0, Easing::OutQuint);
    }
    track.value(now)
}

/// `ScoreProcessor.Rank` as the index into [`strings::RANKS`] (D … XH):
/// `RankFromScore` with mania's SS for Perfect/Great-only results, then
/// Hidden/Flashlight's silver ranks (`AdjustRank`).
pub fn rank(accuracy: f64, counts: &[u32; 6], silver: bool) -> usize {
    let mut rank = if accuracy == 1.0 {
        6
    } else if accuracy >= 0.95 {
        4
    } else if accuracy >= 0.9 {
        3
    } else if accuracy >= 0.8 {
        2
    } else if accuracy >= 0.7 {
        1
    } else {
        0
    };
    if rank == 4 && counts[2..].iter().all(|&c| c == 0) {
        rank = 6;
    }
    if silver && (rank == 4 || rank == 6) {
        rank += 1;
    }
    rank
}

/// The letterbox under the playfield, when the chart asks for it.
pub fn draw_letterbox(canvas: &mut Canvas<'_>, viewport: HudViewport, breaks: &BreakTracker, play_start: f64, now: f64) {
    let periods = entered(breaks, play_start, now);
    // `FadeInFromZero` at each start, out at each end.
    let mut track = Track::new(0.0f32);
    for &(start, end) in &periods {
        track.push(start, 0.0, 0.0, Easing::None);
        track.push(start, BREAK_FADE_DURATION, 1.0, Easing::None);
        track.push(end, BREAK_FADE_DURATION, 0.0, Easing::None);
    }
    let alpha = track.value(now);
    if alpha <= 0.0 {
        return;
    }
    let [w, h] = viewport.size;
    let bar = LETTERBOX_HEIGHT * h;
    for y in [0.0, h - bar] {
        canvas.rect(viewport.to_screen, [0.0, y, w, bar], [0.0, 0.0, 0.0, alpha], SpriteBlend::Normal);
    }
}

/// The score values the info lines show at `now`.
pub struct Progress {
    pub accuracy: f64,
    pub counts: [u32; 6],
    pub silver: bool,
}

impl Progress {
    pub fn at(snapshot: Option<&HubSnapshot>, silver: bool) -> Self {
        match snapshot {
            Some(s) => Progress { accuracy: s.acc, counts: s.counts, silver },
            None => Progress { accuracy: 1.0, counts: [0; 6], silver },
        }
    }
}

/// Draws the overlay; `pixel_ratio` is surface px per lazer window px.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, viewport: HudViewport, pixel_ratio: f32,
    spec: &SceneSpec, assets: &Assets, breaks: &BreakTracker, play_start: f64, now: f64, progress: &Progress,
) {
    let periods = entered(breaks, play_start, now);
    let alpha = fade(&periods, now);
    if alpha <= 0.0 {
        return;
    }
    // `fadeContainer`'s alpha over everything.
    canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        draw_content(canvas, layers, viewport, pixel_ratio, spec, assets, &periods, now, progress);
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_content(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, viewport: HudViewport, pixel_ratio: f32,
    spec: &SceneSpec, assets: &Assets, periods: &[(f64, f64)], now: f64, progress: &Progress,
) {
    let [w, h] = viewport.size;
    let centre = viewport.to_screen.compose(&Affine::rect(w / 2.0, h / 2.0, 1.0, 1.0));

    // The shadowed 80×4 pill.
    let mut pill = Container::new([0.0, 0.0, 80.0, 4.0], centre.compose(&Affine::rect(-40.0, -2.0, 1.0, 1.0)));
    pill.corner_radius = 2.0;
    let shadow = EdgeEffect {
        kind: EdgeEffectKind::Shadow, colour: [0.2, 0.2, 0.2, 0.8], radius: 260.0, roundness: 12.0,
        offset: [0.0, 0.0], hollow: false,
    };
    canvas.edge(&pill, &shadow, 1.0);

    // Remaining time: a white circle inside the adjustment box.
    let box_width = adjustment_width(periods, now) * w * remaining_width(periods, now);
    if box_width > 0.0 {
        let height = box_width.min(8.0);
        let mut circle = Container::new([0.0, 0.0, box_width, height],
            centre.compose(&Affine::rect(-box_width / 2.0, -height / 2.0, 1.0, 1.0)));
        circle.corner_radius = box_width.min(height) / 2.0;
        canvas.masked_rect(&circle, [0.0, 0.0, box_width, height], [1.0; 4], SpriteBlend::Normal);
    }

    // `RemainingTimeCounter`: Venera 33, bottom-centred 15 above.
    let venera = FontUsage { family: "Venera", weight: "Bold" };
    let count = countdown(periods, now).to_string();
    let style = TextStyle { size: 33.0, ..Default::default() };
    let [cw, ch] = assets.layout_text(venera, &count, style).bounds;
    let x = slide(-50.0, periods, now);
    osu_text(canvas, assets, venera, centre.compose(&Affine::rect(x - cw / 2.0, -VERTICAL_MARGIN - ch, 1.0, 1.0)), &count, 33.0, [1.0; 4]);

    // `BreakInfo`: the title, then accuracy and grade lines, 15 below.
    let x = slide(50.0, periods, now);
    let info = centre.compose(&Affine::rect(x, VERTICAL_MARGIN, 1.0, 1.0));
    let bold = FontUsage::torus("Bold");
    let regular = FontUsage::torus("Regular");
    let title = spec.text(strings::CURRENT_PROGRESS).to_uppercase();
    let [tw, th] = assets.layout_text(bold, &title, TextStyle { size: 15.0, ..Default::default() }).bounds;
    osu_text(canvas, assets, bold, info.compose(&Affine::rect(-tw / 2.0, 0.0, 1.0, 1.0)), &title, 15.0, [1.0; 4]);
    let grade = spec.text(strings::RANKS[rank(progress.accuracy, &progress.counts, progress.silver)]).to_string();
    let lines = [(spec.text(strings::ACCURACY).to_string(), accuracy_text(progress.accuracy)), (spec.text(strings::GRADE).to_string(), grade)];
    let mut y = th + 5.0;
    for (name, value) in lines {
        let style = TextStyle { size: 17.0, ..Default::default() };
        let [nw, nh] = assets.layout_text(regular, &name, style).bounds;
        let [_, vh] = assets.layout_text(bold, &value, style).bounds;
        let line = nh.max(vh);
        // Both centred on the line: the name ends 2 left of the centre,
        // the value starts 2 right of it.
        osu_text(canvas, assets, regular, info.compose(&Affine::rect(-2.0 - nw, y + (line - nh) / 2.0, 1.0, 1.0)), &name, 17.0, YELLOW);
        osu_text(canvas, assets, bold, info.compose(&Affine::rect(2.0, y + (line - vh) / 2.0, 1.0, 1.0)), &value, 17.0, YELLOW_LIGHT);
        y += line;
    }

    // `BreakArrows`: each pair in its own buffered blur.
    if let Some(font) = &assets.awesome_solid {
        for pair in &ARROWS {
            let x = arrow_x(pair, periods, now);
            let scale = parallax_scale(pair.parallax * spec.settings.menu_parallax_scale as f32, periods, now);
            let around = Affine { a: scale, b: 0.0, c: 0.0, d: scale, tx: w / 2.0 * (1.0 - scale), ty: h / 2.0 * (1.0 - scale) };
            let parallax = viewport.to_screen.compose(&around);
            let mut icons = Vec::new();
            // Left: ChevronRight with its right edge at −x; right:
            // ChevronLeft with its left edge at +x.
            for (glyph, left) in [(CHEVRON_RIGHT, w / 2.0 - x * w - pair.size), (CHEVRON_LEFT, w / 2.0 + x * w)] {
                if let Some(q) = icon(font, glyph, parallax.compose(&Affine::rect(left, h / 2.0 - pair.size / 2.0, pair.size, pair.size))) {
                    icons.push(q);
                }
            }
            if icons.is_empty() {
                continue;
            }
            // `GlowingDrawable` inflates each icon's quad by the kernel.
            let inflate = kernel_size(pair.sigma * pixel_ratio) as f32;
            let corners = icons.iter().flat_map(|q| [q.xform.apply(0.0, 0.0), q.xform.apply(1.0, 1.0)]).collect::<Vec<_>>();
            let (x0, y0) = corners.iter().fold((f32::MAX, f32::MAX), |(a, b), &(x, y)| (a.min(x), b.min(y)));
            let (x1, y1) = corners.iter().fold((f32::MIN, f32::MIN), |(a, b), &(x, y)| (a.max(x), b.max(y)));
            let rect = [x0 - inflate, y0 - inflate, x1 - x0 + 2.0 * inflate, y1 - y0 + 2.0 * inflate];
            layers.push(BlurLayer {
                rect,
                scale: 1.0,
                sigma: [pair.sigma * pixel_ratio; 2],
                rotation: 0.0,
                clear: [BLUE_LIGHTER[0], BLUE_LIGHTER[1], BLUE_LIGHTER[2], 0.0],
                quads: icons.clone(),
                slot: pair.slot,
            });
            // The effect (`EffectColour`, `EffectBlending`) behind the original.
            let effect = Quad { blend: pair.blend, ..Quad::new(pair.slot, Affine::rect(rect[0], rect[1], rect[2], rect[3])).colour(BLUE_LIGHTER) };
            canvas.tinted([1.0, 1.0, 1.0, pair.alpha], |canvas| {
                canvas.push(effect);
                if pair.original {
                    for q in icons {
                        canvas.push(q);
                    }
                }
            });
        }
    }
}

/// `FontAwesome.Solid.ChevronRight` / `ChevronLeft`.
const CHEVRON_RIGHT: char = super::hud::bar_error::CHEVRON_RIGHT;
pub const CHEVRON_LEFT: char = '\u{f053}';

/// A `SpriteIcon`: the glyph fitted into the unit square `to_screen` maps.
fn icon(font: &super::assets::Font, glyph: char, to_screen: Affine) -> Option<Quad> {
    let g = font.font.glyph(glyph)?;
    let tex = font.pages.get(usize::from(g.page)).copied().flatten()?;
    let (w, h) = (f32::from(g.width), f32::from(g.height));
    let fit = (1.0 / w).min(1.0 / h);
    let (dw, dh) = (w * fit, h * fit);
    let uv = [
        f32::from(g.x) / tex.width, f32::from(g.y) / tex.height,
        (f32::from(g.x) + w) / tex.width, (f32::from(g.y) + h) / tex.height,
    ];
    let q = Quad::new(tex.slot, to_screen.compose(&Affine::rect((1.0 - dw) / 2.0, (1.0 - dh) / 2.0, dw, dh)));
    Some(Quad { uv, ..q })
}

/// An `OsuSpriteText` (shadow 0.06 × size below, black at 0.2).
fn osu_text(canvas: &mut Canvas<'_>, assets: &Assets, usage: FontUsage, at: Affine, text: &str, size: f32, colour: [f32; 4]) {
    let style = TextStyle { size, ..Default::default() };
    let shadow = at.compose(&Affine::rect(0.0, 0.06 * size, 1.0, 1.0));
    assets.draw_lazer_text(canvas, usage, shadow, text, style, [0.0, 0.0, 0.0, 0.2 * colour[3]], SpriteBlend::Normal);
    assets.draw_lazer_text(canvas, usage, at, text, style, colour, SpriteBlend::Normal);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer_play::beatmap::BreakPeriod;

    fn tracker() -> BreakTracker {
        BreakTracker::new(&[BreakPeriod { start: 10_000.0, end: 20_000.0 }], 0.0)
    }

    #[test]
    fn overlay_fades_over_325_ms_at_each_edge() {
        let periods = entered(&tracker(), 0.0, 15_000.0);
        assert_eq!(periods, vec![(10_000.0, 19_675.0)]);
        assert_eq!(fade(&periods, 10_000.0), 0.0);
        assert_eq!(fade(&periods, 10_162.5), 0.5);
        assert_eq!(fade(&periods, 15_000.0), 1.0);
        assert_eq!(fade(&periods, 19_837.5), 0.5);
        assert_eq!(fade(&periods, 20_000.0), 0.0);
        assert!(entered(&tracker(), 0.0, 9_999.0).is_empty());
    }

    #[test]
    fn countdown_reaches_zero_at_the_break_end() {
        let periods = entered(&tracker(), 0.0, 10_000.0);
        // 9675 + 325 = 10 000 ms: "10" at the start, "1" in the last second.
        assert_eq!(countdown(&periods, 10_000.0), 10);
        assert_eq!(countdown(&periods, 19_500.0), 1);
        assert_eq!(countdown(&periods, 20_000.0), 0);
    }

    #[test]
    fn arrows_and_counter_slide_in_with_out_quint() {
        let periods = entered(&tracker(), 0.0, 20_000.0);
        assert_eq!(arrow_x(&ARROWS[0], &periods, 9_000.0), 0.6);
        assert_eq!(arrow_x(&ARROWS[0], &periods, 12_000.0), 0.22);
        assert_eq!(arrow_x(&ARROWS[1], &periods, 20_000.0), 0.7);
        assert_eq!(slide(-50.0, &periods, 10_000.0), -50.0);
        assert_eq!(slide(-50.0, &periods, 11_000.0), 0.0);
        assert_eq!(adjustment_width(&periods, 12_000.0), 0.3);
        assert_eq!(adjustment_width(&periods, 19_675.0), 0.0);
    }

    #[test]
    fn remaining_bar_lags_the_remaining_fraction() {
        let periods = entered(&tracker(), 0.0, 20_000.0);
        let tau = 40.0 / LN_2;
        // Steady state: (End − t − 325) / Duration lagged by τ.
        let expected = (19_675.0 - 15_000.0 - 325.0 + tau) / 9_675.0;
        assert!((f64::from(remaining_width(&periods, 15_000.0)) - expected).abs() < 1e-5);
        assert!(remaining_width(&periods, 19_675.0) < 0.01);
    }

    #[test]
    fn mania_ranks_follow_accuracy_and_results() {
        assert_eq!(rank(1.0, &[0; 6], false), 6);
        assert_eq!(rank(0.99, &[10, 5, 0, 0, 0, 0], false), 6);
        assert_eq!(rank(0.99, &[10, 5, 1, 0, 0, 0], false), 4);
        assert_eq!(rank(0.99, &[10, 5, 1, 0, 0, 0], true), 5);
        assert_eq!(rank(0.95, &[10, 5, 0, 0, 0, 0], true), 7);
        assert_eq!(rank(0.85, &[0; 6], true), 2);
        assert_eq!(rank(0.5, &[0; 6], false), 0);
    }
}
