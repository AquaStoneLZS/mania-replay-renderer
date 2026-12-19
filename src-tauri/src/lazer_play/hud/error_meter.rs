//! lazer 源码: osu.Game/Screens/Play/HUD/HitErrorMeters/LegacyBarHitErrorMeter.cs
//! and osu.Game/Graphics/OsuColour.cs.

use super::{legacy::Frame, HudViewport, Placement};
use crate::{
    framework::easing::{Easing, value_at},
    gpu::{SpriteBlend, quad::{Affine, Quad, Shape}},
    judge::{EventInner, ManiaJudge},
    lazer_play::stage::Canvas,
};

const LEGACY_SCALE: f32 = 1.6;
const COLOURS: [[u8; 3]; 5] = [
    [153, 238, 255],
    [102, 204, 255],
    [179, 217, 68],
    [136, 179, 0],
    [255, 204, 34],
];

pub(super) fn colour(grade: usize, alpha: f32) -> [f32; 4] {
    let [r, g, b] = COLOURS[grade].map(|channel| f32::from(channel) / 255.0);
    [r, g, b, alpha]
}

pub(super) fn offset(event: &crate::judge::GameplayEvent, judge: &ManiaJudge) -> Option<(usize, f32)> {
    let grade = judge.judgement_of_event(event);
    let (delay, grade) = match event.inner {
        EventInner::Hit { delta, missed: false, .. } => (delta, grade?),
        EventInner::Hold { delta, missed: false, dropped_before: false, .. } => {
            (delta, grade.unwrap_or_else(|| judge.ms_to_judgement(delta)))
        }
        EventInner::Release { release_delta, missed: false, .. } => (release_delta, grade?),
        _ => return None,
    };
    (grade < COLOURS.len()).then_some((grade, delay))
}

fn arrow_at(now: f64, from: f32, to: f32, time: f64) -> f32 {
    value_at(now, f64::from(from), f64::from(to), time, time + 800.0, Easing::Out) as f32
}

pub(super) fn draw(canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, frame: Frame<'_>) {
    let windows = frame.judge.hit_error_windows();
    let limit = windows[4].max(1.0);
    let width = limit * LEGACY_SCALE;
    let [_, height] = placement.size([width, 12.0 * LEGACY_SCALE], [true, false]);
    let transform = viewport.to_screen.compose(&placement.transform(viewport.size, [width, height]));
    canvas.rect(transform, [0.0, 0.0, width, height], [0.0, 0.0, 0.0, 0.6], SpriteBlend::Normal);
    let bar_height = 3.0 * LEGACY_SCALE;
    for (grade, length) in windows.into_iter().enumerate().rev() {
        let bar_width = length * LEGACY_SCALE;
        canvas.rect(transform, [(width - bar_width) / 2.0, (height - bar_height) / 2.0, bar_width, bar_height],
            colour(grade, 1.0), SpriteBlend::Normal);
    }
    let centre = width / 2.0;
    let line_width = 1.5 * LEGACY_SCALE;
    let line_height = 12.0 * LEGACY_SCALE;
    canvas.rect(transform, [centre - line_width / 2.0, (height - line_height) / 2.0, line_width, line_height], [1.0; 4], SpriteBlend::Normal);

    let mut arrow = (0.0, 0.0, f64::NEG_INFINITY);
    let line_width = 3.0 / placement.scale[0].abs().max(0.001);
    for mark in frame.events.iter().take_while(|mark| f64::from(mark.time) <= frame.now) {
        let Some((grade, delay)) = offset(&mark.judgement, frame.judge) else { continue };
        let at = f64::from(mark.time);
        let relative = (delay * frame.rate / limit / 2.0).clamp(-0.5, 0.5);
        let from = arrow_at(at, arrow.0, arrow.1, arrow.2);
        arrow = (from, arrow.1 * 0.8 + relative * 0.2, at);
        let elapsed = frame.now - at;
        if elapsed >= 10_000.0 {
            continue;
        }
        let alpha = (0.4 * (1.0 - elapsed / 10_000.0)) as f32;
        let x = centre + relative * width;
        canvas.rect(transform, [x - line_width / 2.0, 0.0, line_width, height],
            colour(grade, alpha), SpriteBlend::Additive);
    }
    let [arrow_width, arrow_height] = [17.0 * 0.6, 8.0 * 0.6];
    let x = centre + arrow_at(frame.now, arrow.0, arrow.1, arrow.2) * width;
    let to_screen = transform.compose(&Affine::rect(x - arrow_width / 2.0, arrow_height, arrow_width, -arrow_height));
    let texel_size = 1.0 / to_screen.scale().0;
    // A full-side thickness covers the whole triangle with the existing
    // primitive. The arrow has no inner edge.
    canvas.push(Quad {
        shape: Shape::TriangleBorder { thickness: 1.0, texel_size },
        ..Quad::new(canvas.white, to_screen)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_retargets_from_its_displayed_value() {
        let midway = arrow_at(400.0, 0.0, 0.2, 0.0);
        assert_eq!(arrow_at(400.0, midway, -0.2, 400.0), midway);
        assert_eq!(arrow_at(1200.0, midway, -0.2, 400.0), -0.2);
    }
}
