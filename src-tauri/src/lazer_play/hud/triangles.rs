//! Lazer source: osu.Game/Screens/Play/HUD/{DefaultScoreCounter,
//! DefaultAccuracyCounter,DefaultComboCounter,DefaultKeyCounterDisplay,
//! DefaultKeyCounter,SongProgressInfo,DefaultSongProgress,
//! DefaultSongProgressBar,DefaultSongProgressGraph}.cs and
//! osu.Game/Screens/Play/SquareGraph.cs.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    framework::{easing::Easing, text::TextStyle, transforms::mix},
    gpu::{SpriteBlend, quad::{Affine, Container}},
    lazer_play::{assets::{Assets, Font, draw_osu_text, measure}, stage::{Canvas, colour}},
    osu::{Beatmap, ObjectKind},
};

use super::{HudViewport, Placement, defaults::Measurements, legacy::{self, Frame, Roll}};

pub(super) const BLUE_LIGHTER: [f32; 4] = [221.0 / 255.0, 1.0, 1.0, 1.0];
const GRAPH_SAMPLES: usize = 200;
const COLUMN: f32 = 6.0;
const GRAPH_HEIGHT: f32 = 6.0 * COLUMN;
const BAR_HEIGHT: f32 = 5.0;
const HANDLE_HEIGHT: f32 = 18.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModernAssets {
    pub key_up: Option<usize>,
    pub key_glow: Option<usize>,
    pub hare: Option<usize>,
    pub tortoise: Option<usize>,
}

pub(crate) struct PlayData {
    pub(super) objects: [u32; GRAPH_SAMPLES],
    breaks: crate::lazer_play::beatmap::BreakTracker,
}

impl PlayData {
    /// Lazer source: DefaultSongProgressGraph.cs and
    /// osu.Game/Beatmaps/IBeatmap.cs, CalculatePlayableBounds.
    pub(crate) fn new(chart: &Beatmap, breaks: crate::lazer_play::beatmap::BreakTracker) -> Self {
        let end_of = |object: &crate::osu::HitObject| match object.kind {
            ObjectKind::Hold { end_ms, .. } | ObjectKind::Spinner { end_ms, .. } => end_ms,
            _ => object.time_ms,
        };
        let mut objects = [0; GRAPH_SAMPLES];
        if let Some(first) = chart.hit_objects.first() {
            let last = chart.hit_objects.iter().map(end_of).max().unwrap_or(first.time_ms);
            let interval = (f64::from(last) - f64::from(first.time_ms) + 1.0) / GRAPH_SAMPLES as f64;
            let bin = |time| ((f64::from(time) - f64::from(first.time_ms)) / interval) as usize;
            for note in &chart.hit_objects {
                for count in &mut objects[bin(note.time_ms)..=bin(end_of(note).max(note.time_ms)).min(GRAPH_SAMPLES - 1)] {
                    *count += 1;
                }
            }
        }
        Self { objects, breaks }
    }

    /// Lazer source: osu.Game/Screens/Play/Player.cs, `onBreakTimeChanged`:
    /// input counts only outside break time (`BreakTracker.IsBreakTime`).
    pub(super) fn counting(&self, time: f64, completed: Option<f64>) -> bool {
        !self.breaks.is_break_time(time, completed)
    }
}

pub(super) struct Numbers {
    score: String,
    initial_score: String,
    accuracy: [String; 3],
    combo: String,
}

const SCORE: TextStyle<'static> = TextStyle { size: 40.0, spacing: 0.0, fixed_width: Some(&['.', ',', ':', ' ']) };
const ACCURACY: TextStyle<'static> = TextStyle { size: 20.0, spacing: 0.0, fixed_width: Some(&['.', ',', ':', ' ']) };
const COMBO: TextStyle<'static> = TextStyle { size: 20.0, spacing: 0.0, fixed_width: None };

impl Numbers {
    /// Lazer source: ScoreCounter.cs and PercentageCounter.cs from
    /// osu.Game/Graphics/UserInterface, and ComboCounter.cs. These
    /// counters inherit the gameplay clock.
    pub(super) fn new(frame: Frame<'_>, classic: bool) -> Self {
        let mut score = Roll::constant(0.0);
        let mut accuracy = [Roll::constant(1.0), Roll::constant(1.0), Roll::constant(0.0)];
        let mut combo = 0;
        for event in frame.events {
            let time = f64::from(event.time);
            score.replace(time, 1_000.0, event.values.score, Easing::Out, true);
            let [minimum, maximum] = event.accuracy_bounds;
            for (roll, target) in accuracy.iter_mut().zip([event.values.acc, maximum, minimum]) {
                roll.replace(time, 375.0, target, Easing::OutQuad, false);
            }
            combo = event.values.combo;
        }
        let digits = if classic { 8 } else { 6 };
        Self {
            score: format!("{:0digits$}", score.at(frame.now, Easing::Out).round_ties_even() as i64),
            initial_score: "0".repeat(digits),
            accuracy: accuracy.map(|roll| super::leaderboard::accuracy_text(roll.at(frame.now, Easing::OutQuad))),
            combo: format!("{combo}x"),
        }
    }

    pub(super) fn measurements(&self, font: &Font) -> Measurements {
        Measurements {
            score_draw_size: Some(measure(font, &self.initial_score, SCORE)),
            ..Default::default()
        }
    }

    pub(super) fn draw(
        &self, canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement,
        font: &Font, kind: &str, settings: Option<&Map<String, Value>>,
    ) {
        let (text, style) = match kind {
            super::defaults::DEFAULT_SCORE => (&self.score, SCORE),
            super::defaults::DEFAULT_ACCURACY => (&self.accuracy[legacy::accuracy_display(settings)], ACCURACY),
            _ => (&self.combo, COMBO),
        };
        let tint = settings.and_then(|settings| settings.get("Colour")).and_then(super::hex_colour).unwrap_or(BLUE_LIGHTER);
        let size = measure(font, text, style);
        let placement = placement.closest_anchor_origin(viewport.size, size);
        let position = viewport.to_screen.compose(&placement.transform(viewport.size, size));
        draw_osu_text(canvas, font, position, text, style, tint);
    }
}

/// Lazer source: SquareGraph.RecreateGraph and recalculateValues. The
/// single-precision sampling loop is preserved, including its end condition.
pub(super) fn graph_values(values: &[u32; GRAPH_SAMPLES], columns: usize) -> Vec<f32> {
    let maximum = values.iter().copied().max().unwrap_or(0) as f32;
    if maximum == 0.0 || columns == 0 {
        return vec![0.0; columns];
    }
    let step = values.len() as f32 / columns as f32;
    let mut position = 0.0;
    let mut result = Vec::with_capacity(columns);
    while position < values.len() as f32 {
        result.push(values[position as usize] as f32 / maximum);
        position += step;
    }
    result.resize(columns, 0.0);
    result
}

/// Lazer source: DefaultSongProgressBar.Update. The fixed clock
/// reconstructs the repeated lerp over the zero / ramp / full intervals.
pub(super) fn progress_fill([start, first, last, now]: [f64; 4], step: f64) -> f64 {
    let remaining = 1.0 - (step / 40.0).min(1.0);
    let updates = ((now - start) / step).floor().max(0.0);
    let length = last - first;
    if length <= 0.0 {
        return 1.0 - remaining.powf(updates);
    }
    let zero_steps = updates.min(((first - start) / step).floor().max(0.0));
    let mut fill = 0.0;
    let ramp_steps = updates.min(((last - start) / step).floor().max(0.0));
    if ramp_steps > zero_steps {
        let target = |index| (start + index * step - first) / length;
        let power = remaining.powf(ramp_steps - zero_steps);
        let lag = step / length * remaining * (1.0 - power) / (1.0 - remaining);
        fill = target(ramp_steps) + (fill - target(zero_steps)) * power - lag;
    }
    let full_steps = (updates - ramp_steps).max(0.0);
    1.0 + (fill - 1.0) * remaining.powf(full_steps)
}

fn time_text(milliseconds: f64) -> String {
    let seconds = (milliseconds.abs() / 1_000.0).floor() as u64;
    let sign = if milliseconds < 0.0 { "-" } else { "" };
    format!("{sign}{}:{:02}", seconds / 60, seconds % 60)
}

/// Lazer source: SongProgressInfo.cs. The remaining-time text is also
/// latched when the elapsed second changes.
pub(super) fn time_labels([start, first, last, now]: [f64; 4], step: f64) -> [String; 2] {
    let current_tick = start + ((now - start) / step).floor() * step;
    let final_tick = start + (((last - start) / step).ceil() - 1.0) * step;
    let time = current_tick.min(final_tick);
    let second = ((time - first) / 1_000.0).floor();
    let first_in_second = first + second * 1_000.0;
    let updated_at = start + ((first_in_second - start) / step).ceil().max(0.0) * step;
    [time_text(second * 1_000.0), time_text((last - updated_at).max(0.0))]
}

pub(super) fn draw_progress(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement,
    font: Option<&Font>, frame: Frame<'_>, data: &PlayData, settings: Option<&Map<String, Value>>,
) {
    let setting = |key, default| settings.and_then(|settings| settings.get(key)).and_then(Value::as_bool).unwrap_or(default);
    let show_graph = setting("ShowGraph", true);
    let show_time = setting("ShowTime", true);
    let relative = setting("UseRelativeSize", true);
    let tint = settings.and_then(|settings| settings.get("AccentColour")).and_then(super::hex_colour).unwrap_or([1.0; 4]);
    let width = if relative { placement.width.unwrap_or(1.0) * viewport.size[0] } else { placement.width.unwrap_or(1.0) };
    let graph_height = if show_graph { GRAPH_HEIGHT } else { 0.0 };
    let scale = viewport.to_screen.scale().1 * placement.scale[1].abs().max(1e-3);
    let info_height = 16.0 * (1.0 + (scale - 1.0) * 0.5) / scale;
    let size = [width, BAR_HEIGHT + GRAPH_HEIGHT + HANDLE_HEIGHT + info_height];
    let placement = placement.closest_anchor_origin(viewport.size, size);
    let transform = viewport.to_screen.compose(&placement.transform(viewport.size, size));
    let bottom = size[1];
    let elapsed = (frame.now - frame.play_start).max(0.0);
    let alpha = Easing::OutQuint.apply((elapsed / 500.0).min(1.0)) as f32;
    let real_length = (frame.last_hit - frame.first_hit).max(1.0);
    let progress = ((frame.now - frame.first_hit) / real_length).clamp(0.0, 1.0);
    canvas.tinted([tint[0], tint[1], tint[2], tint[3] * alpha], |canvas| {
        if show_graph {
            let columns = (width / COLUMN).ceil().max(0.0) as usize;
            let active = (columns as f64 * progress) as usize;
            let graph_alpha = Easing::OutQuint.apply(((elapsed - 500.0) / 500.0).clamp(0.0, 1.0)) as f32;
            for (i, value) in graph_values(&data.objects, columns).into_iter().enumerate() {
                let rows = (value * 6.0) as usize;
                let filled = if i <= active { BLUE_LIGHTER } else { [1.0, 1.0, 1.0, 140.0 / 255.0] };
                for row in 0..6 {
                    let mut tint = if row < rows { filled } else { [1.0, 1.0, 1.0, 20.0 / 255.0] };
                    tint[3] *= graph_alpha;
                    canvas.rect(transform, [i as f32 * COLUMN, bottom - BAR_HEIGHT - (row + 1) as f32 * COLUMN + 2.0, 4.0, 4.0], tint, SpriteBlend::Normal);
                }
            }
        }
        let step = (1_000.0 / 60.0) * f64::from(frame.rate);
        let fill = progress_fill([frame.play_start, frame.first_hit, frame.last_hit, frame.now], step) as f32;
        let remaining = 1.0 - (step / 40.0).min(1.0);
        let updates = (elapsed / step).floor();
        let x = fill * width + 2.0 * remaining.powf(updates) as f32;
        canvas.rect(transform, [0.0, bottom - BAR_HEIGHT, width, BAR_HEIGHT], [0.0, 0.0, 0.0, 0.5], SpriteBlend::Normal);
        canvas.rect(transform, [0.0, bottom - BAR_HEIGHT, x, BAR_HEIGHT], BLUE_LIGHTER, SpriteBlend::Normal);
        let handle_alpha = (elapsed / 200.0).min(1.0) as f32;
        let handle_y = bottom - BAR_HEIGHT - graph_height;
        let white = [1.0, 1.0, 1.0, handle_alpha];
        canvas.rect(transform, [x, handle_y, 2.0, BAR_HEIGHT + graph_height], white, SpriteBlend::Normal);
        let mut handle = Container::new([x - 4.0, handle_y - HANDLE_HEIGHT, 10.0, HANDLE_HEIGHT], transform);
        handle.corner_radius = 5.0;
        canvas.masked_rect(&handle, handle.rect, white, SpriteBlend::Normal);

        if let Some(font) = font.filter(|_| show_time) {
            let style = TextStyle { size: 16.0, ..Default::default() };
            let (sx, sy) = transform.scale();
            let unit = 1.0 + (sy - 1.0) * 0.5;
            let local = [unit / sx, unit / sy];
            let [current, left] = time_labels([frame.play_start, frame.first_hit, frame.last_hit, frame.now], step);
            let labels = [current, format!("{}%", (progress * 100.0) as u32), left];
            let reserved = time_label_widths(font, style, [frame.play_start, frame.first_hit, frame.last_hit, frame.now], step);
            for (i, text) in labels.iter().enumerate() {
                let text_width = measure(font, text, style)[0] * local[0];
                let x = match i {
                    0 => (reserved[0] * local[0] - text_width) / 2.0,
                    1 => (width - text_width) / 2.0,
                    _ => width - (reserved[1] * local[0] + text_width) / 2.0,
                };
                let y = handle_y - HANDLE_HEIGHT - 16.0 * local[1];
                draw_osu_text(canvas, font, transform.compose(&Affine::rect(x, y, local[0], local[1])), text, style, BLUE_LIGHTER);
            }
        }
    });
}

/// Lazer source: osu.Game/Graphics/Sprites/SizePreservingSpriteText.cs.
/// Width grows to the widest earlier label on the same time line.
pub(super) fn time_label_widths(
    font: &Font, style: TextStyle<'_>, [start, first, last, now]: [f64; 4], step: f64,
) -> [f32; 2] {
    let mut greatest = [0.0_f32; 2];
    let last_visible = now.min(last);
    let from = ((start - first) / 1000.0).floor() as i64;
    let to = ((last_visible - first) / 1000.0).floor() as i64;
    for second in from..=to {
        let boundary = first + second as f64 * 1000.0;
        let tick = start + ((boundary - start) / step).ceil().max(0.0) * step;
        if tick > now || tick >= last {
            break;
        }
        let a = time_text(second as f64 * 1000.0);
        let b = time_text(last - tick);
        greatest[0] = greatest[0].max(measure(font, &a, style)[0]);
        greatest[1] = greatest[1].max(measure(font, &b, style)[0]);
    }
    greatest
}

/// Lazer source: DefaultKeyCounterDisplay.cs and DefaultKeyCounter.cs.
/// Input events, fades, and counts all run on the gameplay clock.
pub(super) fn draw_keys(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, assets: &Assets,
    skin: &ModernAssets, frame: Frame<'_>, data: &PlayData, presses: &[Vec<(f64, bool)>],
) {
    let Some(up) = skin.key_up.and_then(|id| assets.get(id)) else { return };
    let glow = skin.key_glow.and_then(|id| assets.get(id));
    let size = [up.width * presses.len() as f32, up.height];
    let placement = placement.closest_anchor_origin(viewport.size, size);
    let transform = viewport.to_screen.compose(&placement.transform(viewport.size, size));
    let visible = ((frame.now - frame.play_start) / 100.0).clamp(0.0, 1.0) as f32;
    for (column, events) in presses.iter().enumerate() {
        let mut alpha = Roll::constant(0.0);
        let mut tint = Roll::constant(0.0);
        let mut count = 0;
        for &(time, down) in events.iter().take_while(|(time, _)| *time <= frame.now) {
            if down && data.counting(time, frame.completed) {
                count += 1;
            }
            let current = alpha.at(time, Easing::OutQuint);
            let (next, duration) = if down { (1.0, 80.0 * (1.0 - current)) } else { (0.0, 640.0 * current) };
            alpha.replace(time, duration, next, Easing::OutQuint, false);
            tint.replace(time, duration, next, Easing::OutQuint, false);
        }
        let x = column as f32 * up.width;
        canvas.sprite(transform, [x, 0.0, up.width, up.height], up, [1.0, 1.0, 1.0, visible], SpriteBlend::Normal);
        if let Some(glow) = glow {
            let opacity = alpha.at(frame.now, Easing::OutQuint) as f32 * visible;
            canvas.sprite(transform, [x + (up.width - glow.width) / 2.0, (up.height - glow.height) / 2.0, glow.width, glow.height], glow, [1.0, 1.0, 1.0, opacity], SpriteBlend::Normal);
        }
        if let (Some(name_font), Some(count_font)) = (&assets.venera_bold, &assets.torus_regular) {
            let colour = mix([1.0; 4], colour([169, 169, 169, 255]), tint.at(frame.now, Easing::OutQuint) as f32);
            let tint = [colour[0], colour[1], colour[2], visible];
            let labels = [(format!("B{}", column + 1), name_font, 12.0, 0.25), (super::leaderboard::grouped(count), count_font, 16.0, 0.75)];
            for (label, font, font_size, y) in labels {
                let style = TextStyle { size: font_size, ..Default::default() };
                let width = measure(font, &label, style)[0];
                let text = Affine::rect(x + (up.width - width) / 2.0, up.height * y - font_size / 2.0, 1.0, 1.0);
                draw_osu_text(canvas, font, transform.compose(&text), &label, style, tint);
            }
        }
    }
}

/// Lazer source: osu.Game/Skinning/Triangles/TrianglesPerformancePointsCounter.cs.
pub(super) fn draw_pp(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, font: &Font, frame: Frame<'_>,
) {
    let (count, alpha) = super::performance::displayed(frame, 500.0, 0.3);
    let count_style = TextStyle { size: 16.0, fixed_width: Some(&['.', ',', ':', ' ']), ..Default::default() };
    let unit_style = TextStyle { size: 8.0, ..Default::default() };
    let count_width = measure(font, &count, count_style)[0];
    let unit_width = measure(font, "pp", unit_style)[0];
    let size = [count_width + 2.0 + unit_width, 16.0];
    let placement = placement.closest_anchor_origin(viewport.size, size);
    let transform = viewport.to_screen.compose(&placement.transform(viewport.size, size));
    let tint = [BLUE_LIGHTER[0], BLUE_LIGHTER[1], BLUE_LIGHTER[2], alpha];
    draw_osu_text(canvas, font, transform, &count, count_style, tint);
    draw_osu_text(canvas, font, transform.compose(&Affine::rect(count_width + 2.0, 6.5, 1.0, 1.0)), "pp", unit_style, tint);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_takes_the_start_of_each_discrete_interval() {
        let mut input = [0; GRAPH_SAMPLES];
        input[0] = 2;
        input[49] = 5;
        input[50] = 3;
        input[100] = 1;
        assert_eq!(graph_values(&input, 4), [0.4, 0.6, 0.2, 0.0]);
    }

    #[test]
    fn intro_time_uses_the_same_sign_and_seconds_as_progress_info() {
        assert_eq!(time_text(-61_000.0), "-1:01");
        assert_eq!(time_text(59_999.0), "0:59");
    }

    #[test]
    fn both_time_labels_hold_until_elapsed_seconds_change() {
        assert_eq!(time_labels([0.0, 20.0, 12_700.0, 1_800.0], 20.0), ["0:01", "0:11"]);
        assert_eq!(time_labels([0.0, 20.0, 12_700.0, 2_020.0], 20.0), ["0:02", "0:10"]);
    }

    #[test]
    fn progress_fill_matches_repeated_frame_updates() {
        let step = 20.0;
        let (first, last) = (63.0, 257.0);
        let mut expected = 0.0;
        // AudioProgress is a clamped ramp. At 20ms the source's
        // Time.Elapsed / 40 lerp leaves one half of the distance.
        for i in 0..20 {
            let now = f64::from(i) * step;
            if i > 0 {
                let target = ((now - first) / (last - first)).clamp(0.0, 1.0);
                expected += (target - expected) / 2.0;
            }
            assert!((progress_fill([0.0, first, last, now], step) - expected).abs() < 1e-12);
        }
    }
}
