//! Lazer source: osu.Game/Screens/Play/HUD/Argon*.cs,
//! osu.Game.Rulesets.Mania/Skinning/Argon/ArgonManiaComboCounter.cs,
//! and osu.Game/Screens/Play/ArgonKeyCounter*.cs.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    framework::{easing::Easing, text::TextStyle, transforms::mix},
    gpu::{SpriteBlend, quad::{Affine, Container, Quad}},
    lazer_play::{assets::{Assets, Font, Tex, draw_osu_text, measure}, stage::{Canvas, colour}},
};

use super::{HudViewport, Placement, defaults, legacy::{Frame, Roll}, triangles};

pub const DIGITS: [&str; 14] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "x", "dot", "percentage", "wireframes",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArgonAssets {
    pub numbers: [Option<usize>; DIGITS.len()],
}

const BLUE_0: [f32; 4] = [0.6, 221.0 / 255.0, 1.0, 1.0];

fn setting<'a>(settings: Option<&'a Map<String, Value>>, name: &str) -> Option<&'a Value> {
    settings.and_then(|settings| settings.get(name))
}

#[derive(Default)]
struct Line {
    glyphs: Vec<(Tex, f32)>,
    size: [f32; 2],
}

impl Line {
    /// Lazer source: ArgonCounterTextComponent.cs, ArgonCounterSpriteText.
    /// The texture store resolves the glyphs and the text spacing is -2.
    fn new(assets: &Assets, skin: &ArgonAssets, text: &str) -> Self {
        let mut line = Line::default();
        for character in text.chars() {
            let index = match character {
                '0'..='9' => character as usize - '0' as usize,
                'x' => 10,
                '.' => 11,
                '%' => 12,
                '#' => 13,
                _ => continue,
            };
            let Some(tex) = skin.numbers[index].and_then(|slot| assets.get(slot)) else { continue };
            let x = line.size[0] - if line.glyphs.is_empty() { 0.0 } else { 2.0 };
            line.glyphs.push((tex, x));
            line.size = [x + tex.width, line.size[1].max(tex.height)];
        }
        line
    }

    fn draw(&self, canvas: &mut Canvas<'_>, at: Affine, right: f32, tint: [f32; 4]) {
        for &(tex, x) in &self.glyphs {
            canvas.sprite(at, [right - self.size[0] + x, 0.0, tex.width, tex.height], tex, tint, SpriteBlend::Normal);
        }
    }
}

pub(super) struct Counter {
    foreground: Line,
    wireframe: Line,
    label: &'static str,
    label_width: f32,
}

impl Counter {
    const LABEL_STYLE: TextStyle<'static> = TextStyle {
        size: 12.0,
        spacing: 0.0,
        fixed_width: None,
    };
    const LABEL_X: f32 = 2.5;

    pub(super) fn new(
        assets: &Assets,
        skin: &ArgonAssets,
        text: &str,
        wire: &str,
        label: &'static str,
    ) -> Self {
        let label_width = match &assets.torus_bold {
            Some(font) if !label.is_empty() => {
                Self::LABEL_X + measure(font, label, Self::LABEL_STYLE)[0]
            }
            _ => 0.0,
        };
        Self {
            foreground: Line::new(assets, skin, text),
            wireframe: Line::new(assets, skin, wire),
            label,
            label_width,
        }
    }

    fn label_height(&self) -> f32 {
        if self.label.is_empty() {
            0.0
        } else {
            Self::LABEL_STYLE.size
        }
    }

    pub(super) fn size(&self) -> [f32; 2] {
        [
            self.foreground.size[0]
                .max(self.wireframe.size[0])
                .max(self.label_width),
            self.foreground.size[1].max(self.wireframe.size[1]) + self.label_height(),
        ]
    }

    fn draw(
        &self,
        canvas: &mut Canvas<'_>,
        assets: &Assets,
        position: Affine,
        opacity: f32,
        tint: [f32; 4],
    ) {
        let label = [
            BLUE_0[0] * tint[0],
            BLUE_0[1] * tint[1],
            BLUE_0[2] * tint[2],
            tint[3],
        ];
        self.draw_parts(
            canvas,
            assets,
            position,
            opacity,
            tint,
            label,
            self.size()[0],
        );
    }

    /// Lazer source: osu.Game/Skinning/Components/ArgonJudgementCounter.cs.
    /// NumberContainer uses TopLeft even when its label is wider than the digits.
    pub(super) fn draw_judgement(
        &self,
        canvas: &mut Canvas<'_>,
        assets: &Assets,
        position: Affine,
        opacity: f32,
        colour: [f32; 4],
    ) {
        let tint = if self.label.is_empty() {
            colour
        } else {
            [1.0; 4]
        };
        let right = self.foreground.size[0].max(self.wireframe.size[0]);
        self.draw_parts(canvas, assets, position, opacity, tint, colour, right);
    }

    fn draw_parts(
        &self,
        canvas: &mut Canvas<'_>,
        assets: &Assets,
        position: Affine,
        opacity: f32,
        tint: [f32; 4],
        colour: [f32; 4],
        right: f32,
    ) {
        if let Some(font) = &assets.torus_bold
            && !self.label.is_empty()
        {
            let label = position.compose(&Affine::rect(Self::LABEL_X, 0.0, 1.0, 1.0));
            draw_osu_text(canvas, font, label, self.label, Self::LABEL_STYLE, colour);
        }
        let numbers = position.compose(&Affine::rect(0.0, self.label_height(), 1.0, 1.0));
        self.wireframe.draw(
            canvas,
            numbers,
            right,
            [tint[0], tint[1], tint[2], tint[3] * opacity],
        );
        self.foreground.draw(canvas, numbers, right, tint);
    }
}

pub(super) struct Numbers {
    score: String,
    accuracy: [String; 3],
    combo: i64,
    combo_scale: f32,
    combo_colour: [f32; 4],
    minimum_digits: usize,
    pp: String,
}

impl Numbers {
    /// Lazer source: ArgonScoreCounter.cs, ArgonAccuracyCounter.cs and
    /// ArgonComboCounter.cs. Numeric roll and combo effects use gameplay time.
    pub(super) fn new(frame: Frame<'_>, classic: bool) -> Self {
        let mut score = Roll::constant(0.0);
        let mut accuracy = [Roll::constant(1.0), Roll::constant(1.0), Roll::constant(0.0)];
        let mut combo = Roll::constant(0.0);
        let mut combo_scale = Roll::constant(1.0);
        let mut previous_combo = 0;
        let mut miss_time = f64::NEG_INFINITY;
        for event in frame.events {
            let time = f64::from(event.time);
            score.replace(time, 250.0, event.values.score, Easing::Out, true);
            let [minimum, maximum] = event.accuracy_bounds;
            for (roll, value) in accuracy.iter_mut().zip([event.values.acc, maximum, minimum]) {
                roll.replace(time, 250.0, value, Easing::OutQuad, false);
            }
            let count = event.values.combo;
            if count != previous_combo {
                let increase = count > previous_combo;
                let miss = count == 0 && previous_combo > 1;
                let duration = if miss { 2000.0 } else { 500.0 };
                let current = combo_scale.at(time, Easing::OutQuint);
                let scale = (current * if increase { 1.1 } else { 0.8 }).clamp(0.6, 1.4);
                combo_scale = Roll::between(time, duration, scale, 1.0);
                combo.replace(time, 250.0, f64::from(count), Easing::OutQuad, true);
                if miss {
                    miss_time = time;
                }
                previous_combo = count;
            }
        }
        let whiten = Easing::OutQuint.apply(((frame.now - miss_time) / 2000.0).clamp(0.0, 1.0));
        Self {
            score: (score.at(frame.now, Easing::Out).round_ties_even() as i64).to_string(),
            accuracy: accuracy.map(|roll| super::leaderboard::accuracy_text(roll.at(frame.now, Easing::OutQuad))),
            combo: combo.at(frame.now, Easing::OutQuad).round_ties_even() as i64,
            combo_scale: combo_scale.at(frame.now, Easing::OutQuint) as f32,
            combo_colour: mix([1.0, 0.0, 0.0, 1.0], [1.0; 4], whiten as f32),
            minimum_digits: if classic { 8 } else { 6 },
            pp: super::performance::displayed(frame, 250.0, 1.0).0,
        }
    }

    pub(super) fn measurements(&self, assets: &Assets, skin: &ArgonAssets) -> defaults::Measurements {
        let (_, size) = self.accuracy(assets, skin, 0, true);
        defaults::Measurements { accuracy_draw_size: Some(size), ..Default::default() }
    }

    fn accuracy(&self, assets: &Assets, skin: &ArgonAssets, mode: usize, show_label: bool) -> ([Counter; 3], [f32; 2]) {
        let accuracy = self.accuracy[mode].trim_end_matches('%');
        let (whole, fraction) = accuracy.split_once('.').unwrap_or((accuracy, "00"));
        let label = if show_label { "ACCURACY" } else { "" };
        let digits = [
            Counter::new(assets, skin, whole, "###", label),
            Counter::new(assets, skin, &format!(".{fraction}"), ".##", ""),
            Counter::new(assets, skin, "%", "#", ""),
        ];
        let [a, b, c] = digits.each_ref().map(Counter::size);
        let margin = if show_label { 28.0 } else { 4.0 };
        (digits, [a[0] + b[0] / 2.0 + c[0], a[1].max(margin + b[1] / 2.0).max(c[1])])
    }

    pub(super) fn draw(
        &self, canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement,
        assets: &Assets, skin: &ArgonAssets, kind: &str, settings: Option<&Map<String, Value>>,
    ) {
        let wire = setting(settings, "WireframeOpacity").and_then(Value::as_f64).unwrap_or(0.25).clamp(0.0, 1.0) as f32;
        let default_label = settings.is_some() || !matches!(kind, defaults::ARGON_SCORE | defaults::ARGON_COMBO);
        let show_label = setting(settings, "ShowLabel").and_then(Value::as_bool).unwrap_or(default_label);
        let position = |size| viewport.to_screen.compose(&placement.closest_anchor_origin(viewport.size, size).transform(viewport.size, size));
        if kind == defaults::ARGON_ACCURACY {
            let mode = super::legacy::accuracy_display(settings);
            let (parts, size) = self.accuracy(assets, skin, mode, show_label);
            let at = position(size);
            let width = parts[0].size()[0];
            let small = Affine::rect(width, if show_label { 28.0 } else { 4.0 }, 0.5, 0.5);
            let percent = Affine::rect(width + parts[1].size()[0] / 2.0, if show_label { 12.0 } else { 0.0 }, 1.0, 1.0);
            for (part, transform) in parts.iter().zip([at, at.compose(&small), at.compose(&percent)]) {
                part.draw(canvas, assets, transform, wire, [1.0; 4]);
            }
            return;
        }
        let mut combo = self.combo.to_string();
        if kind == defaults::ARGON_GLOBAL_COMBO {
            combo.push('x');
        }
        let (text, label, count, scale, colour) = match kind {
            defaults::ARGON_SCORE => (self.score.as_str(), "SCORE", self.minimum_digits.max(self.score.len()), 1.0, [1.0; 4]),
            defaults::ARGON_PP => (self.pp.as_str(), "PP", self.pp.len().max(3), 1.0, [1.0; 4]),
            _ => (combo.as_str(), "COMBO", combo.len(), self.combo_scale, self.combo_colour),
        };
        let counter = Counter::new(assets, skin, text, &"#".repeat(count), if show_label { label } else { "" });
        let size = counter.size().map(|v| v * scale);
        let at = position(size).compose(&Affine::rect(0.0, 0.0, scale, scale));
        counter.draw(canvas, assets, at, wire, colour);
    }
}

/// Lazer source: ArgonWedgePiece.cs. The shear sign is applied in
/// osu.Framework/Graphics/DrawInfo.cs, ApplyTransform.
pub(super) fn draw_wedge(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement,
    settings: Option<&Map<String, Value>>,
) {
    let [w, h] = placement.size([400.0, 100.0], [false; 2]);
    let placement = placement.closest_anchor_origin(viewport.size, [w, h]);
    let inverted = setting(settings, "InvertShear").and_then(Value::as_bool).unwrap_or(false);
    let shear = Affine { c: if inverted { 0.8 } else { -0.8 }, ..Affine::IDENTITY };
    let at = viewport.to_screen.compose(&placement.transform(viewport.size, [w, h])).compose(&shear);
    let mut mask = Container::new([0.0, 0.0, w, h], at);
    mask.corner_radius = 10.0;
    let c = setting(settings, "AccentColour").and_then(super::hex_colour).unwrap_or_else(|| colour([102, 204, 255, 255]));
    let sprite = Quad::new(canvas.white, at.compose(&Affine::rect(0.0, 0.0, w, h)))
        .gradient_vertical([c[0], c[1], c[2], 0.0], [c[0], c[1], c[2], 0.25]).masked(mask.mask());
    canvas.push(sprite);
}

/// Lazer source: osu.Game/Graphics/UserInterface/SegmentedGraph.cs.
fn segments(input: &[u32], width: f32) -> Vec<(f32, f32)> {
    let Some(maximum) = input.iter().copied().max().filter(|&value| value > 0) else { return Vec::new() };
    let fraction = |index: usize| index as f32 / input.len() as f32;
    let mut result = Vec::new();
    for tier in 0..5 {
        let mut start = None;
        for (i, &value) in input.iter().enumerate() {
            let filled = (value as f32 / maximum as f32 * 5.0).floor() as u32 >= tier;
            if filled {
                start.get_or_insert(i);
            } else if let Some(begin) = start.take() {
                let segment = (fraction(begin), fraction(i));
                if (segment.1 - segment.0) * width > 1.0 {
                    result.push(segment);
                }
            }
        }
        if let Some(begin) = start {
            let fraction = fraction(begin);
            if (1.0 - fraction) * width > 1.0 {
                result.push((fraction, 1.0));
            }
        }
    }
    result
}

/// Lazer source: ArgonSongProgress.cs, ArgonSongProgressBar.cs,
/// ArgonSongProgressGraph.cs and SongProgressInfo.cs.
pub(super) fn draw_progress(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, font: Option<&Font>,
    frame: Frame<'_>, data: &triangles::PlayData, settings: Option<&Map<String, Value>>,
) {
    let flag = |name| setting(settings, name).and_then(Value::as_bool).unwrap_or(true);
    let mut width = placement.width.filter(|&w| w != 0.0).unwrap_or(1.0);
    if flag("UseRelativeSize") {
        width *= viewport.size[0];
    }
    let scale_y = viewport.to_screen.scale().1 * placement.scale[1].abs().max(1e-3);
    let label_height = 18.0 * (1.0 + (scale_y - 1.0) * 0.5) / scale_y;
    let size = [width, 20.0 + label_height];
    let placement = placement.closest_anchor_origin(viewport.size, size);
    let at = viewport.to_screen.compose(&placement.transform(viewport.size, size));
    let tint = setting(settings, "AccentColour").and_then(super::hex_colour).unwrap_or([1.0; 4]);
    let elapsed = (frame.now - frame.play_start).max(0.0);
    let visibility = Easing::OutQuint.apply((elapsed / 500.0).min(1.0)) as f32;
    let local_alpha = (elapsed / 200.0).min(1.0) as f32;
    let step = (1000.0 / 60.0) * f64::from(frame.rate);
    let time = [frame.play_start, frame.first_hit, frame.last_hit, frame.now];
    let length = triangles::progress_fill(time, step) as f32 * width;
    let bar = [0.0, size[1] - 10.0, width, 10.0];
    canvas.tinted([tint[0], tint[1], tint[2], tint[3] * visibility], |canvas| {
        let mut layer = Container::new(bar, at);
        layer.corner_radius = 5.0;
        canvas.masked_rect(&layer, bar, [0.2, 0.2, 0.2, 0.3 * local_alpha], SpriteBlend::Normal);
        if length > 0.0 {
            let mut filled = Container::new([bar[0], bar[1], length, bar[3]], at);
            filled.corner_radius = 5.0;
            // Equal audio/playfield clocks draw both rounded fills.
            for _ in 0..2 {
                canvas.masked_rect(&filled, filled.rect, [0.9, 0.9, 0.9, 1.0], SpriteBlend::Normal);
            }
        }
        if flag("ShowGraph") {
            for (start, end) in segments(&data.objects, width) {
                let rect = [start * width, bar[1], (end - start) * width, bar[3]];
                canvas.masked_rect(&layer, rect, [0.2, 0.2, 0.2, 0.1], SpriteBlend::Additive);
            }
        }
        if let Some(font) = font.filter(|_| flag("ShowTime")) {
            let style = TextStyle { size: 18.0, ..Default::default() };
            let labels = triangles::time_labels(time, step);
            let reserved = triangles::time_label_widths(font, style, time, step);
            let (sx, sy) = at.scale();
            let scale = 1.0 + (sy - 1.0) * 0.5;
            for (i, label) in labels.iter().enumerate() {
                let current_width = measure(font, label, style)[0];
                let x = if i == 0 {
                    (reserved[0] - current_width) * scale / sx / 2.0
                } else {
                    width - (reserved[1] + current_width) * scale / sx / 2.0
                };
                let local = Affine::rect(x, 0.0, scale / sx, scale / sy);
                draw_osu_text(canvas, font, at.compose(&local), label, style, [1.0; 4]);
            }
        }
    });
}

/// Lazer source: osu.Game/Screens/Play/ArgonKeyCounter.cs and
/// ArgonKeyCounterDisplay.cs. Input history is re-evaluated at chart time.
pub(super) fn draw_keys(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, font: Option<&Font>,
    frame: Frame<'_>, data: &triangles::PlayData, presses: &[Vec<(f64, bool)>],
) {
    const WIDTH: f32 = 52.5;
    const HEIGHT: f32 = 45.0;
    let span = WIDTH + 2.0;
    let size = [(span * presses.len() as f32 - 2.0).max(0.0), HEIGHT];
    let placement = placement.closest_anchor_origin(viewport.size, size);
    let at = viewport.to_screen.compose(&placement.transform(viewport.size, size));
    let visible = ((frame.now - frame.play_start) / 100.0).clamp(0.0, 1.0) as f32;
    for (column, events) in presses.iter().enumerate() {
        let mut y = Roll::constant(0.0);
        let mut alpha = Roll::constant(0.5);
        let mut label = Roll::constant(0.0);
        let mut pos_easing = Easing::OutQuart;
        let mut count = 0;
        for &(time, down) in events.iter().take_while(|(time, _)| *time <= frame.now) {
            if down {
                if data.counting(time, frame.completed) {
                    count += 1;
                }
                label = Roll::between(time, 10.0, label.at(time, pos_easing), 1.0);
                alpha = Roll::between(time, 10.0, alpha.at(time, pos_easing), 1.0);
                y = Roll::between(time + 10.0, 60.0, 0.0, 4.0);
                pos_easing = Easing::OutQuint;
            } else {
                label = Roll::between(time, 200.0, label.at(time, pos_easing), 0.0);
                alpha = Roll::between(time, 250.0, alpha.at(time, pos_easing), 0.5);
                y = Roll::between(time, 250.0, y.at(time, pos_easing), 0.0);
                pos_easing = Easing::OutQuart;
            }
        }
        let x = span * column as f32;
        let rect = [x, y.at(frame.now, pos_easing) as f32, WIDTH, 4.5];
        let mut indicator = Container::new(rect, at);
        indicator.corner_radius = 2.25;
        canvas.masked_rect(&indicator, rect, [1.0, 1.0, 1.0, alpha.at(frame.now, pos_easing) as f32 * visible], SpriteBlend::Normal);
        if let Some(font) = font {
            let c = mix(BLUE_0, [1.0; 4], label.at(frame.now, pos_easing) as f32);
            let text_colour = [c[0], c[1], c[2], visible];
            let (ax, ay) = at.apply(x, 8.5);
            let sy = at.scale().1;
            let upright = Affine::rect(ax, ay, sy, sy);
            let rotated = at.b.atan2(at.a).to_degrees().rem_euclid(180.0);
            let centre = rotated > 6.0 && rotated < 174.0;
            for (text, size, y, tint) in [
                (format!("B{}", column + 1), 15.0, 0.0, text_colour),
                (super::leaderboard::grouped(count), 21.0, HEIGHT - 8.5 - 21.0, [1.0, 1.0, 1.0, visible]),
            ] {
                let style = TextStyle { size, ..Default::default() };
                let offset = if centre { (WIDTH - measure(font, &text, style)[0]) / 2.0 } else { 0.0 };
                draw_osu_text(canvas, font, upright.compose(&Affine::rect(offset, y, 1.0, 1.0)), &text, style, tint);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::segments;

    #[test]
    fn segmented_graph_layers_each_qualifying_tier() {
        let result = segments(&[0, 1, 1, 2], 100.0);
        // Tier 0 spans all samples, tiers 1 and 2 span the last three,
        // and tiers 3 and 4 appear only for the maximum value.
        assert_eq!(result, [(0.0, 1.0), (0.25, 1.0), (0.25, 1.0), (0.75, 1.0), (0.75, 1.0)]);
    }
}
