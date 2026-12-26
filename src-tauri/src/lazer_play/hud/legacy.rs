//! Legacy mania HUD shared by the preview and native export.
//! lazer 源码: osu.Game/Skinning/LegacySpriteText.cs,
//! osu.Game/Screens/Play/HUD/{GameplayScoreCounter,GameplayAccuracyCounter}.cs,
//! osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyManiaComboCounter.cs.

use serde::{Deserialize, Serialize};

use super::{defaults::Measurements, HudEvent, HudViewport, Placement};
use crate::{
    framework::easing::{Easing, value_at},
    gpu::{SpriteBlend, quad::{Affine, Container, Quad, Shape}},
    lazer_play::{assets::{Assets, Tex}, stage::Canvas},
};

/// lazer 源码: LegacySpriteText.LegacyGlyphStore.getLookupName.
pub const GLYPHS: [&str; 15] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "comma", "dot", "percent", "x", "pp",
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Digits {
    pub glyphs: [Option<usize>; GLYPHS.len()],
    pub overlap: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LegacyHud {
    pub score: Digits,
    pub combo: Digits,
    pub combo_position: f32,
    pub combo_break_colour: [u8; 4],
    pub health: super::health::HealthAssets,
}

#[derive(Clone, Copy)]
pub struct Frame<'a> {
    /// HUDOverlay is under the gameplay clock (Player.cs).
    pub now: f64,
    pub play_start: f64,
    pub first_hit: f64,
    pub last_hit: f64,
    pub events: &'a [HudEvent],
    pub snapshot: Option<&'a crate::hub::HubSnapshot>,
    pub player: &'a str,
    pub judge: &'a crate::judge::ManiaJudge,
    pub score_mode: crate::hub::ScoreMode,
    pub rate: f32,
    pub health_rules: super::health::HealthRules,
    pub pp_available: bool,
    /// When the score completed (`ScoreProcessor.HasCompleted`), chart ms.
    pub completed: Option<f64>,
    /// The play clock against real ms since play started (the game clock
    /// `HUDOverlay`'s own visibility and failing layer run on).
    pub clock: crate::lazer_play::skip_overlay::PlayClock,
    /// NoFail is on (`ModNoFail.ApplyToHUD` binds `ShowHealthBar`).
    pub no_fail: bool,
    /// The play's breaks, for whether the local user is playing.
    pub breaks: &'a crate::lazer_play::beatmap::BreakTracker,
}

#[derive(Default)]
pub(crate) struct Line {
    pub(crate) glyphs: Vec<(Tex, f32)>,
    pub(crate) size: [f32; 2],
}

/// lazer 源码: LegacySpriteText.cs and osu.Framework/Text/TextBuilder.cs.
/// The legacy font reference is '5'. Punctuation keeps its own width.
impl Digits {
    pub(crate) fn layout(&self, text: &str, fixed: bool, assets: &Assets) -> Line {
        let texture = |slot: usize| self.glyphs[slot].and_then(|index| assets.get(index));
        let fixed_width = texture(5).map_or(0.0, |tex| tex.width);
        let mut line = Line::default();
        let mut advance = 0.0;
        for ch in text.chars() {
            let slot = match ch {
                '0'..='9' => ch as usize - '0' as usize,
                ',' => 10,
                '.' => 11,
                '%' => 12,
                'x' => 13,
                '\u{ebd9}' => 14,
                _ => continue,
            };
            let Some(tex) = texture(slot) else { continue };
            if !line.glyphs.is_empty() {
                advance -= self.overlap;
            }
            let cell = if fixed && slot <= 9 && fixed_width > 0.0 { fixed_width } else { tex.width };
            line.glyphs.push((tex, advance + (cell - tex.width) / 2.0));
            advance += cell;
            line.size[0] = line.size[0].max(advance);
            line.size[1] = line.size[1].max(tex.height);
        }
        line
    }
}

impl Line {
    pub(crate) fn draw(&self, canvas: &mut Canvas<'_>, transform: Affine, colour: [f32; 4], blend: SpriteBlend) {
        for &(tex, x) in &self.glyphs {
            canvas.sprite(transform, [x, 0.0, tex.width, tex.height], tex, colour, blend);
        }
    }
}

/// lazer 源码: osu.Game/Graphics/UserInterface/RollingCounter.cs and
/// osu.Framework/Utils/Interpolation.cs. A new target takes its starting
/// value from the interrupted transform evaluated at the event time.
#[derive(Clone, Copy)]
pub(super) struct Roll {
    from: f64,
    to: f64,
    start: f64,
    end: f64,
}

impl Roll {
    pub(super) fn constant(value: f64) -> Self {
        Self { from: value, to: value, start: f64::NEG_INFINITY, end: f64::NEG_INFINITY }
    }

    pub(super) fn between(time: f64, duration: f64, from: f64, to: f64) -> Self {
        Self { from, to, start: time, end: time + duration }
    }

    pub(super) fn at(self, time: f64, easing: Easing) -> f64 {
        if self.from == self.to { return self.to }
        value_at(time, self.from, self.to, self.start, self.end, easing)
    }

    pub(super) fn replace(&mut self, time: f64, duration: f64, destination: f64, easing: Easing, integer: bool) {
        if destination == self.to {
            return;
        }
        let current = self.at(time, easing);
        *self = Self {
            from: if integer { current.round_ties_even() } else { current },
            to: destination,
            start: time,
            end: time + duration,
        };
    }
}

#[derive(Clone, Copy)]
struct Combo {
    number: Roll,
    scale_y: Roll,
    alpha: Roll,
    pop: Option<(f64, i32)>,
}

impl Combo {
    fn new() -> Self {
        Self { number: Roll::constant(0.0), scale_y: Roll::constant(1.0), alpha: Roll::constant(0.0), pop: None }
    }

    /// lazer 源码: LegacyManiaComboCounter.cs, updateCount.
    fn update(&mut self, time: f64, count: i32) {
        let previous = self.number.to as i32;
        if count == previous {
            return;
        }
        let shown = self.number.at(time, Easing::None).round_ties_even() as i32;
        if count != 0 {
            self.pop = None;
            self.number = Roll::constant(f64::from(count));
            if previous + 1 == count {
                self.alpha = Roll { from: 1.0, to: 1.0, start: time, end: time + 120.0 };
                self.scale_y = Roll { from: 1.4, to: 1.0, start: time, end: time + 300.0 };
            } else {
                self.alpha = Roll::constant(1.0);
                self.scale_y = Roll::constant(1.0);
            }
        } else {
            let alpha = self.alpha.at(time, Easing::None);
            if shown > 0 {
                self.pop = Some((time, shown));
                self.alpha = Roll { from: alpha, to: 0.5, start: time, end: time + 300.0 };
            } else {
                self.alpha = Roll { from: alpha, to: 0.0, start: time, end: time + 100.0 };
            }
            self.number = Roll { from: f64::from(shown), to: 0.0, start: time, end: time + 20.0 * f64::from(shown) };
        }
    }

    fn displayed(self, time: f64) -> (i32, f32) {
        let count = self.number.at(time, Easing::None).round_ties_even();
        // The DisplayedCount setter sets the alpha immediately whenever
        // the integer drawn by the rolling transform changes.
        let alpha = if count != self.number.from {
            if count == 0.0 { 0.0 } else { 1.0 }
        } else {
            self.alpha.at(time, Easing::None)
        };
        (count as i32, alpha as f32)
    }
}

pub(super) struct Numbers {
    score: Line,
    accuracy: [Line; 3],
    combo: Line,
    combo_alpha: f32,
    combo_scale_y: f32,
    pop: Option<(Line, f32, f32)>,
}

impl LegacyHud {
    pub(super) fn numbers(&self, assets: &Assets, frame: Frame<'_>, classic_display: bool) -> Numbers {
        let mut score = Roll::constant(0.0);
        let mut accuracy = [Roll::constant(1.0), Roll::constant(1.0), Roll::constant(0.0)];
        let mut combo = Combo::new();
        for event in frame.events.iter().take_while(|event| f64::from(event.time) <= frame.now) {
            let time = f64::from(event.time);
            score.replace(time, 1000.0, event.values.score.round_ties_even(), Easing::Out, true);
            let [minimum, maximum] = event.accuracy_bounds;
            for (roll, target) in accuracy.iter_mut().zip([event.values.acc, maximum, minimum]) {
                roll.replace(time, 375.0, target, Easing::OutQuad, false);
            }
            combo.update(time, event.values.combo);
        }
        let digits = if classic_display { 8 } else { 6 };
        let score = score.at(frame.now, Easing::Out).round_ties_even() as i64;
        let accuracy = accuracy.map(|roll| {
            let value = roll.at(frame.now, Easing::OutQuad) * 100.0;
            self.score.layout(&format!("{value:.2}%"), true, assets)
        });
        let (count, alpha) = combo.displayed(frame.now);
        let pop = combo.pop.and_then(|(at, value)| {
            let elapsed = frame.now - at;
            (elapsed < 200.0).then(|| (
                self.combo.layout(&value.to_string(), false, assets),
                value_at(elapsed, 0.8, 0.0, 0.0, 200.0, Easing::None) as f32,
                value_at(elapsed, 1.0, 4.0, 0.0, 200.0, Easing::None) as f32,
            ))
        });
        Numbers {
            score: self.score.layout(&format!("{score:0digits$}"), true, assets),
            accuracy,
            combo: self.combo.layout(&count.to_string(), false, assets),
            combo_alpha: alpha,
            combo_scale_y: combo.scale_y.at(frame.now, Easing::Out) as f32,
            pop,
        }
    }
}

impl Numbers {
    /// The values read by LegacySkin's post-load layout callback.
    pub(super) fn measurements(&self, combo_position: f32) -> Measurements {
        Measurements {
            score_draw_size: Some(self.score.size.map(|value| value * 0.96)),
            accuracy_draw_size: Some(self.accuracy[0].size.map(|value| value * (0.6 * 0.96))),
            legacy_combo_y: combo_position,
        }
    }

    pub(super) fn draw_score(&self, canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement) {
        draw_counter(canvas, viewport, placement, &self.score, [10.0, 0.0]);
    }

    pub(super) fn draw_accuracy(&self, canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, mode: usize) {
        draw_counter(canvas, viewport, placement, &self.accuracy[mode], [17.0, 9.0]);
    }

    pub(super) fn draw_combo(&self, canvas: &mut Canvas<'_>, viewport: HudViewport, mut placement: Placement, up: bool, break_colour: [u8; 4]) {
        // LegacyManiaComboCounter.updateAnchor preserves centred anchors.
        if placement.anchor & 2 == 0 {
            placement.anchor = (placement.anchor & !(1 | 4)) | if up { 4 } else { 1 };
            placement.position[1] = placement.position[1].abs() * if up { -1.0 } else { 1.0 };
        }
        let transform = viewport.to_screen.compose(&placement.transform(viewport.size, self.combo.size));
        let centre = self.combo.size.map(|size| size / 2.0);
        if let Some((line, alpha, scale)) = &self.pop {
            let mut colour = break_colour.map(|channel| f32::from(channel) / 255.0);
            colour[3] *= *alpha;
            let ghost = transform.compose(&Affine::rect(
                centre[0] - line.size[0] / 2.0 * scale,
                centre[1] - line.size[1] / 2.0 * scale,
                *scale, *scale,
            ));
            line.draw(canvas, ghost, colour, SpriteBlend::Additive);
        }
        let height = self.combo_scale_y;
        let main = transform.compose(&Affine::rect(0.0, centre[1] * (1.0 - height), 1.0, height));
        self.combo.draw(canvas, main, [1.0, 1.0, 1.0, self.combo_alpha], SpriteBlend::Normal);
    }
}

/// lazer 源码: GameplayAccuracyCounter.cs, AccuracyDisplayMode.
pub(super) fn accuracy_display(settings: Option<&serde_json::Map<String, serde_json::Value>>) -> usize {
    let Some(value) = settings.and_then(|values| values.get("accuracy_display")) else { return 0 };
    match (value.as_u64(), value.as_str()) {
        (Some(1), _) | (_, Some("MaximumAchievable")) => 1,
        (Some(2), _) | (_, Some("MinimumAchievable")) => 2,
        _ => 0,
    }
}

/// lazer 源码: LegacyScoreCounter.cs, LegacyAccuracyCounter.cs and
/// osu.Framework/Graphics/Drawable.cs (OriginPosition includes margins).
fn draw_counter(canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, line: &Line, margin: [f32; 2]) {
    let origin = super::anchor_fraction(placement.origin);
    let offset = [margin[0] * (1.0 - 2.0 * origin[0]), margin[1] * (1.0 - 2.0 * origin[1])];
    let transform = viewport.to_screen
        .compose(&placement.transform(viewport.size, line.size))
        .compose(&Affine::rect(offset[0], offset[1], 1.0, 1.0));
    line.draw(canvas, transform, [1.0; 4], SpriteBlend::Normal);
}

/// lazer 源码: osu.Game/Skinning/LegacySongProgress.cs and
/// osu.Game/Screens/Play/HUD/SongProgress.cs.
pub(super) fn draw_progress(canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, frame: Frame<'_>) {
    let to_screen = viewport.to_screen.compose(&placement.transform(viewport.size, [33.0; 2]));
    let (progress, intro) = if frame.now < frame.first_hit {
        let length = frame.first_hit - frame.play_start;
        (if length > 0.0 { 1.0 - (frame.now - frame.play_start) / length } else { 0.0 }, true)
    } else {
        let length = frame.last_hit - frame.first_hit;
        (if length > 0.0 { (frame.now - frame.first_hit) / length } else { 0.0 }, false)
    };
    let side = 33.0 * 0.92;
    let offset = (33.0 - side) / 2.0;
    let fill_transform = if intro {
        Affine::rect(offset + side, offset, -side, side)
    } else {
        Affine::rect(offset, offset, side, side)
    };
    let colour: [u8; 4] = if intro { [199, 255, 47, 153] } else { [255, 255, 255, 153] };
    let colour = colour.map(|channel| f32::from(channel) / 255.0);
    let shape = Shape::CircularProgress {
        progress: progress.clamp(0.0, 1.0) as f32,
        inner_radius: 1.0,
        rounded_caps: false,
        texel_size: 1.5 / (side * to_screen.scale().0),
    };
    canvas.push(Quad { shape, ..Quad::new(canvas.white, to_screen.compose(&fill_transform)).colour(colour) });

    let mut rim = Container::new([0.0, 0.0, 33.0, 33.0], to_screen);
    rim.corner_radius = 16.5;
    rim.border_thickness = 2.0;
    rim.border_colour = [1.0; 4];
    canvas.masked_rect_always(&rim, rim.rect);
    let inner = to_screen.compose(&Affine::rect(14.5, 14.5, 1.0, 1.0));
    let mut centre = Container::new([0.0, 0.0, 4.0, 4.0], inner);
    centre.corner_radius = 2.0;
    canvas.masked_rect(&centre, centre.rect, [1.0; 4], SpriteBlend::Normal);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_roll_rounds_the_interrupted_value_and_starts_there() {
        let mut roll = Roll::constant(0.0);
        roll.replace(10.0, 1000.0, 17.0, Easing::Out, true);
        let before = roll.at(510.0, Easing::Out).round_ties_even();
        roll.replace(510.0, 1000.0, 42.0, Easing::Out, true);
        assert_eq!(roll.at(510.0, Easing::Out), before);
        assert_eq!(roll.at(1510.0, Easing::Out), 42.0);
    }

    #[test]
    fn combo_rolls_down_twenty_ms_per_digit_and_emits_pop() {
        let mut combo = Combo::new();
        combo.update(0.0, 1);
        combo.update(100.0, 2);
        combo.update(200.0, 0);
        assert_eq!(combo.pop, Some((200.0, 2)));
        assert_eq!(combo.displayed(220.0).0, 1);
        assert_eq!(combo.displayed(240.0), (0, 0.0));
        combo.update(241.0, 1);
        assert_eq!(combo.pop, None);
        assert_eq!(combo.displayed(241.0), (1, 1.0));
    }
}
