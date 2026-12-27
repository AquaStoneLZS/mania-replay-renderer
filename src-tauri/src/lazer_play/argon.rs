//! The Argon skin's mania pieces (`ManiaArgonSkinTransformer`).
//!
//! Ported from lazer (MIT, tag `2026.1117.0-lazer`),
//! `osu.Game.Rulesets.Mania/Skinning/Argon/`: `ArgonNotePiece.cs`,
//! `ArgonHoldNoteHeadPiece.cs`, `ArgonHoldNoteTailPiece.cs`,
//! `ArgonHoldBodyPiece.cs`, `ArgonHoldNoteHittingLayer.cs`,
//! `ArgonColumnBackground.cs`, `ArgonHitTarget.cs`, `ArgonKeyArea.cs`,
//! `ArgonHitExplosion.cs`, `ArgonJudgementPiece.cs`; the icon drawing
//! follows osu-framework `Graphics/Sprites/SpriteIcon.cs` (the glyph fitted
//! into the icon's size, centred).
//!
//! Laid out for scrolling down (the stage mirrors for up). Nested masks
//! keep only the innermost one, as elsewhere in the quad pipeline.

use super::assets::{draw_text, Font};
use super::judgement::{self, LazerResult};
use super::stage::{colour, darken, fade, lighten, opacity, Canvas, Layout};
use crate::framework::easing::{value_at, Easing};
use crate::framework::text::TextStyle;
use crate::framework::transforms::{mix, Rgba, Track};
use crate::gpu::quad::{Affine, Container, EdgeEffect, EdgeEffectKind, Quad};
use crate::gpu::SpriteBlend;

/// `ArgonNotePiece.NOTE_HEIGHT`, `NOTE_ACCENT_RATIO`, `CORNER_RADIUS`.
pub const NOTE_HEIGHT: f32 = 42.0;
const NOTE_ACCENT_RATIO: f32 = 0.82;
const CORNER_RADIUS: f32 = 3.4;
/// `Stage.HIT_TARGET_POSITION`.
const HIT_TARGET_POSITION: f32 = 110.0;

const WHITE: [f32; 4] = [1.0; 4];
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const CLEAR_BLACK: [f32; 4] = [0.0; 4];
/// `OsuColour.Gray(196 / 255f)`.
const GREY_196: [f32; 4] = [196.0 / 255.0, 196.0 / 255.0, 196.0 / 255.0, 1.0];

/// A masking container over the stage-local rect `r`.
fn container(to_screen: Affine, r: [f32; 4], corner_radius: f32) -> Container {
    Container { corner_radius, ..Container::new([0.0, 0.0, r[2], r[3]], to_screen.compose(&Affine::rect(r[0], r[1], 1.0, 1.0))) }
}

/// A box in a masking container's local space with a vertical gradient.
fn masked(canvas: &mut Canvas<'_>, c: &Container, r: [f32; 4], top: [f32; 4], bottom: [f32; 4], blend: SpriteBlend) {
    let q = Quad::new(canvas.white, c.to_screen.compose(&Affine::rect(r[0], r[1], r[2], r[3])))
        .gradient_vertical(top, bottom)
        .masked(c.mask());
    canvas.push(Quad { blend, ..q });
}

fn glow(colour: [f32; 4], radius: f32, roundness: f32) -> EdgeEffect {
    EdgeEffect { kind: EdgeEffectKind::Glow, colour, radius, roundness, offset: [0.0, 0.0], hollow: false }
}

/// `ArgonNotePiece` (and the hold head, `head`): a rounded box fading to
/// black, the accent over its lower 82 %, a white bar at the bottom and an
/// icon. `r` is x, top, width.
pub fn note(canvas: &mut Canvas<'_>, to_screen: Affine, r: [f32; 3], accent: [u8; 4], icon: Option<&Font>, head: bool, alpha: f32) {
    let accent = colour(accent);
    let [x, y, w] = r;
    let h = NOTE_HEIGHT;
    let piece = container(to_screen, [x, y, w, h], CORNER_RADIUS);
    masked(canvas, &piece, [0.0, 0.0, w, h], fade(opacity(BLACK, 0.0), alpha), fade(BLACK, alpha), SpriteBlend::Normal);
    let accent_h = h * NOTE_ACCENT_RATIO;
    let coloured = container(to_screen, [x, y + h - accent_h, w, accent_h], CORNER_RADIUS);
    masked(canvas, &coloured, [0.0, 0.0, w, accent_h], fade(lighten(accent, 0.1), alpha), fade(accent, alpha), SpriteBlend::Normal);
    // The bottom bar: a `Circle` the corner radius tall.
    let bar = container(to_screen, [x, y + h - CORNER_RADIUS * 2.0, w, CORNER_RADIUS * 2.0], CORNER_RADIUS);
    masked(canvas, &bar, [0.0, 0.0, w, CORNER_RADIUS * 2.0], fade(WHITE, alpha), fade(WHITE, alpha), SpriteBlend::Normal);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    if head {
        // A 20×5 circle 2 below the centre.
        let c = container(to_screen, [cx - 10.0, cy + 2.0 - 2.5, 20.0, 5.0], 2.5);
        masked(canvas, &c, [0.0, 0.0, 20.0, 5.0], fade(WHITE, alpha), fade(WHITE, alpha), SpriteBlend::Normal);
    } else if let Some(font) = icon {
        // AngleDown, 20×20 squashed to 0.7 tall, 4 below the centre.
        let Some(glyph) = font.font.glyph(super::ANGLE_DOWN) else { return };
        let Some(Some(page)) = font.pages.get(usize::from(glyph.page)) else { return };
        let (gw, gh) = (f32::from(glyph.width), f32::from(glyph.height));
        if gw <= 0.0 || gh <= 0.0 {
            return;
        }
        let fit = (20.0 / gw).min(20.0 / gh);
        let (iw, ih) = (gw * fit, gh * fit * 0.7);
        let rect = [cx - iw / 2.0, cy + 4.0 - ih / 2.0, iw, ih];
        let uv = [f32::from(glyph.x) / page.width, f32::from(glyph.y) / page.height, (f32::from(glyph.x) + gw) / page.width, (f32::from(glyph.y) + gh) / page.height];
        let q = Quad::new(page.slot, to_screen.compose(&Affine::rect(rect[0], rect[1], rect[2], rect[3]))).colour(fade(WHITE, alpha)).masked(piece.mask());
        canvas.push(Quad { uv, ..q });
    }
}

/// `ArgonHoldNoteHittingLayer`'s alpha over a hold's holding intervals:
/// from the next 160 ms sync point it pulses 1 → 0.5 (80 ms OutSine up,
/// 80 ms InSine down); letting go fades it out over 80 ms.
pub fn hitting_alpha(intervals: &[(f64, f64)], now: f64) -> f32 {
    const LENGTH: f64 = 80.0;
    // The value at `t` within a held interval starting at `start` from `from`.
    let held = |start: f64, from: f64, t: f64| -> f64 {
        let sync = start + (LENGTH * 2.0 - start.rem_euclid(LENGTH * 2.0));
        if t < sync {
            return from;
        }
        let iteration = ((t - sync) / (LENGTH * 2.0)).floor();
        let phase = (t - sync) - iteration * LENGTH * 2.0;
        let begin = if iteration == 0.0 { from } else { 0.5 };
        if phase < LENGTH {
            value_at(phase, begin, 1.0, 0.0, LENGTH, Easing::OutSine)
        } else {
            value_at(phase, 1.0, 0.5, LENGTH, LENGTH * 2.0, Easing::InSine)
        }
    };
    let mut alpha = 0.0f64;
    let mut released_at: Option<(f64, f64)> = None;
    for &(start, end) in intervals {
        if start > now {
            break;
        }
        let from = match released_at {
            Some((t, a)) => value_at(start, a, 0.0, t, t + LENGTH, Easing::None),
            None => 0.0,
        };
        if now < end {
            return held(start, from, now) as f32;
        }
        let at_end = held(start, from, end);
        released_at = Some((end, at_end));
        alpha = value_at(now, at_end, 0.0, end, end + LENGTH, Easing::None);
    }
    alpha as f32
}

/// The hitting layer: the accent lightened, at 0.3, added over `c`.
fn hitting_layer(canvas: &mut Canvas<'_>, c: &Container, r: [f32; 4], accent: [f32; 4], alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let colour = fade(opacity(lighten(accent, 0.2), 0.3), alpha);
    masked(canvas, c, r, colour, colour, SpriteBlend::Additive);
}

/// `ArgonHoldBodyPiece`: the accent darkened, rounded, with the hitting
/// layer over it.
pub fn hold_body(canvas: &mut Canvas<'_>, to_screen: Affine, r: [f32; 4], accent: [u8; 4], hitting: f32, alpha: f32) {
    let accent = colour(accent);
    let c = container(to_screen, r, CORNER_RADIUS);
    let bg = fade(darken(accent, 0.6), alpha);
    let local = [0.0, 0.0, r[2], r[3]];
    masked(canvas, &c, local, bg, bg, SpriteBlend::Normal);
    hitting_layer(canvas, &c, local, accent, hitting * alpha);
}

/// `ArgonHoldNoteTailPiece` over x, top, width.
pub fn hold_tail(canvas: &mut Canvas<'_>, to_screen: Affine, r: [f32; 3], accent: [u8; 4], hitting: f32, alpha: f32) {
    let accent = colour(accent);
    let [x, y, w] = r;
    let h = NOTE_HEIGHT;
    let outer = container(to_screen, [x, y, w, h], CORNER_RADIUS);
    masked(canvas, &outer, [0.0, 0.0, w, h * 0.9], fade(opacity(BLACK, 0.0), alpha), fade(BLACK, alpha), SpriteBlend::Normal);
    let accent_h = h * NOTE_ACCENT_RATIO;
    let inner = container(to_screen, [x, y + h - accent_h, w, accent_h], CORNER_RADIUS);
    let local = [0.0, 0.0, w, accent_h];
    let fg = fade(darken(accent, 0.6), alpha);
    masked(canvas, &inner, local, fg, fg, SpriteBlend::Normal);
    hitting_layer(canvas, &inner, local, accent, hitting * alpha);
    masked(
        canvas,
        &inner,
        [0.0, 0.0, w, accent_h * 0.5],
        fade(opacity(accent, 0.4), alpha),
        fade(opacity(accent, 0.0), alpha),
        SpriteBlend::Additive,
    );
}

pub fn column_fill(accent: [u8; 4]) -> [f32; 4] {
    opacity(darken(colour(accent), 3.0), 0.8)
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
    let c = container(to_screen, r, CORNER_RADIUS);
    if let Some(bg) = fill {
        masked(canvas, &c, [0.0, 0.0, r[2], r[3]], bg, bg, SpriteBlend::Normal);
    }
    if flash > 0.0 {
        let half = [0.0, r[3] / 2.0, r[2], r[3] / 2.0];
        masked(
            canvas,
            &c,
            half,
            fade(opacity(accent, 0.0), flash),
            fade(opacity(accent, 0.6), flash),
            SpriteBlend::Additive,
        );
    }
}

/// `ArgonHitTarget`: additive white at 0.3, the accent part of a note
/// tall, ending at the hit position `y`.
pub fn hit_target(canvas: &mut Canvas<'_>, to_screen: Affine, x: f32, w: f32, y: f32) {
    let h = NOTE_HEIGHT * NOTE_ACCENT_RATIO;
    let c = container(to_screen, [x, y - h, w, h], CORNER_RADIUS);
    let white = opacity(WHITE, 0.3);
    masked(canvas, &c, [0.0, 0.0, w, h], white, white, SpriteBlend::Additive);
}

/// An edge effect driven by transforms (colour and radius together).
struct EdgeTrack {
    colour: Track<Rgba>,
    radius: Track<f32>,
}

impl EdgeTrack {
    fn new() -> Self {
        EdgeTrack { colour: Track::new(Rgba(CLEAR_BLACK)), radius: Track::new(0.0) }
    }

    fn push(&mut self, at: f64, duration: f64, colour: [f32; 4], radius: f32) {
        self.colour.push(at, duration, Rgba(colour), Easing::OutQuint);
        self.radius.push(at, duration, radius, Easing::OutQuint);
    }

    fn value(&self, now: f64) -> EdgeEffect {
        glow(self.colour.value(now).0, self.radius.value(now), 0.0)
    }
}

/// `ArgonKeyArea`, proxied to the column's top level: a key gradient that
/// flashes on press, the hit target line and two icons whose glows follow
/// the key (70 ms in, 800 ms out).
pub fn key_area(canvas: &mut Canvas<'_>, l: &Layout, k: usize, accent: [u8; 4], presses: &[(f64, bool)], now: f64) {
    const IN: f64 = 70.0;
    const OUT: f64 = 800.0;
    let accent = colour(accent);
    let lighting = mix(accent, WHITE, 0.2);
    let darkened = darken(accent, 0.2);
    let mut bg_alpha = Track::new(0.0f32);
    let mut bg_colour = Track::new(Rgba(darkened));
    let mut line_colour = Track::new(Rgba(GREY_196));
    let mut line_glow = EdgeTrack::new();
    let mut top_scale = Track::new(1.0f32);
    let mut top_glow = EdgeTrack::new();
    let mut icon_colour = Track::new(Rgba(accent));
    let mut icon_glow = EdgeTrack::new();
    for &(t, down) in presses.iter().rev().take(8).rev() {
        if down {
            // FlashColour: the flash at once, back to the colour over 200 ms.
            bg_colour.push(t, 0.0, Rgba(lighten(accent, 0.8)), Easing::None);
            bg_colour.push(t, 200.0, Rgba(darkened), Easing::OutQuint);
            bg_alpha.push(t, IN, 1.0, Easing::OutQuint);
            bg_alpha.then(500.0, 0.8, Easing::None);
            line_colour.push(t, IN, Rgba(WHITE), Easing::OutQuint);
            line_glow.push(t, IN, opacity(lighting, 0.4), 20.0);
            top_scale.push(t, IN, 0.9, Easing::OutQuint);
            top_glow.push(t, IN, opacity(lighting, 0.1), 20.0);
            icon_colour.push(t, IN, Rgba(WHITE), Easing::OutQuint);
            icon_glow.push(t, IN, opacity(lighting, 0.2), 60.0);
        } else {
            let clear = opacity(lighting, 0.0);
            bg_alpha.push(t, 50.0, 0.3, Easing::OutQuint);
            bg_alpha.then(OUT, 0.0, Easing::OutQuint);
            top_scale.push(t, 200.0, 1.0, Easing::OutQuint);
            top_glow.push(t, OUT, clear, 20.0);
            line_colour.push(t, OUT, Rgba(GREY_196), Easing::OutQuint);
            line_glow.push(t, OUT, clear, 25.0);
            icon_colour.push(t, OUT, Rgba(accent), Easing::OutQuint);
            icon_glow.push(t, OUT, clear, 30.0);
        }
    }
    let to_screen = l.to_screen();
    let (x, w) = l.columns[k];
    let area_h = HIT_TARGET_POSITION + CORNER_RADIUS * 2.0;
    let top = l.height - area_h;
    let a = bg_alpha.value(now);
    if a > 0.0 {
        let c = container(to_screen, [x, top, w, area_h], CORNER_RADIUS);
        let colour = fade(bg_colour.value(now).0, a);
        masked(canvas, &c, [0.0, 0.0, w, area_h], colour, colour, SpriteBlend::Normal);
    }
    // The hit target line: a `Circle` the corner radius tall at the top.
    let line = container(to_screen, [x, top, w, CORNER_RADIUS * 2.0], CORNER_RADIUS);
    canvas.edge(&line, &line_glow.value(now), 1.0);
    let lc = line_colour.value(now).0;
    masked(canvas, &line, [0.0, 0.0, w, CORNER_RADIUS * 2.0], lc, lc, SpriteBlend::Normal);
    let cx = x + w / 2.0;
    // Bottom icon: three 8-unit circles in a 22×4 container centred 30
    // above the bottom (additive).
    let icon = icon_colour.value(now).0;
    let glow_now = icon_glow.value(now);
    let base = l.height - 30.0 + 2.0;
    for (dx, dy) in [(0.0, 0.0), (-7.0, 8.4), (7.0, 8.4)] {
        let c = container(to_screen, [cx + dx - 4.0, base + dy - 4.0, 8.0, 8.0], 4.0);
        canvas.edge(&c, &glow_now, 1.0);
        masked(canvas, &c, [0.0, 0.0, 8.0, 8.0], icon, icon, SpriteBlend::Additive);
    }
    // Top icon: a 22×14 ring, 30 below the top, scaled about its centre.
    let s = top_scale.value(now);
    let (iw, ih) = (22.0 * s, 14.0 * s);
    let ring = Container {
        border_thickness: 4.0,
        border_colour: WHITE,
        ..Container::new(
            [0.0, 0.0, 22.0, 14.0],
            to_screen.compose(&Affine { a: s, b: 0.0, c: 0.0, d: s, tx: cx - iw / 2.0, ty: top + 30.0 - ih / 2.0 }),
        )
    };
    let ring = Container { corner_radius: 7.0, ..ring };
    canvas.edge(&ring, &top_glow.value(now), 1.0);
    canvas.masked_rect_always(&ring, [0.0, 0.0, 22.0, 14.0]);
}

/// `ArgonHitExplosion`: the accent part of a note at the hit position,
/// nearly white with an accent glow, fading out over 200 ms.
pub fn explosion(canvas: &mut Canvas<'_>, l: &Layout, (x, w): (f32, f32), accent: [u8; 4], since: f64) {
    let accent = colour(accent);
    let alpha = value_at(since, 1.0, 0.0, 0.0, judgement::EXPLOSION_DURATION, Easing::Out) as f32;
    let h = NOTE_HEIGHT * NOTE_ACCENT_RATIO;
    let c = container(l.to_screen(), [x, l.scroll_length() - h, w, h], CORNER_RADIUS);
    canvas.edge(&c, &glow(accent, 60.0, 40.0), alpha);
    let fill = fade(mix(accent, WHITE, 0.8), alpha);
    masked(canvas, &c, [0.0, 0.0, w, h], fill, fill, SpriteBlend::Additive);
}

/// How long an Argon judgement lives (its own 800 ms fade).
pub const JUDGEMENT_LIFETIME: f64 = 800.0;

/// `ArgonJudgementPiece`: Torus 28 with 10 spacing, additive, 180 above the
/// hit position; hits grow to 1.4 over 1.8 s and throw rings, misses drop
/// and tilt.
pub fn judgement(canvas: &mut Canvas<'_>, l: &Layout, font: &Font, result: &LazerResult, since: f64) {
    let text = judgement::TEXTS[result.result];
    let tint = judgement::colour(result.result);
    let alpha = value_at(since, 1.0, 0.0, 0.0, JUDGEMENT_LIFETIME, Easing::None) as f32;
    if alpha <= 0.0 {
        return;
    }
    let miss = !result.is_hit();
    let (scale, offset, rotation) = if miss {
        (
            value_at(since, 1.6, 1.0, 0.0, 100.0, Easing::In) as f32,
            value_at(since, 0.0, 100.0, 0.0, 800.0, Easing::InQuint) as f32,
            value_at(since, 0.0, 40.0, 0.0, 800.0, Easing::InQuint) as f32,
        )
    } else {
        (1.0, 0.0, 0.0)
    };
    let centre = (l.width / 2.0, l.scroll_length() - 180.0);
    let piece = judgement::placed(l, centre, [0.0, offset], rotation, [scale, scale]);
    let style = TextStyle { size: 28.0, spacing: 10.0, ..Default::default() };
    let bounds = super::assets::measure(font, text, style);
    let text_scale = if miss { 1.0 } else { value_at(since, 1.0, 1.4, 0.0, 1800.0, Easing::OutQuint) as f32 };
    let text_space = piece.compose(&Affine {
        a: text_scale,
        b: 0.0,
        c: 0.0,
        d: text_scale,
        tx: -bounds[0] * text_scale / 2.0,
        ty: -bounds[1] * text_scale / 2.0,
    });
    draw_text(canvas, font, text_space, text, style, fade(tint, alpha), SpriteBlend::Additive);
    if !miss {
        rings(canvas, piece, result, since, tint, alpha);
    }
}

/// `RingExplosion`: small (9) and large (14) rings of thickness 4 thrown
/// from 0.3 of their way out over 600 ms OutQuint, fading over 1 s
/// OutQuint. lazer feeds degrees to `MathF.Cos`/`Sin` as radians; kept.
fn rings(canvas: &mut Canvas<'_>, piece: Affine, result: &LazerResult, since: f64, tint: [f32; 4], alpha: f32) {
    let (small, large, travel) = match result.result {
        1 => (3, 0, 52.0 * 0.3),
        2 | 3 => (4, 0, 52.0 * 0.6),
        _ => (4, 4, 52.0),
    };
    let fade_out = value_at(since, 1.0, 0.0, 0.0, 1000.0, Easing::OutQuint) as f32;
    let progress = value_at(since, 0.3, 1.0, 0.0, 600.0, Easing::OutQuint) as f32;
    for i in 0..small + large {
        let size = if i < small { 9.0 } else { 14.0 };
        let direction = judgement::random(result.seed(10 + 2 * i as u64), 0.0, 360.0);
        let distance = judgement::random(result.seed(11 + 2 * i as u64), travel / 2.0, travel);
        let (px, py) = (direction.cos() * distance * progress, direction.sin() * distance * progress);
        let ring = Container {
            corner_radius: size / 2.0,
            border_thickness: 4.0,
            border_colour: fade(tint, alpha * fade_out),
            ..Container::new([0.0, 0.0, size, size], piece.compose(&Affine::rect(px - size / 2.0, py - size / 2.0, 1.0, 1.0)))
        };
        let q = Quad::new(canvas.white, ring.to_screen.compose(&Affine::rect(0.0, 0.0, size, size)))
            .colour([1.0, 1.0, 1.0, 0.0])
            .masked(ring.mask());
        canvas.push_always(Quad { blend: SpriteBlend::Additive, ..q });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hitting_layer_pulses_from_the_next_sync_point() {
        // Held from 100: waits at 0 until 160, peaks at 240, dips at 320.
        let held = [(100.0, f64::INFINITY)];
        assert_eq!(hitting_alpha(&held, 150.0), 0.0);
        assert_eq!(hitting_alpha(&held, 240.0), 1.0);
        assert_eq!(hitting_alpha(&held, 320.0), 0.5);
        assert_eq!(hitting_alpha(&held, 400.0), 1.0);
        // Let go at 240: fades from 1 over 80 ms.
        assert_eq!(hitting_alpha(&[(100.0, 240.0)], 280.0), 0.5);
    }
}
