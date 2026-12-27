//! The mania legacy-skin pieces (`ManiaLegacySkinTransformer`).
//!
//! Ported from lazer (MIT, tag `2026.1117.0-lazer`),
//! `osu.Game.Rulesets.Mania/Skinning/Legacy/`: `LegacyManiaColumnElement.cs`
//! (fallback names), `LegacyNotePiece.cs`, `LegacyHoldNoteHeadPiece.cs`,
//! `LegacyHoldNoteTailPiece.cs`, `LegacyBodyPiece.cs`,
//! `LegacyColumnBackground.cs`, `LegacyStageBackground.cs`,
//! `LegacyHitTarget.cs`, `HitTargetInsetContainer.cs`, `LegacyKeyArea.cs`,
//! `LegacyHitExplosion.cs`, `LegacyStageForeground.cs`, `LegacyBarLine.cs`,
//! `LegacyManiaJudgementPiece.cs`; `osu.Game/Skinning/LegacyColourCompatibility.cs`.
//!
//! Laid out for scrolling down; the stage mirrors for up, so the pieces
//! lazer does not flip with the direction flip their texture back.

use serde::{Deserialize, Serialize};

use super::assets::{Assets, Tex};
use super::judgement::LazerResult;
use super::spec::Anim;
use super::stage::{colour, fade, Canvas, Layout};
use crate::framework::easing::Easing;
use crate::framework::transforms::{mix, Track};
use crate::gpu::quad::Affine;
use crate::gpu::SpriteBlend;

/// One column's legacy lookups.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LegacyColumn {
    pub note: Option<Anim>,
    pub head: Option<Anim>,
    pub tail: Option<Anim>,
    pub body: Option<Anim>,
    /// `lightingL` and `HoldNoteLightScale`.
    pub hold_light: Option<Anim>,
    pub hold_light_scale: f32,
    /// `lightingN` and `ExplosionScale`.
    pub explosion: Option<Anim>,
    pub explosion_scale: f32,
    pub key_up: Option<usize>,
    pub key_down: Option<usize>,
    pub keys_under_notes: bool,
    /// `mania-stage-light`, `LightPosition`, `ColourLight`.
    pub stage_light: Option<Anim>,
    pub light_position: f32,
    pub light_colour: [u8; 4],
    pub left_line_width: f32,
    pub right_line_width: f32,
    pub has_right_line: bool,
    pub line_colour: [u8; 4],
    pub background_colour: [u8; 4],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LegacyStage {
    pub columns: Vec<LegacyColumn>,
    /// `WidthForNoteHeightScale`.
    pub note_height_width: Option<f32>,
    /// `NoteBodyStyle` is `Stretch`.
    pub body_stretch: bool,
    pub left_stage: Option<usize>,
    pub right_stage: Option<usize>,
    pub hint: Option<usize>,
    pub show_judgement_line: bool,
    pub judgement_line_colour: [u8; 4],
    pub bottom: Option<Anim>,
    pub bar_line_height: f32,
    pub bar_line_colour: [u8; 4],
    /// `HitPosition` and `ScorePosition` as the judgement piece reads them
    /// (both default to 0 there).
    pub judgement_hit_position: f32,
    pub score_position: f32,
}

/// `LegacySkin.STABLE_MAGIC_SCALE_FACTOR`.
const STABLE_MAGIC_SCALE_FACTOR: f32 = 1.6;
/// `Colour4.DarkGray`.
const DARK_GRAY: [f32; 4] = [169.0 / 255.0, 169.0 / 255.0, 169.0 / 255.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];
/// `LegacyHitExplosion.FADE_IN_DURATION`.
pub const EXPLOSION_FADE_IN: f64 = 80.0;

/// `LegacyColourCompatibility.ApplyWithDoubledAlpha`: the alpha applies as
/// the drawable's alpha and (unless zero) again in its colour.
pub(super) fn doubled_alpha(c: [u8; 4]) -> [f32; 4] {
    let c = colour(c);
    [c[0], c[1], c[2], c[3] * c[3]]
}

/// `DisallowZeroAlpha`.
fn opaque_if_clear(c: [u8; 4]) -> [f32; 4] {
    let c = colour(c);
    if c[3] == 0.0 { [c[0], c[1], c[2], 1.0] } else { c }
}

/// A texture drawn upside down (`uv` with its rows swapped).
fn uv(flip: bool) -> [f32; 4] {
    if flip { [0.0, 1.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0, 1.0] }
}

/// The colour of a hold's pieces: white, darkening to `DarkGray` over
/// 60 ms from when the hold first went missing (`applyMissingDim`).
pub fn missing_dim(now: f64, missing: Option<f64>) -> [f32; 4] {
    match missing {
        Some(m) if now >= m + 60.0 => DARK_GRAY,
        Some(m) if now > m => mix(WHITE, DARK_GRAY, ((now - m) / 60.0) as f32),
        _ => WHITE,
    }
}

/// A note piece's height at column width `w` (`LegacyNotePiece.Update`:
/// scaled by `(DrawWidth, WidthForNoteHeightScale ?? DrawWidth) /
/// DisplayWidth`).
pub fn note_height(tex: Option<Tex>, w: f32, note_height_width: Option<f32>) -> f32 {
    match tex {
        Some(t) if t.width > 0.0 => t.height * note_height_width.unwrap_or(w) / t.width,
        _ => 0.0,
    }
}

/// A note, hold head or tail piece over x, top, width, height; the tail
/// flips (`LegacyHoldNoteTailPiece` inverts the direction).
pub fn note(canvas: &mut Canvas<'_>, to_screen: Affine, r: [f32; 4], tex: Tex, flip: bool, tint: [f32; 4], alpha: f32) {
    canvas.sprite_uv(to_screen, r, tex, uv(flip), fade(tint, alpha), SpriteBlend::Normal);
}

/// `LegacyBodyPiece`: the body sprite fills `r` from its top; unless the
/// style is `Stretch` it is drawn `32800 / height` times taller (at least
/// as tall as the body) and masked by the hold.
pub fn body(canvas: &mut Canvas<'_>, to_screen: Affine, r: [f32; 4], tex: Tex, stretch: bool, tint: [f32; 4], alpha: f32) {
    if r[3] <= 0.0 {
        return;
    }
    let h = if stretch { r[3] } else { r[3].max(32800.0) };
    canvas.sprite(to_screen, [r[0], r[1], r[2], h], tex, fade(tint, alpha), SpriteBlend::Normal);
}

/// The alpha of a hold's `lightingL`: fading in over 80 ms whenever the
/// hold is held and out over 120 ms when let go.
pub fn hold_light_alpha(intervals: &[(f64, f64)], now: f64) -> f32 {
    let mut track = Track::new(0.0f32);
    for &(start, end) in intervals {
        if start > now {
            break;
        }
        track.push(start, 80.0, 1.0, Easing::None);
        if end.is_finite() {
            track.push(end, 120.0, 0.0, Easing::None);
        }
    }
    track.value(now)
}

/// `lightingL` centred on the hit position of the column `(x, w)`.
pub fn hold_light(canvas: &mut Canvas<'_>, l: &Layout, (x, w): (f32, f32), tex: Tex, scale: f32, alpha: f32) {
    let (tw, th) = (tex.width * scale, tex.height * scale);
    let r = [x + w / 2.0 - tw / 2.0, l.scroll_length() - th / 2.0, tw, th];
    canvas.sprite_uv(l.to_screen(), r, tex, uv(l.up), fade(WHITE, alpha), SpriteBlend::Additive);
}

/// `lightingN` for a hit judged at `time`: from the first frame, 80 ms in
/// and 120 ms out, centred on the hit position.
pub fn explosion(canvas: &mut Canvas<'_>, l: &Layout, (x, w): (f32, f32), anim: &Anim, assets: &Assets, scale: f32, since: f64) {
    let Some(tex) = assets.get(anim.frame(since)) else { return };
    let mut track = Track::new(0.0f32);
    track.push(0.0, EXPLOSION_FADE_IN, 1.0, Easing::None);
    track.then(120.0, 0.0, Easing::None);
    let alpha = track.value(since);
    let (tw, th) = (tex.width * scale, tex.height * scale);
    let r = [x + w / 2.0 - tw / 2.0, l.scroll_length() - th / 2.0, tw, th];
    canvas.sprite_uv(l.to_screen(), r, tex, uv(l.up), fade(WHITE, alpha), SpriteBlend::Additive);
}

/// `LegacyColumnBackground`'s light: on at once when pressed; on release
/// it fades out and squashes to nothing over 250 ms.
pub fn column_light(canvas: &mut Canvas<'_>, l: &Layout, k: usize, column: &LegacyColumn, assets: &Assets, presses: &[(f64, bool)], now: f64) {
    let Some(anim) = &column.stage_light else { return };
    let Some(tex) = assets.get(anim.frame(now)) else { return };
    let mut alpha = Track::new(0.0f32);
    let mut scale = Track::new(1.0f32);
    for &(t, down) in presses.iter().rev().take(4).rev() {
        if down {
            alpha.push(t, 0.0, 1.0, Easing::None);
            scale.push(t, 0.0, 1.0, Easing::None);
        } else {
            alpha.push(t, 250.0, 0.0, Easing::None);
            scale.push(t, 250.0, 0.0, Easing::None);
        }
    }
    let (a, sy) = (alpha.value(now), scale.value(now));
    if a <= 0.0 || sy <= 0.0 {
        return;
    }
    let (x, w) = l.columns[k];
    let bottom = l.height - column.light_position;
    let h = tex.height * sy;
    canvas.sprite(l.to_screen(), [x, bottom - h, w, h], tex, fade(opaque_if_clear(column.light_colour), a), SpriteBlend::Normal);
}

/// `LegacyStageBackground`: the stage sides stretched to the stage height,
/// each column's background and lines, and the hit target.
pub fn stage_background(
    canvas: &mut Canvas<'_>,
    l: &Layout,
    stage: &LegacyStage,
    assets: &Assets,
    draw_fill: bool,
    overrides: &[Option<[u8; 4]>],
) {
    let to_screen = l.to_screen();
    if let Some(tex) = stage.left_stage.and_then(|i| assets.get(i)) {
        canvas.sprite_uv(
            to_screen,
            [0.05 - tex.width, 0.0, tex.width, l.height],
            tex,
            uv(l.up),
            WHITE,
            SpriteBlend::Normal,
        );
    }
    if let Some(tex) = stage.right_stage.and_then(|i| assets.get(i)) {
        canvas.sprite_uv(
            to_screen,
            [l.width - 0.05, 0.0, tex.width, l.height],
            tex,
            uv(l.up),
            WHITE,
            SpriteBlend::Normal,
        );
    }
    let inset = l.scroll_length();
    let last = stage.columns.len().saturating_sub(1);
    for (k, c) in stage.columns.iter().enumerate() {
        let (x, w) = l.columns[k];
        if draw_fill {
            let fill = match overrides.get(k) {
                Some(Some(rgba)) => colour(*rgba),
                _ => doubled_alpha(c.background_colour),
            };
            canvas.rect(to_screen, [x, 0.0, w, l.height], fill, SpriteBlend::Normal);
        }
        let line = doubled_alpha(c.line_colour);
        if c.left_line_width > 0.0 {
            canvas.rect(to_screen, [x, 0.0, c.left_line_width * 0.74, inset], line, SpriteBlend::Normal);
        }
        if c.has_right_line {
            let lx = x + w + if k == last { -0.16 } else { 0.0 };
            canvas.rect(to_screen, [lx, 0.0, c.right_line_width * 0.74, inset], line, SpriteBlend::Normal);
        }
    }
    // LegacyHitTarget: the hint scaled 0.9 × 1.6025 tall and the 1-unit
    // line below its centre, in a container centred on the hit position
    // and sized to fit both.
    let hint = stage.hint.and_then(|i| assets.get(i));
    let hint_h = hint.map_or(0.0, |t| t.height * 0.9 * 1.6025);
    let container = hint_h.max(2.0);
    let top = inset - container / 2.0;
    if let Some(tex) = hint {
        canvas.sprite(to_screen, [0.0, top, l.width, hint_h], tex, WHITE, SpriteBlend::Normal);
    }
    if stage.show_judgement_line {
        canvas.rect(
            to_screen,
            [0.0, top + container / 2.0, l.width, 1.0],
            fade(opaque_if_clear(stage.judgement_line_colour), 0.9),
            SpriteBlend::Normal,
        );
    }
}

/// `LegacyKeyArea`: the down image while pressed and for 80 ms after.
pub fn key_area(canvas: &mut Canvas<'_>, l: &Layout, k: usize, column: &LegacyColumn, assets: &Assets, presses: &[(f64, bool)], now: f64) {
    let down = match presses.last() {
        Some(&(_, true)) => true,
        Some(&(t, false)) => now < t + EXPLOSION_FADE_IN,
        None => false,
    };
    let (x, w) = l.columns[k];
    let image = if down { column.key_down } else { column.key_up };
    if let Some(tex) = image.and_then(|i| assets.get(i)) {
        canvas.sprite(l.to_screen(), [x, l.height - tex.height, w, tex.height], tex, WHITE, SpriteBlend::Normal);
    }
}

/// `LegacyStageForeground`: `mania-stage-bottom` ×1.6 at the bottom centre.
pub fn stage_foreground(canvas: &mut Canvas<'_>, l: &Layout, stage: &LegacyStage, assets: &Assets, now: f64) {
    let Some(tex) = stage.bottom.as_ref().and_then(|a| assets.get(a.frame(now))) else { return };
    let (w, h) = (tex.width * 1.6, tex.height * 1.6);
    canvas.sprite_uv(l.to_screen(), [l.width / 2.0 - w / 2.0, l.height - h, w, h], tex, uv(l.up), WHITE, SpriteBlend::Normal);
}

/// `LegacyBarLine` in a one-unit `DrawableBarLine` whose bottom is at `y`.
pub fn bar_line(canvas: &mut Canvas<'_>, to_screen: Affine, width: f32, y: f32, stage: &LegacyStage, alpha: f32) {
    let c = colour(stage.bar_line_colour);
    canvas.rect(to_screen, [0.0, y - 1.0, width, stage.bar_line_height], fade(c, alpha), SpriteBlend::Normal);
}

/// `LegacyManiaJudgementPiece`'s centre y, stage-local, scrolling down
/// (`onDirectionChanged`), in the hit-position-padded judgement area of
/// height `area`.
pub fn judgement_y(stage: &LegacyStage, area: f32) -> f32 {
    let from_top = 480.0 * STABLE_MAGIC_SCALE_FACTOR - stage.judgement_hit_position;
    if stage.score_position > from_top / 2.0 {
        area + stage.score_position - from_top
    } else {
        stage.score_position
    }
}

/// How long a legacy judgement lives: 20 ms in, 160 ms held, 40 ms out.
pub const JUDGEMENT_LIFETIME: f64 = 220.0;

/// `LegacyManiaJudgementPiece` `since` ms after `result`: its animation
/// from the first frame, popping (hits) or tilting by a random ±5.73°
/// (misses), at the skin's score position.
pub fn judgement(canvas: &mut Canvas<'_>, l: &Layout, stage: &LegacyStage, anim: &Anim, assets: &Assets, result: &LazerResult, since: f64) {
    let Some(tex) = assets.get(anim.frame(since)) else { return };
    let mut alpha = Track::new(0.0f32);
    alpha.push(0.0, 20.0, 1.0, Easing::Out);
    alpha.push(180.0, 0.0, 1.0, Easing::None);
    alpha.then(40.0, 0.0, Easing::In);
    let a = alpha.value(since);
    if a <= 0.0 {
        return;
    }
    let mut scale = Track::new(1.0f32);
    let mut rotation = 0.0;
    if result.is_hit() {
        scale.push(0.0, 0.0, 0.8, Easing::None);
        scale.then(40.0, 1.0, Easing::None);
        scale.then(0.0, 0.85, Easing::None);
        scale.then(40.0, 0.7, Easing::None);
        scale.then_after(100.0, 40.0, 0.4, Easing::In);
    } else {
        scale.push(0.0, 0.0, 1.2, Easing::None);
        scale.then(100.0, 1.0, Easing::Out);
        let tilt = super::judgement::random(result.seed(1), -5.73, 5.73);
        rotation = crate::framework::easing::value_at(since, 0.0, f64::from(tilt), 0.0, 100.0, Easing::Out) as f32;
    }
    let s = scale.value(since);
    let centre = (l.width / 2.0, judgement_y(stage, l.scroll_length()));
    let piece = super::judgement::placed(l, centre, [0.0, 0.0], rotation, [s, s]);
    let r = [-tex.width / 2.0, -tex.height / 2.0, tex.width, tex.height];
    canvas.sprite(piece, r, tex, fade(WHITE, a), SpriteBlend::Normal);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_lights_fade_in_and_out() {
        assert_eq!(hold_light_alpha(&[(100.0, f64::INFINITY)], 140.0), 0.5);
        assert_eq!(hold_light_alpha(&[(100.0, 300.0)], 360.0), 0.5);
        assert_eq!(hold_light_alpha(&[(100.0, 300.0)], 420.0), 0.0);
    }

    #[test]
    fn missing_pieces_darken_over_60_ms() {
        assert_eq!(missing_dim(10.0, Some(20.0)), WHITE);
        assert_eq!(missing_dim(100.0, Some(20.0)), DARK_GRAY);
    }
}
