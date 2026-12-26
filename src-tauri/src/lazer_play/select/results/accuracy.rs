//! The accuracy circle in the middle of the expanded score panel.
//!
//! Lazer source: osu.Game/Screens/Ranking/Expanded/Accuracy/{AccuracyCircle,
//! GradedCircles,RankBadge,RankText}.cs, osu.Game/Graphics/Sprites/{GlowingSpriteText,
//! GlowingDrawable}.cs, osu.Game/Rulesets/Scoring/ScoreProcessor.cs (the
//! rank cutoffs; mania keeps them) and osu.Game/Online/Leaderboards/DrawableRank.cs.
//!
//! `r` runs from the circle's load, which is the push (the panel's
//! content is created when it loads).

use super::{Final, RANK_NAMES, place};
use crate::{
    framework::{easing::{Easing, value_at}, text::TextStyle},
    gpu::{SpriteBlend, quad::{Affine, BlurLayer, Container, EdgeEffect, EdgeEffectKind, Quad, Shape, kernel_size}},
    lazer_play::{
        assets::{Assets, FontUsage},
        replay_overlay::glyph_extent,
        select::{colours::{WHITE, hex, opacity}, panels::{RankTriangles, rank_colour, rank_pill}},
        stage::Canvas,
    },
};

pub const APPEAR_DURATION: f64 = 200.0;
pub const ACCURACY_TRANSFORM_DELAY: f64 = 450.0;
pub const ACCURACY_TRANSFORM_DURATION: f64 = 3000.0;
pub const TEXT_APPEAR_DELAY: f64 = ACCURACY_TRANSFORM_DURATION / 2.0;
const RANK_CIRCLE_TRANSFORM_DELAY: f64 = 150.0;
const RANK_CIRCLE_TRANSFORM_DURATION: f64 = 800.0;
const RANK_CIRCLE_RADIUS: f32 = 0.05;
const ACCURACY_CIRCLE_RADIUS: f32 = 0.2;
const VIRTUAL_SS_PERCENTAGE: f64 = 0.01;
const GRADE_SPACING_PERCENTAGE: f64 = 2.0 / 360.0;
/// `ACCURACY_TRANSFORM_EASING`.
const EASING: Easing = Easing::OutPow10;
const VISUAL_ALIGNMENT_OFFSET: f64 = 0.001;

/// `ScoreProcessor.AccuracyCutoffFromRank`: X, S, A, B, C, D.
const ACCURACY_X: f64 = 1.0;
const ACCURACY_S: f64 = 0.95;
const ACCURACY_A: f64 = 0.9;
const ACCURACY_B: f64 = 0.8;
const ACCURACY_C: f64 = 0.7;
const ACCURACY_D: f64 = 0.0;

/// Blur slots of the rank text's glow and flashes.
const GLOW_SLOT: u32 = u32::MAX - 5;
const FLASH_SLOT: u32 = u32::MAX - 6;
const SUPER_FLASH_SLOT: u32 = u32::MAX - 7;

const NUMERIC: FontUsage = FontUsage { family: "Venera", weight: "Bold" };

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// The rank badges: (accuracy, display position, rank index), with
/// Hidden/Flashlight's silver ranks (`getRank`).
fn badges(silver: bool) -> [(f64, f64, usize); 6] {
    let adjust = |rank: usize| if silver && (rank == 4 || rank == 6) { rank + 1 } else { rank };
    [
        (ACCURACY_D, lerp(ACCURACY_D, ACCURACY_C, 0.5), adjust(0)),
        (ACCURACY_C, lerp(ACCURACY_C, ACCURACY_B, 0.5), adjust(1)),
        (ACCURACY_B, lerp(ACCURACY_B, ACCURACY_A, 0.5), adjust(2)),
        // The S and A badges are moved down slightly to prevent collision
        // with the SS badge.
        (ACCURACY_A, lerp(ACCURACY_A, ACCURACY_S, 0.25), adjust(3)),
        (ACCURACY_S, lerp(ACCURACY_S, ACCURACY_X - VIRTUAL_SS_PERCENTAGE, 0.25), adjust(4)),
        (ACCURACY_X, ACCURACY_X, adjust(6)),
    ]
}

/// The gauge's final progress: kept off the graded circles' gaps, 1 for
/// SS, short of the virtual SS region otherwise, minus the visual
/// alignment offset.
pub fn target_accuracy(accuracy: f64, rank: usize) -> f64 {
    let mut target = accuracy;
    for p in [ACCURACY_S, ACCURACY_A, ACCURACY_B, ACCURACY_C] {
        // `Precision.AlmostEquals`.
        if (p - target).abs() <= GRADE_SPACING_PERCENTAGE / 2.0 {
            let tipping = if target - p >= 0.0 { 1.0 } else { -1.0 };
            target = p + tipping * (GRADE_SPACING_PERCENTAGE / 2.0);
            break;
        }
    }
    if rank >= 6 {
        target = 1.0;
    } else {
        target = target.min(ACCURACY_X - VIRTUAL_SS_PERCENTAGE - GRADE_SPACING_PERCENTAGE / 2.0);
    }
    if target < 1.0 && target >= VISUAL_ALIGNMENT_OFFSET {
        target -= VISUAL_ALIGNMENT_OFFSET;
    }
    target
}

/// `AccuracyCircle.inverseEasing`, as written (a bisection by halving
/// steps until within 0.005).
pub fn inverse_easing(target: f64) -> f64 {
    let (mut test, mut result, mut count) = (0.0f64, 0.0f64, 2i32);
    while (result - target).abs() > 0.005 && count < 100_000 {
        let dir = (target - result).signum();
        test += dir / f64::from(count);
        result = EASING.apply(test);
        count += 1;
    }
    test
}

/// When each shown badge appears (ms from load), for the score's rank.
pub fn badge_times(accuracy: f64, rank: usize, silver: bool) -> Vec<(usize, f64)> {
    let target = target_accuracy(accuracy, rank);
    badges(silver).iter().enumerate()
        .filter(|(_, b)| b.2 <= rank)
        .map(|(i, &(acc, _, _))| {
            let at = inverse_easing((ACCURACY_X - VIRTUAL_SS_PERCENTAGE).min(acc) / target) * ACCURACY_TRANSFORM_DURATION;
            (i, ACCURACY_TRANSFORM_DELAY + at)
        })
        .collect()
}

pub(super) fn rotation(degrees: f32) -> Affine {
    let (s, c) = degrees.to_radians().sin_cos();
    Affine { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 }
}

/// A `CircularProgress` of `diameter` centred at the origin of `centre`.
fn ring(canvas: &mut Canvas<'_>, centre: Affine, diameter: f32, progress: f64, inner: f32, colours: [[f32; 4]; 2], degrees: f32) {
    if progress <= 0.0 || diameter <= 0.0 {
        return;
    }
    let xform = centre.compose(&rotation(degrees)).compose(&Affine::rect(-diameter / 2.0, -diameter / 2.0, diameter, diameter));
    let shape = Shape::CircularProgress {
        progress: progress.clamp(0.0, 1.0) as f32,
        inner_radius: inner,
        rounded_caps: false,
        texel_size: 1.5 / (diameter * centre.scale().0),
    };
    canvas.push(Quad { shape, ..Quad::new(canvas.white, xform).gradient_vertical(colours[0], colours[1]) });
}

/// Draws the circle (230 × 230, `FillMode.Fit` in its container) centred
/// at `centre` (UI), `r` ms after load.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, assets: &Assets, ui: Affine, centre: [f32; 2], size: f32,
    fin: &Final, silver: bool, pixel_ratio: f32, r: f64,
) {
    // `ScaleTo(0).Then().ScaleTo(1, APPEAR_DURATION, OutQuint)`.
    let scale = value_at(r.clamp(0.0, APPEAR_DURATION), 0.0, 1.0, 0.0, APPEAR_DURATION, Easing::OutQuint) as f32;
    if scale <= 0.0 {
        return;
    }
    let at = place(ui, centre[0], centre[1]).compose(&Affine::rect(0.0, 0.0, scale, scale));
    let rank = fin.rank;

    ring(canvas, at, size, 1.0, ACCURACY_CIRCLE_RADIUS + 0.01, [opacity(grey(47), 0.5); 2], 0.0);
    let target = target_accuracy(fin.accuracy, rank);
    let gauge = value_at(r.clamp(ACCURACY_TRANSFORM_DELAY, ACCURACY_TRANSFORM_DELAY + ACCURACY_TRANSFORM_DURATION),
        0.0, target, ACCURACY_TRANSFORM_DELAY, ACCURACY_TRANSFORM_DELAY + ACCURACY_TRANSFORM_DURATION, EASING);
    ring(canvas, at, size, gauge, ACCURACY_CIRCLE_RADIUS, [hex(0x7cf6ff), hex(0xbaffa9)], 0.0);

    // `GradedCircles` in a 0.8 container padded by 2.5.
    let graded = size * 0.8 - 5.0;
    let reveal = value_at(r.clamp(RANK_CIRCLE_TRANSFORM_DELAY, RANK_CIRCLE_TRANSFORM_DELAY + RANK_CIRCLE_TRANSFORM_DURATION),
        0.0, 1.0, RANK_CIRCLE_TRANSFORM_DELAY, RANK_CIRCLE_TRANSFORM_DELAY + RANK_CIRCLE_TRANSFORM_DURATION, EASING);
    let segments = [
        (0.0, ACCURACY_C, "D"),
        (ACCURACY_C, ACCURACY_B, "C"),
        (ACCURACY_B, ACCURACY_A, "B"),
        (ACCURACY_A, ACCURACY_S, "A"),
        (ACCURACY_S, ACCURACY_X - VIRTUAL_SS_PERCENTAGE, "S"),
        (ACCURACY_X - VIRTUAL_SS_PERCENTAGE, 1.0, "X"),
    ];
    for (start, end, name) in segments {
        let start = start + GRADE_SPACING_PERCENTAGE * 0.5;
        let end = end - GRADE_SPACING_PERCENTAGE * 0.5;
        let progress = reveal.clamp(start, end) - start;
        let colour = rank_colour(name);
        ring(canvas, at, graded, progress, RANK_CIRCLE_RADIUS, [colour; 2], (start * 360.0) as f32);
    }

    // `RankBadge`s around a container 40 wider and 30 taller.
    let (half_w, half_h) = ((size + 40.0) / 2.0, (size + 30.0) / 2.0);
    let shown = badge_times(fin.accuracy, rank, silver);
    for (i, &(_, position, badge_rank)) in badges(silver).iter().enumerate() {
        let Some(&(_, appear)) = shown.iter().find(|(index, _)| *index == i) else { continue };
        if r < appear {
            continue;
        }
        let elapsed = r - appear;
        let alpha = (elapsed / 50.0).min(1.0) as f32;
        // Starts at -90deg (top) and moves counter-clockwise by the accuracy.
        let t = -std::f32::consts::FRAC_PI_2 - (1.0 - position as f32) * std::f32::consts::TAU;
        let (bx, by) = (half_w * t.cos(), half_h * t.sin());
        let name = RANK_NAMES[badge_rank];
        let box_at = at.compose(&Affine::rect(bx - 14.0, by - 7.0, 1.0, 1.0));
        let (assets_ref, white) = (assets, canvas.white);
        canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            let place = box_at.compose(&Affine::rect(0.0, 0.0, 28.0 / 64.0, 14.0 / 32.0));
            let mut pill = Container::new([0.0, 0.0, 64.0, 32.0], place);
            pill.corner_radius = 16.0;
            // `DrawableRank`'s `Triangles` run from the badge's load with the
            // circle; their alpha discrepancy follows the badge's fade.
            let triangles = RankTriangles { seed: i as u64 ^ RESULTS_TRIANGLES_SEED, alpha, elapsed: r };
            rank_pill(canvas, assets_ref, white, place, name, pill.mask(), Some(triangles));
            // The overlay's additive glow: in at once, out over 500 ms (In).
            let glow_alpha = 1.0 - Easing::In.apply((elapsed / 500.0).clamp(0.0, 1.0)) as f32;
            if glow_alpha > 0.0 {
                let mut overlay = Container::new([0.0, 0.0, 28.0, 14.0], box_at);
                overlay.corner_radius = 7.0;
                let effect = EdgeEffect {
                    kind: EdgeEffectKind::Glow, colour: opacity(rank_colour(name), 0.2), radius: 10.0, roundness: 0.0,
                    offset: [0.0; 2], hollow: false,
                };
                canvas.edge(&overlay, &effect, glow_alpha);
            }
        });
    }

    let text_at = ACCURACY_TRANSFORM_DELAY + TEXT_APPEAR_DELAY;
    if r >= text_at {
        draw_rank_text(canvas, layers, assets, at, RANK_NAMES[rank], pixel_ratio, r - text_at);
    }
}

/// Keeps the badges' triangle streams apart from other seeded backgrounds.
const RESULTS_TRIANGLES_SEED: u64 = 0x4241_4447;

fn grey(byte: u8) -> [f32; 4] {
    let v = f32::from(byte) / 255.0;
    [v, v, v, 1.0]
}

/// `RankText.Appear`, `elapsed` ms in, centred at `at`'s origin.
#[allow(clippy::too_many_arguments)]
fn draw_rank_text(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, assets: &Assets, at: Affine, rank: &str, pixel_ratio: f32,
    elapsed: f64,
) {
    let order = RANK_NAMES.iter().position(|n| *n == rank).unwrap_or(0);
    let letter = super::super::panels::rank_letter(rank).0;
    let colour = rank_colour(rank);
    // `GlowingSpriteText` forces fixed width.
    let fixed = TextStyle { size: 76.0, spacing: -15.0, fixed_width: Some(super::NEVER_FIXED) };
    let plain = TextStyle { size: 76.0, spacing: -15.0, fixed_width: None };
    let (mut at, mut alpha, mut text_scale) = (at, 1.0f32, 1.0f32);
    if order < 3 {
        // Below A: bounce down from 20 above, D tips over after 700 ms.
        let y = -20.0 + 20.0 * Easing::OutBounce.apply((elapsed / 200.0).clamp(0.0, 1.0)) as f32;
        let mut offset = Affine::rect(0.0, y, 1.0, 1.0);
        if order == 0 && elapsed > 700.0 {
            let p = Easing::In.apply(((elapsed - 700.0) / 150.0).clamp(0.0, 1.0)) as f32;
            offset = Affine::rect(0.0, y + 3.0 * p, 1.0, 1.0).compose(&rotation(5.0 * p));
        }
        at = at.compose(&offset);
        alpha = Easing::OutQuint.apply((elapsed / 200.0).clamp(0.0, 1.0)) as f32;
    } else if order >= 4 {
        text_scale = 1.05 - 0.05 * Easing::OutQuint.apply((elapsed / 3000.0).clamp(0.0, 1.0)) as f32;
    }
    let layout = assets.layout_text(NUMERIC, letter, fixed);
    let [top, bottom] = glyph_extent(&layout).unwrap_or([0.0, 76.0]);
    let (w, h) = (layout.bounds[0], bottom - top);
    let text_at = at.compose(&Affine::rect(0.0, 0.0, text_scale, text_scale)).compose(&Affine::rect(-w / 2.0, -h / 2.0 - top, 1.0, 1.0));

    // The glow: the text blurred (sigma 3) in the rank colour, added
    // behind it in a quad inflated by the kernel.
    let mut text = Vec::new();
    assets.draw_lazer_text(&mut Canvas::new(&mut text, canvas.white), NUMERIC, text_at, letter, fixed, WHITE, SpriteBlend::Normal);
    canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        if let Some(rect) = bounds(&text) {
            let inflate = kernel_size(3.0 * pixel_ratio) as f32;
            let rect = [rect[0] - inflate, rect[1] - inflate, rect[2] + 2.0 * inflate, rect[3] + 2.0 * inflate];
            layers.push(BlurLayer {
                rect, scale: 1.0, sigma: [3.0 * pixel_ratio; 2], rotation: 0.0,
                clear: opacity(colour, 0.0), quads: text.clone(), slot: GLOW_SLOT,
            });
            let effect = Quad { blend: SpriteBlend::Additive, ..Quad::new(GLOW_SLOT, Affine::rect(rect[0], rect[1], rect[2], rect[3])).colour(colour) };
            canvas.push(effect);
        }
        for q in text {
            canvas.push(q);
        }
    });

    if order < 3 {
        return;
    }
    // The flash: the letter blurred (sigma 35) in a 200 buffer at 1.8,
    // added in the rank colour and fading from one.
    let (flash_alpha, super_alpha) = if order >= 6 {
        (1.0 - (elapsed / 3000.0).clamp(0.0, 1.0) as f32, 1.0 - Easing::OutQuint.apply((elapsed / 800.0).clamp(0.0, 1.0)) as f32)
    } else {
        (1.0 - Easing::OutQuint.apply((elapsed / 1200.0).clamp(0.0, 1.0)) as f32, 0.0)
    };
    if flash_alpha > 0.0 {
        let frame = at.compose(&Affine::rect(-180.0, -180.0, 1.8, 1.8));
        let layout = assets.layout_text(NUMERIC, letter, plain);
        let [top, bottom] = glyph_extent(&layout).unwrap_or([0.0, 76.0]);
        let inner = frame.compose(&Affine::rect(100.0 - layout.bounds[0] / 2.0, 100.0 - (bottom - top) / 2.0 - top, 1.0, 1.0));
        let mut quads = Vec::new();
        assets.draw_lazer_text(&mut Canvas::new(&mut quads, canvas.white), NUMERIC, inner, letter, plain, WHITE, SpriteBlend::Normal);
        buffered(canvas, layers, frame, 200.0, 35.0 * pixel_ratio, quads, opacity(colour, flash_alpha), FLASH_SLOT);
    }
    if super_alpha > 0.0 {
        let frame = at.compose(&Affine::rect(-300.0, -300.0, 1.0, 1.0));
        let square = Quad::new(canvas.white, frame.compose(&Affine::rect(225.0, 225.0, 150.0, 150.0)));
        buffered(canvas, layers, frame, 600.0, 85.0 * pixel_ratio, vec![square], opacity(WHITE, super_alpha), SUPER_FLASH_SLOT);
    }
}

/// An additive `BufferedContainer` of `size` (local units at `frame`)
/// blurred by `sigma` px and drawn in `colour`.
#[allow(clippy::too_many_arguments)]
fn buffered(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, frame: Affine, size: f32, sigma: f32, quads: Vec<Quad>,
    colour: [f32; 4], slot: u32,
) {
    let (x0, y0) = frame.apply(0.0, 0.0);
    let (x1, y1) = frame.apply(size, size);
    let rect = [x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()];
    layers.push(BlurLayer { rect, scale: 1.0, sigma: [sigma; 2], rotation: 0.0, clear: [0.0; 4], quads, slot });
    canvas.push(Quad { blend: SpriteBlend::Additive, ..Quad::new(slot, Affine::rect(rect[0], rect[1], rect[2], rect[3])).colour(colour) });
}

/// The screen bounding box of `quads`.
fn bounds(quads: &[Quad]) -> Option<[f32; 4]> {
    let corners: Vec<(f32, f32)> = quads.iter()
        .flat_map(|q| [q.xform.apply(0.0, 0.0), q.xform.apply(1.0, 0.0), q.xform.apply(0.0, 1.0), q.xform.apply(1.0, 1.0)])
        .collect();
    if corners.is_empty() {
        return None;
    }
    let (x0, y0) = corners.iter().fold((f32::MAX, f32::MAX), |(a, b), &(x, y)| (a.min(x), b.min(y)));
    let (x1, y1) = corners.iter().fold((f32::MIN, f32::MIN), |(a, b), &(x, y)| (a.max(x), b.max(y)));
    Some([x0, y0, x1 - x0, y1 - y0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_constants_match_the_source() {
        assert_eq!(APPEAR_DURATION + ACCURACY_TRANSFORM_DELAY + ACCURACY_TRANSFORM_DURATION, 3650.0);
        assert_eq!(ACCURACY_TRANSFORM_DELAY + TEXT_APPEAR_DELAY, 1950.0);
    }

    #[test]
    fn gauge_avoids_the_notches_and_the_virtual_ss_region() {
        // Near the S cutoff: tipped past the notch, then the visual offset.
        let near = target_accuracy(0.9501, 4);
        assert!((near - (0.95 + GRADE_SPACING_PERCENTAGE / 2.0 - 0.001)).abs() < 1e-12);
        assert_eq!(target_accuracy(0.999, 4), 1.0 - 0.01 - GRADE_SPACING_PERCENTAGE / 2.0 - 0.001);
        assert_eq!(target_accuracy(1.0, 6), 1.0);
    }

    #[test]
    fn inverse_easing_lands_within_its_tolerance() {
        for target in [0.1, 0.5, 0.9, 0.99] {
            let t = inverse_easing(target);
            assert!((EASING.apply(t) - target).abs() <= 0.005);
        }
        assert_eq!(inverse_easing(0.0), 0.0);
    }

    #[test]
    fn badges_up_to_the_rank_appear_in_order() {
        let times = badge_times(0.97, 4, false);
        assert_eq!(times.iter().map(|t| t.0).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
        assert!(times.windows(2).all(|w| w[0].1 <= w[1].1));
        assert_eq!(times[0].1, ACCURACY_TRANSFORM_DELAY);
        // Silver: the S badge is SH and shows for an SH.
        assert_eq!(badge_times(0.97, 5, true).len(), 5);
        assert_eq!(badge_times(0.97, 4, true).len(), 4);
    }
}
