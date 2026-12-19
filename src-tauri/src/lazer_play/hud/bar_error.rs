//! Lazer source: osu.Game/Screens/Play/HUD/HitErrorMeters/BarHitErrorMeter.cs.

use serde_json::{Map, Value};

use crate::{
    framework::{easing::Easing, text::TextStyle},
    gpu::{SpriteBlend, quad::{Affine, Container}},
    lazer_play::{assets::{Assets, draw_osu_text, measure}, stage::{Canvas, darken}},
};

use super::{HudViewport, Placement, error_meter::{colour, offset}, legacy::{Frame, Roll}, triangles::ModernAssets};

pub(crate) const CHEVRON_RIGHT: char = '\u{f054}';
const BAR_HEIGHT: f32 = 200.0;
const LINE_WIDTH: f32 = 14.0;
const BAR_X: f32 = 2.0 + 8.0 + LINE_WIDTH / 2.0;
const CENTER_Y: f32 = 2.0 + BAR_HEIGHT / 2.0;

#[derive(Clone, Copy)]
struct Line {
    time: f64,
    pos: f32,
    grade: usize,
    quick_fade: Option<(f64, f32, f32)>,
}

impl Line {
    fn end(self) -> f64 {
        self.quick_fade.map_or(self.time + 5100.0, |(time, _, _)| time + 100.0)
    }

    fn at(self, time: f64) -> (f32, f32) {
        if let Some((started, width, alpha)) = self.quick_fade {
            return (width, alpha * (1.0 - (time - started) / 100.0).clamp(0.0, 1.0) as f32);
        }
        let elapsed = time - self.time;
        if elapsed < 100.0 {
            let amount = Easing::OutQuint.apply((elapsed / 100.0).clamp(0.0, 1.0)) as f32;
            (LINE_WIDTH * amount, 0.6 * amount)
        } else {
            let fade = ((elapsed - 100.0) / 5000.0).min(1.0);
            (LINE_WIDTH * (1.0 - Easing::InQuint.apply(fade)) as f32, 0.6 * (1.0 - fade) as f32)
        }
    }
}

fn history(frame: Frame<'_>, limit: f32) -> (Vec<Line>, Roll) {
    let mut lines: Vec<Line> = Vec::new();
    let mut average = 0.0;
    let mut arrow = Roll::constant(0.0);
    for event in frame.events {
        let Some((grade, delay)) = offset(&event.judgement, frame.judge) else { continue };
        if frame.judge.judgement_of_event(&event.judgement).is_none() {
            continue;
        }
        let time = f64::from(event.time);
        lines.retain(|line| line.end() > time);
        if lines.len() > 50 {
            if let Some(line) = lines.iter_mut().find(|line| line.end() > time + 110.0) {
                let (width, alpha) = line.at(time);
                line.quick_fade = Some((time, width, alpha));
            }
        }
        let pos = (delay / limit).clamp(-1.0, 1.0);
        lines.push(Line { time, pos, grade, quick_fade: None });
        average = average * 0.9 + f64::from(delay) * 0.1;
        arrow.replace(time, 800.0, (average / f64::from(limit)).clamp(-1.0, 1.0), Easing::OutQuint, false);
    }
    (lines, arrow)
}

fn ellipse(
    canvas: &mut Canvas<'_>, transform: Affine, rect: [f32; 4], tint: [f32; 4], blend: SpriteBlend,
) {
    if rect[2] <= 0.0 || rect[3] <= 0.0 {
        return;
    }
    let mut shape = Container::new(rect, transform);
    shape.corner_radius = rect[2].min(rect[3]) / 2.0;
    canvas.masked_rect(&shape, rect, tint, blend);
}

pub(super) fn draw(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, assets: &Assets,
    skin: &ModernAssets, frame: Frame<'_>, settings: Option<&Map<String, Value>>,
) {
    let setting = |name| settings.and_then(|values| values.get(name));
    let bar_visible = setting("ColourBarVisibility").and_then(Value::as_bool).unwrap_or(true);
    let average_visible = setting("ShowMovingAverage").and_then(Value::as_bool).unwrap_or(true);
    let thickness = setting("JudgementLineThickness").and_then(Value::as_f64).unwrap_or(4.0).clamp(1.0, 8.0) as f32;
    let marker = match setting("CentreMarkerStyle") {
        Some(value) if value.as_i64() == Some(0) || value.as_str() == Some("None") => None,
        Some(value) if value.as_i64() == Some(2) || value.as_str() == Some("Line") => Some(false),
        _ => Some(true),
    };
    let labels = setting("LabelStyle");
    let labels_visible = !labels.is_some_and(|value| value.as_i64() == Some(0) || value.as_str() == Some("None"));
    let labels_text = labels.is_some_and(|value| value.as_i64() == Some(2) || value.as_str() == Some("Text"));

    let size = [26.0, 204.0];
    let placement = placement.closest_anchor_origin(viewport.size, size);
    let place = viewport.to_screen.compose(&placement.transform(viewport.size, size));
    let elapsed = (frame.now - frame.play_start).max(0.0);
    let ease = |length: f64| Easing::OutQuint.apply((elapsed / length).min(1.0)) as f32;
    let half = BAR_HEIGHT * 0.5 * ease(800.0);
    let windows = frame.judge.hit_error_windows();
    let limit = windows[4].max(1.0);
    let (lines, arrow) = history(frame, limit);
    let scale = Easing::OutElasticHalf.apply((elapsed / 1000.0).min(1.0)) as f32;
    let centre = colour(0, ease(500.0));
    let marker_shape = |canvas: &mut Canvas<'_>, radius: [f32; 2], color| {
        let [w, h] = radius.map(|value| value * scale);
        let rect = [BAR_X - w / 2.0, CENTER_Y - h / 2.0, w, h];
        match marker {
            Some(true) => ellipse(canvas, place, rect, color, SpriteBlend::Normal),
            Some(false) => canvas.rect(place, rect, color, SpriteBlend::Normal),
            None => {}
        }
    };
    marker_shape(canvas, if marker == Some(true) { [8.0, 8.0] } else { [14.0, 8.0 / 3.0] }, centre);
    if bar_visible {
        let opacity = ease(500.0);
        for (grade, window) in windows.into_iter().enumerate().rev() {
            let size = half * window / limit;
            let c = colour(grade, opacity);
            if grade == 4 {
                let clear = colour(grade, 0.0);
                let cutoff = size * 0.8;
                canvas.rect(place, [BAR_X - 1.0, CENTER_Y - cutoff, 2.0, cutoff * 2.0], c, SpriteBlend::Normal);
                canvas.gradient(place, [BAR_X - 1.0, CENTER_Y - size, 2.0, size - cutoff], clear, c, SpriteBlend::Normal);
                canvas.gradient(place, [BAR_X - 1.0, CENTER_Y + cutoff, 2.0, size - cutoff], c, clear, SpriteBlend::Normal);
            } else {
                canvas.rect(place, [BAR_X - 1.0, CENTER_Y - size, 2.0, size * 2.0], c, SpriteBlend::Normal);
            }
        }
    }
    for line in lines {
        let (width, alpha) = line.at(frame.now);
        let y = CENTER_Y + line.pos * half;
        ellipse(canvas, place, [BAR_X - width / 2.0, y - thickness / 2.0, width, thickness], colour(line.grade, alpha), SpriteBlend::Additive);
    }
    marker_shape(canvas, if marker == Some(true) { [4.0, 4.0] } else { [12.5, 8.0 / 3.0 - 1.5] }, darken(centre, 0.3));

    if labels_visible {
        let alpha = (elapsed / 500.0).min(1.0) as f32;
        let vertical_scale = place.scale().1;
        for (i, texture) in [skin.hare, skin.tortoise].into_iter().enumerate() {
            let y = CENTER_Y + (2.0 * i as f32 - 1.0) * (half + 10.0);
            let (x, y) = place.apply(BAR_X, y);
            let upright = Affine::rect(x, y, vertical_scale, vertical_scale);
            if labels_text {
                if let Some(font) = &assets.torus_regular {
                    let label = ["Early", "Late"][i];
                    let style = TextStyle { size: 10.0, ..Default::default() };
                    let w = measure(font, label, style)[0];
                    let offset = Affine::rect(-w / 2.0, -6.0, 1.0, 1.0);
                    draw_osu_text(canvas, font, upright.compose(&offset), label, style, [1.0, 1.0, 1.0, alpha]);
                }
            } else if let Some(tex) = texture.and_then(|index| assets.get(index)) {
                let scale = (14.0 / tex.width).min(14.0 / tex.height);
                let (w, h) = (tex.width * scale, tex.height * scale);
                canvas.sprite(upright, [-w / 2.0, -h / 2.0, w, h], tex, [1.0, 1.0, 1.0, alpha], SpriteBlend::Normal);
            }
        }
    }
    if average_visible {
        let alpha = Easing::OutQuint.apply(((elapsed - 450.0) / 250.0).clamp(0.0, 1.0)) as f32;
        let pos = arrow.at(frame.now, Easing::OutQuint) as f32;
        if let Some(font) = &assets.awesome_solid {
            if let Some(glyph) = font.font.glyph(CHEVRON_RIGHT) {
                if let Some(tex) = font.pages.get(usize::from(glyph.page)).copied().flatten() {
                    let w = f32::from(glyph.width);
                    let h = f32::from(glyph.height);
                    let scale = (8.0 / w).min(8.0 / h);
                    let sizes = [w * scale * alpha, h * scale];
                    let uv = [
                        f32::from(glyph.x) / tex.width, f32::from(glyph.y) / tex.height,
                        (f32::from(glyph.x) + w) / tex.width, (f32::from(glyph.y) + h) / tex.height,
                    ];
                    canvas.sprite_uv(place, [10.0 - 4.0 * alpha - sizes[0] / 2.0, CENTER_Y + pos * BAR_HEIGHT / 2.0 - sizes[1] / 2.0, sizes[0], sizes[1]], tex, uv,
                        [1.0, 1.0, 1.0, alpha], SpriteBlend::Normal);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Line;

    #[test]
    fn judgement_width_and_alpha_follow_the_two_source_transforms() {
        let line = Line { time: 0.0, pos: 0.0, grade: 0, quick_fade: None };
        assert_eq!(line.at(0.0), (0.0, 0.0));
        assert_eq!(line.at(100.0), (14.0, 0.6));
        assert_eq!(line.at(2600.0), (14.0 * (1.0 - 1.0 / 32.0), 0.3));
        assert_eq!(line.at(5100.0), (0.0, 0.0));
    }
}
