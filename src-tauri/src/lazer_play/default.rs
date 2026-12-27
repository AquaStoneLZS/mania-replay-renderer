//! The mania ruleset's default pieces (what the Triangles skin shows).
//!
//! Ported from lazer (MIT, tag `2026.1117.0-lazer`),
//! `osu.Game.Rulesets.Mania/`:
//! `UI/Components/DefaultStageBackground.cs`,
//! `UI/Components/DefaultColumnBackground.cs`,
//! `UI/Components/DefaultHitTarget.cs`, `UI/Components/DefaultKeyArea.cs`,
//! `Skinning/Default/DefaultNotePiece.cs`,
//! `Skinning/Default/DefaultBodyPiece.cs`,
//! `Skinning/Default/DefaultBarLine.cs`, `UI/DefaultHitExplosion.cs`,
//! `UI/DefaultManiaJudgementPiece.cs` over
//! `osu.Game/Rulesets/Judgements/DefaultJudgementPiece.cs`.
//! Laid out for scrolling down (the stage mirrors for up).

use super::assets::{draw_text, Font};
use super::judgement::{self, LazerResult};
use super::stage::{colour, darken, fade, lighten, opacity, Canvas, Layout};
use crate::framework::easing::{value_at, Easing};
use crate::framework::text::TextStyle;
use crate::framework::transforms::{mix, Track};
use crate::gpu::quad::{edge_effect, Affine, Container, EdgeEffect, EdgeEffectKind, Quad, Shape};
use crate::gpu::SpriteBlend;

/// `DefaultNotePiece.NOTE_HEIGHT`.
pub const NOTE_HEIGHT: f32 = 12.0;
/// `Stage.HIT_TARGET_POSITION` (the default key area's fixed height).
const KEY_AREA_HEIGHT: f32 = 110.0;

const WHITE: [f32; 4] = [1.0; 4];
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
/// `Colour4.Transparent` (transparent white).
const TRANSPARENT: [f32; 4] = [1.0, 1.0, 1.0, 0.0];

fn glow(colour: [f32; 4], radius: f32) -> EdgeEffect {
    EdgeEffect { kind: EdgeEffectKind::Glow, colour, radius, roundness: 0.0, offset: [0.0, 0.0], hollow: false }
}

/// A masking container over the local rect (x, y, w, h) of `to_screen`.
fn container(to_screen: Affine, r: [f32; 4], corner_radius: f32) -> Container {
    Container { corner_radius, ..Container::new([0.0, 0.0, r[2], r[3]], to_screen.compose(&Affine::rect(r[0], r[1], 1.0, 1.0))) }
}

/// A masking container of size `size` centred on the local origin of
/// `to_screen`, circular (`CircularContainer`).
fn circle(to_screen: Affine, size: [f32; 2]) -> Container {
    let mut c = Container::new([-size[0] / 2.0, -size[1] / 2.0, size[0], size[1]], to_screen);
    c.corner_radius = size[0].min(size[1]).abs() / 2.0;
    c
}

fn glow_round(colour: [f32; 4], radius: f32, roundness: f32) -> EdgeEffect {
    EdgeEffect { roundness, ..glow(colour, radius) }
}

/// `DefaultHitExplosion` for `result`, `since` ms after it: an explosion
/// a column wide and a note tall at the hit position, squashed to 0.6.
/// Its two thin glows lean by a random ±15° each.
pub fn explosion(canvas: &mut Canvas<'_>, l: &Layout, (x, w): (f32, f32), accent: [u8; 4], result: &LazerResult, since: f64) {
    const DURATION: f64 = judgement::EXPLOSION_DURATION;
    let accent = colour(accent);
    let alpha = value_at(since, 1.0, 0.0, 0.0, DURATION, Easing::Out) as f32;
    let base = judgement::placed(l, (x + w / 2.0, l.scroll_length() - NOTE_HEIGHT / 2.0), [0.0, 0.0], 0.0, [1.0, 0.6]);
    let (bw, bh) = (w, NOTE_HEIGHT);
    // largeFaint: 0.8 of the box, widening to 4 over 200 ms, fading out over 400 ms.
    let faint_w = value_at(since, 0.8, 4.0, 0.0, DURATION, Easing::OutQuint) as f32;
    let faint_alpha = value_at(since, 1.0, 0.0, 0.0, DURATION * 2.0, Easing::None) as f32;
    let faint = circle(base, [bw * faint_w, bh * 0.8]);
    canvas.edge(&faint, &glow_round(opacity(mix(accent, WHITE, 0.1), 0.3), 200.0, 160.0), alpha * faint_alpha);
    // mainGlow1: the box, growing to 1.4.
    let s = value_at(since, 1.0, 1.4, 0.0, DURATION, Easing::OutQuint) as f32;
    let main = circle(base.compose(&Affine { a: s, b: 0.0, c: 0.0, d: s, tx: 0.0, ty: 0.0 }), [bw, bh]);
    canvas.edge(&main, &glow_round(mix(accent, WHITE, 0.6), 50.0, 20.0), alpha);
    for salt in [2, 3] {
        let angle = judgement::random(result.seed(salt), -15.0, 15.0).to_radians();
        let (sin, cos) = angle.sin_cos();
        let rotated = base.compose(&Affine { a: cos, b: sin, c: -sin, d: cos, tx: 0.0, ty: 0.0 });
        let thin = circle(rotated, [bw * 0.01, bh * 10.0]);
        canvas.edge(&thin, &glow_round(mix(accent, WHITE, 0.4), 40.0, 80.0), alpha);
    }
}

/// How long a default judgement lives (`LatestTransformEndTime`).
pub fn judgement_lifetime(result: usize) -> f64 {
    if result == judgement::MISS { 800.0 } else { 300.0 }
}

/// `DefaultManiaJudgementPiece`: Venera Bold 25, squeezed to 0.85 wide,
/// 180 above the hit position (in the hit-position-padded area).
pub fn judgement(canvas: &mut Canvas<'_>, l: &Layout, font: &Font, result: &LazerResult, since: f64) {
    let text = judgement::TEXTS[result.result];
    let colour = judgement::colour(result.result);
    let (scale, alpha, offset, rotation) = if result.result == judgement::MISS {
        (
            value_at(since, 1.6, 1.0, 0.0, 100.0, Easing::In) as f32,
            value_at(since, 1.0, 0.0, 0.0, 800.0, Easing::None) as f32,
            value_at(since, 0.0, 100.0, 0.0, 800.0, Easing::InQuint) as f32,
            value_at(since, 0.0, 40.0, 0.0, 800.0, Easing::InQuint) as f32,
        )
    } else {
        let scale = if since < 50.0 {
            value_at(since, 0.8, 1.0, 0.0, 250.0, Easing::OutElastic)
        } else {
            let at = value_at(50.0, 0.8, 1.0, 0.0, 250.0, Easing::OutElastic);
            value_at(since, at, 0.75, 50.0, 300.0, Easing::None)
        };
        (scale as f32, value_at(since, 1.0, 0.0, 50.0, 250.0, Easing::None) as f32, 0.0, 0.0)
    };
    if alpha <= 0.0 {
        return;
    }
    let style = TextStyle { size: 25.0, ..Default::default() };
    let bounds = super::assets::measure(font, text, style);
    let centre = (l.width / 2.0, l.scroll_length() - 180.0);
    let piece = judgement::placed(l, centre, [0.0, offset], rotation, [scale, scale]);
    // The text, 0.85 wide, centred in the piece.
    let text_space = piece.compose(&Affine { a: 0.85, b: 0.0, c: 0.0, d: 1.0, tx: -bounds[0] * 0.85 / 2.0, ty: -bounds[1] / 2.0 });
    draw_text(canvas, font, text_space, text, style, fade(colour, alpha), SpriteBlend::Normal);
}

/// A column's key transitions replayed onto a track. Older transitions
/// have long settled, so only the latest are replayed, from the value the
/// one before them settles at.
fn replay(
    presses: &[(f64, bool)],
    initial: f32,
    settled: impl Fn(bool) -> f32,
    press: impl Fn(&mut Track, f64),
    release: impl Fn(&mut Track, f64),
) -> Track {
    const RECENT: usize = 32;
    let from = presses.len().saturating_sub(RECENT);
    let start = if from == 0 { initial } else { settled(presses[from - 1].1) };
    let mut track = Track::new(start);
    for &(t, down) in &presses[from..] {
        if down {
            press(&mut track, t);
        } else {
            release(&mut track, t);
        }
    }
    track
}

pub fn stage_background(canvas: &mut Canvas<'_>, layout: &Layout, overrides: &[Option<[u8; 4]>]) {
    // Leave openings only under translucent overrides. Keep the black column gaps.
    let mut left = 0.0;
    let mut fill = |x, width| {
        canvas.rect(layout.to_screen(), [x, 0.0, width, layout.height], BLACK, SpriteBlend::Normal);
    };
    for (&(x, width), lane) in layout.columns.iter().zip(overrides) {
        if lane.is_none_or(|rgba| rgba[3] == 255) {
            continue;
        }
        if x > left {
            fill(left, x - left);
        }
        left = x + width;
    }
    if left < layout.width {
        fill(left, layout.width - left);
    }
}

/// `DefaultColumnBackground` overlay alpha: up to 1 and settling at 0.5
/// on press, back to 0 on release.
pub fn column_flash(presses: &[(f64, bool)], now: f64) -> f32 {
    replay(
        presses,
        0.0,
        |down| if down { 0.5 } else { 0.0 },
        |t, at| {
            t.push(at, 50.0, 1.0, Easing::OutQuint);
            t.then(250.0, 0.5, Easing::OutQuint);
        },
        |t, at| t.push(at, 250.0, 0.0, Easing::OutQuint),
    )
    .value(now)
}

pub fn column_fill(accent: [u8; 4]) -> [f32; 4] {
    darken(colour(accent), 5.0)
}

pub fn column_background(
    canvas: &mut Canvas<'_>,
    to_screen: Affine,
    r: [f32; 4],
    accent: [u8; 4],
    flash: f32,
    fill: Option<[f32; 4]>,
) {
    let accent = colour(accent);
    if let Some(bg) = fill {
        canvas.rect(to_screen, r, bg, SpriteBlend::Normal);
    }
    let half = [r[0], r[1] + r[3] / 2.0, r[2], r[3] / 2.0];
    let (dim, bright) = (opacity(accent, 0.0), opacity(accent, 0.6));
    canvas.gradient(to_screen, half, fade(dim, flash), fade(bright, flash), SpriteBlend::Additive);
}

/// `DefaultHitTarget`: a dark bar a note tall and a glowing line, both
/// ending at the hit position `y`.
pub fn hit_target(canvas: &mut Canvas<'_>, to_screen: Affine, x: f32, w: f32, y: f32, accent: [u8; 4]) {
    canvas.rect(to_screen, [x, y - NOTE_HEIGHT, w, NOTE_HEIGHT], opacity(BLACK, 0.6), SpriteBlend::Normal);
    let line = container(to_screen, [x, y - 2.0, w, 2.0], 0.0);
    canvas.edge(&line, &glow(opacity(colour(accent), 0.5), 5.0), 1.0);
    canvas.masked_rect(&line, [0.0, 0.0, w, 2.0], WHITE, SpriteBlend::Normal);
}

/// `DefaultKeyArea` key icon scale: 1.4 settling at 1.3 on press, 1 on
/// release.
pub fn key_scale(presses: &[(f64, bool)], now: f64) -> f32 {
    replay(
        presses,
        1.0,
        |down| if down { 1.3 } else { 1.0 },
        |t, at| {
            t.push(at, 50.0, 1.4, Easing::OutQuint);
            t.then(250.0, 1.3, Easing::OutQuint);
        },
        |t, at| t.push(at, 125.0, 1.0, Easing::OutQuint),
    )
    .value(now)
}

/// `DefaultKeyArea`: a gradient at the bottom and a bordered key icon.
pub fn key_area(canvas: &mut Canvas<'_>, to_screen: Affine, r: [f32; 4], accent: [u8; 4], scale: f32) {
    let top = r[1] + r[3] - KEY_AREA_HEIGHT;
    let shade = [r[0], top, r[2], KEY_AREA_HEIGHT];
    canvas.gradient(to_screen, shade, fade(opacity(BLACK, 0.0), 0.5), fade(BLACK, 0.5), SpriteBlend::Normal);
    // 10×10, centred at (centre, top + 20), scaled about its centre.
    let size = 10.0 * scale;
    let (cx, cy) = (r[0] + r[2] / 2.0, top + 20.0);
    let icon = Container {
        corner_radius: 3.0,
        border_thickness: 2.0,
        border_colour: WHITE,
        ..Container::new(
            [0.0, 0.0, 10.0, 10.0],
            to_screen.compose(&Affine { a: scale, b: 0.0, c: 0.0, d: scale, tx: cx - size / 2.0, ty: cy - size / 2.0 }),
        )
    };
    canvas.edge(&icon, &glow(opacity(colour(accent), 0.5), 5.0), 1.0);
    // The transparent, always-present box the border draws over.
    canvas.masked_rect_always(&icon, [0.0, 0.0, 10.0, 10.0]);
}

/// `DefaultNotePiece` (also the default hold head and tail): a white
/// rounded box with a faint accent half and an accent glow. `r` is x, top,
/// width.
pub fn note(canvas: &mut Canvas<'_>, to_screen: Affine, r: [f32; 3], accent: [u8; 4], alpha: f32) {
    let accent = colour(accent);
    let piece = container(to_screen, [r[0], r[1], r[2], NOTE_HEIGHT], 5.0);
    canvas.edge(&piece, &glow(opacity(lighten(accent, 1.0), 0.2), 10.0), alpha);
    canvas.masked_rect(&piece, [0.0, 0.0, r[2], NOTE_HEIGHT], fade(WHITE, alpha), SpriteBlend::Normal);
    let half = NOTE_HEIGHT / 2.0;
    canvas.masked_rect(&piece, [0.0, half, r[2], half], fade(lighten(accent, 0.9), 0.1 * alpha), SpriteBlend::Normal);
}

/// The hold body's foreground colour: the accent at half opacity, pulsing
/// to the lightened accent every 100 ms while held, in step with the
/// clock (`ForegroundPiece.onAccentChanged`).
fn body_foreground(accent: [f32; 4], holding_since: Option<f64>, now: f64) -> [f32; 4] {
    const ANIMATION: f64 = 50.0;
    let base = opacity(accent, 0.5);
    let Some(since) = holding_since else { return base };
    let start = since + (ANIMATION * 2.0 - since.rem_euclid(ANIMATION * 2.0));
    if now < start {
        return base;
    }
    let lit = lighten(accent, 0.2);
    let phase = (now - start).rem_euclid(ANIMATION * 2.0);
    let (from, to, t) = if phase < ANIMATION { (base, lit, phase / ANIMATION) } else { (lit, base, (phase - ANIMATION) / ANIMATION) };
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t as f32)
}

/// `DefaultBodyPiece`, additive: the accent at 0.7, and a foreground with
/// a soft hole along its middle (a 5-wide capsule glowing by the body's
/// width, subtracted from a filled buffer). `r` is the body rect.
pub fn hold_body(canvas: &mut Canvas<'_>, to_screen: Affine, r: [f32; 4], accent: [u8; 4], holding_since: Option<f64>, now: f64, alpha: f32) {
    let accent = colour(accent);
    canvas.rect(to_screen, r, fade(opacity(accent, 0.7), alpha), SpriteBlend::Additive);
    let [x, y, w, h] = r;
    let hole_h = (h - w).max(0.0);
    let hole = container(to_screen, [x + w / 2.0 - 2.5, y + h / 2.0 - hole_h / 2.0, 5.0, hole_h], 5.0f32.min(hole_h) / 2.0);
    let Some(glow) = edge_effect(canvas.white, &hole.mask(), hole.to_screen, &glow(WHITE, w), 1.0) else { return };
    let Some(mask) = glow.mask else { return };
    let q = Quad::new(canvas.white, to_screen.compose(&Affine::rect(x, y, w, h)))
        .colour(fade(body_foreground(accent, holding_since, now), alpha))
        .masked(mask);
    canvas.push(Quad { shape: Shape::InvertMask, blend: SpriteBlend::Additive, ..q });
}

/// `DefaultBarLine` on a `DrawableBarLine` one unit tall whose bottom is
/// at `y`: a white line (thicker and brighter when major) with additive
/// gradient anchors past both stage edges on major lines.
pub fn bar_line(canvas: &mut Canvas<'_>, to_screen: Affine, width: f32, y: f32, major: bool, alpha: f32) {
    let height = if major { 1.7 } else { 1.2 };
    let main_alpha = if major { 0.5 } else { 0.2 };
    let top = y - 0.5 - height / 2.0;
    canvas.rect(to_screen, [0.0, top, width, height], fade(WHITE, main_alpha * alpha), SpriteBlend::Normal);
    if major {
        let a = main_alpha * 0.3 * alpha;
        canvas.horizontal(to_screen, [-10.0, top, 10.0, height], fade(TRANSPARENT, a), fade(WHITE, a), SpriteBlend::Additive);
        canvas.horizontal(to_screen, [width, top, 10.0, height], fade(WHITE, a), fade(TRANSPARENT, a), SpriteBlend::Additive);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_flash_rises_settles_and_falls() {
        let presses = [(100.0, true), (1000.0, false)];
        assert_eq!(column_flash(&presses[..0], 50.0), 0.0);
        assert_eq!(column_flash(&presses[..1], 150.0), 1.0);
        assert_eq!(column_flash(&presses[..1], 900.0), 0.5);
        assert_eq!(column_flash(&presses, 1250.0), 0.0);
    }

    #[test]
    fn key_icon_scale_follows_its_sequence() {
        let presses = [(0.0, true), (20.0, false)];
        // Released mid-rise: shrinks back from where it was.
        let at_release = key_scale(&presses[..1], 20.0);
        assert!(at_release > 1.0 && at_release < 1.4);
        assert_eq!(key_scale(&presses, 145.0), 1.0);
        assert_eq!(key_scale(&presses[..1], 400.0), 1.3);
    }

    #[test]
    fn the_body_pulses_in_step_with_the_clock() {
        let accent = [0.5, 0.25, 0.0, 1.0];
        assert_eq!(body_foreground(accent, None, 500.0), [0.5, 0.25, 0.0, 0.5]);
        // Holding from 130: the pulse starts at 200.
        assert_eq!(body_foreground(accent, Some(130.0), 190.0), [0.5, 0.25, 0.0, 0.5]);
        let lit = body_foreground(accent, Some(130.0), 250.0);
        for (got, want) in lit.iter().zip([0.6, 0.3, 0.0, 1.0]) {
            assert!((got - want).abs() < 1e-6);
        }
        assert_eq!(body_foreground(accent, Some(130.0), 300.0), [0.5, 0.25, 0.0, 0.5]);
    }
}
