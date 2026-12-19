//! lazer 源码: osu.Game/Skinning/LegacyHealthDisplay.cs,
//! osu.Game/Screens/Play/HUD/HealthDisplay.cs,
//! osu.Game.Rulesets.Mania/Scoring/ManiaHealthProcessor.cs and
//! osu.Game/Rulesets/Scoring/LegacyDrainingHealthProcessor.cs.

use serde::{Deserialize, Serialize};

use super::{legacy::{Frame, LegacyHud}, HudViewport, Placement};
use crate::{
    framework::easing::{Easing, value_at},
    gpu::{SpriteBlend, quad::{Container, EdgeEffect, EdgeEffectKind}},
    hub::ScoreMode,
    judge::{EventInner, ManiaJudge},
    lazer_play::{assets::{Assets, Tex}, spec::Anim, stage::Canvas},
    osu::{Beatmap, ObjectKind},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HealthAssets {
    pub background: Option<usize>,
    pub fill: Option<Anim>,
    pub marker: Option<usize>,
    pub old_markers: [Option<usize>; 3],
}

#[derive(Clone, Copy)]
pub struct HealthRules {
    drain: f64,
    multiplier: f64,
}

fn difficulty(value: f64, [easy, medium, hard]: [f64; 3]) -> f64 {
    if value <= 5.0 {
        easy + (medium - easy) * value / 5.0
    } else {
        medium + (hard - medium) * (value - 5.0) / 5.0
    }
}

/// lazer 源码: LegacyDrainingHealthProcessor.ComputeDrainRate.
/// Mania keeps the recovery multiplier and discards the simulated drain.
impl HealthRules {
    /// `breaks`: `Beatmap.Breaks` in its sorted order.
    pub(crate) fn new(chart: &Beatmap, breaks: &[crate::lazer_play::beatmap::BreakPeriod], drain: f64) -> Self {
        if chart.hit_objects.is_empty() {
            return Self { drain, multiplier: 1.0 };
        }
        let breaks: Vec<f64> = breaks.iter().map(|b| b.end).collect();
        let floor = difficulty(drain, [0.975, 0.8, 0.3]);
        let end_target = difficulty(drain, [0.99, 0.9, 0.4]);
        let recovery = difficulty(drain, [0.04, 0.02, 0.0]);
        let mut drop = 0.00025;
        let mut multiplier = 1.0f64;
        loop {
            let mut hp = 1.0f64;
            let mut uncapped = 1.0f64;
            let mut last = f64::from(chart.hit_objects[0].time_ms);
            let mut current_break = 0;
            let mut failed = false;
            let gain = multiplier * (0.0055 - drain * 0.0005);
            for object in &chart.hit_objects {
                let start = f64::from(object.time_ms);
                while breaks.get(current_break).is_some_and(|&end| end <= start) {
                    current_break += 1;
                    last = start;
                }
                hp = (hp - drop * (start - last)).max(0.0);
                uncapped = (uncapped - drop * (start - last)).max(0.0);
                if hp <= floor {
                    drop *= 0.96;
                    failed = true;
                    break;
                }
                let (end, perfects) = match object.kind {
                    ObjectKind::Hold { end_ms, .. } => (f64::from(end_ms), 2),
                    _ => (start, 1),
                };
                last = end;
                let reduction = drop * (end - start);
                let overkill = (reduction - hp).max(0.0);
                hp = (hp - reduction).max(0.0);
                uncapped = (uncapped - reduction).max(0.0);
                for _ in 0..perfects {
                    hp = (hp + gain).clamp(0.0, 1.0);
                    uncapped += gain;
                }
                if overkill > 0.0 && hp - overkill <= floor {
                    drop *= 0.96;
                    failed = true;
                    break;
                }
            }
            if failed { continue }
            if hp < end_target {
                drop *= 0.94;
                multiplier *= 1.01;
            } else if (uncapped - 1.0) / (chart.hit_objects.len() as f64) < recovery {
                drop *= 0.96;
                multiplier *= 1.01;
            } else {
                break;
            }
            if !multiplier.is_finite() {
                multiplier = 1.0;
                break;
            }
        }
        Self { drain, multiplier }
    }

    fn apply(self, hp: f64, grade: usize, hold_endpoint: bool) -> f64 {
        let dr = self.drain;
        let increase = match grade {
            0 => self.multiplier * (0.0055 - dr * 0.0005),
            1 => self.multiplier * (0.005 - dr * 0.0005),
            2 => self.multiplier * (0.004 - dr * 0.0004),
            3 => 0.0,
            4 => -(dr + 1.0) * 0.0016,
            _ => -(dr + 1.0) * if hold_endpoint { 0.00375 } else { 0.0075 },
        };
        (hp + increase).clamp(0.0, 1.0)
    }
}

struct Sample {
    hp: f64,
    fill: f64,
    bulged_at: f64,
    flashed_at: f64,
    startup_end: f64,
}

/// LegacyHealthDisplay.Update at a fixed 60 Hz chart-clock cadence.
/// The product of identical OutQuint updates is evaluated directly so
/// seeking and different frame request orders have the same result.
fn advance_fill(fill: f64, hp: f64, elapsed: f64) -> f64 {
    const STEP: f64 = 1_000.0 / 60.0;
    let elapsed = elapsed.max(0.0);
    let whole = (elapsed / STEP).floor();
    let partial = elapsed - whole * STEP;
    let remaining = (1.0 - STEP / 200.0).powf(5.0 * whole)
        * (1.0 - partial / 200.0).powi(5);
    hp + (fill - hp) * remaining
}

fn sample(frame: Frame<'_>) -> Sample {
    let mut result = Sample {
        hp: 0.0, fill: 0.0, bulged_at: f64::NEG_INFINITY, flashed_at: f64::NEG_INFINITY,
        startup_end: frame.play_start + 3000.0,
    };
    let mut last = frame.play_start;
    let mut startup = true;
    let start = frame.play_start;
    let mut player_hp = 1.0;
    for event in frame.events.iter().take_while(|event| f64::from(event.time) <= frame.now) {
        let time = f64::from(event.time);
        let (hp, hit) = event_health(frame, event, player_hp);
        if startup && hp == 1.0 {
            if hit {
                result.flashed_at = time;
            }
            continue;
        }
        if startup {
            startup = false;
            result.startup_end = result.startup_end.min(time);
            finish_startup(&mut result, start, time);
        } else {
            result.fill = advance_fill(result.fill, result.hp, time - last);
        }
        if hp > result.hp + 0.001 || hit {
            result.bulged_at = time;
        }
        if hit {
            result.flashed_at = time;
        }
        player_hp = hp;
        result.hp = hp;
        last = time;
    }
    if startup {
        finish_startup(&mut result, start, frame.now);
    } else {
        result.fill = advance_fill(result.fill, result.hp, frame.now - last);
    }
    result
}

fn is_hit(judge: &ManiaJudge, event: &crate::judge::GameplayEvent) -> bool {
    judge.judgement_of_event(event).is_some_and(|grade| grade < 5)
        || matches!(event.inner, EventInner::Hold { missed: false, .. })
}

/// Lazer source: osu.Game.Rulesets.Mania/Scoring/ManiaHealthProcessor.cs.
pub(crate) fn event_health(frame: Frame<'_>, event: &super::HudEvent, hp: f64) -> (f64, bool) {
    let result = &event.judgement;
    let endpoint = matches!(result.inner, EventInner::Hold { .. } | EventInner::Release { .. });
    let grade = frame.judge.judgement_of_event(result).or_else(|| {
        (frame.score_mode == ScoreMode::Lazer && matches!(result.inner, EventInner::Hold { missed: true, .. })).then_some(5)
    });
    let next = if frame.score_mode == ScoreMode::Lazer {
        grade.map_or(hp, |grade| frame.health_rules.apply(hp, grade, endpoint))
    } else {
        event.values.hp
    };
    (next, is_hit(frame.judge, result))
}

/// Lazer source: osu.Game/Screens/Play/HUD/DefaultHealthDisplay.cs.
/// The HealthDisplay uses the gameplay clock. Each flash adds 1/20 to
/// the current glow and starts new 50 ms and 500 ms transforms.
pub(super) fn draw_default(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement,
    frame: Frame<'_>, settings: Option<&serde_json::Map<String, serde_json::Value>>,
) {
    let state = sample(frame);
    let [w, h] = placement.size([1.0, 45.0], [false; 2]);
    let size = [w * viewport.size[0], h];
    let placement = placement.closest_anchor_origin(viewport.size, size);
    let transform = viewport.to_screen.compose(&placement.transform(viewport.size, size));
    let accent = settings.and_then(|settings| settings.get("AccentColour")).and_then(super::hex_colour)
        .unwrap_or(super::triangles::BLUE_LIGHTER);
    let layer = [0.0, 20.0, size[0], (h - 40.0).max(0.0)];
    canvas.rect(transform, layer, [0.0, 0.0, 0.0, 1.0], SpriteBlend::Normal);
    let fill = [layer[0], layer[1], layer[2] * state.fill as f32, layer[3]];
    if fill[2] <= 0.0 || fill[3] <= 0.0 {
        return;
    }

    let step = (1000.0 / 60.0) * f64::from(frame.rate);
    let flash_tick = |time: f64| ((time - frame.play_start) / step).ceil();
    let mut flashes: Vec<_> = (1..=20)
        .map(|i| frame.play_start + f64::from(i) * 150.0)
        .take_while(|&time| time <= state.startup_end && time <= frame.now)
        .map(flash_tick)
        .chain(frame.events.iter()
            .filter(|event| is_hit(frame.judge, &event.judgement))
            .map(|event| flash_tick(f64::from(event.time))))
        .collect();
    flashes.sort_by(f64::total_cmp);
    flashes.dedup();
    let mut previous = f64::NEG_INFINITY;
    let mut from = 0.6;
    let mut peak = 0.6;
    let glow_value = |time, start, from, peak| {
        if time < start + 100.0 {
            value_at(time, from, peak, start, start + 50.0, Easing::OutQuint)
        } else {
            value_at(time, peak, 0.6, start + 100.0, start + 600.0, Easing::OutQuint)
        }
    };
    for time in flashes.into_iter().map(|tick| frame.play_start + tick * step).take_while(|&time| time <= frame.now) {
        from = glow_value(time, previous, from, peak);
        peak = (from + (1.0 - 0.6) / 8.0).min(1.0);
        previous = time;
    }
    let opacity = glow_value(frame.now, previous, from, peak) as f32;
    let container = Container::new(fill, transform);
    canvas.edge(&container, &EdgeEffect {
        kind: EdgeEffectKind::Glow,
        colour: [34.0 / 255.0, 153.0 / 255.0, 187.0 / 255.0, opacity],
        radius: 8.0,
        roundness: 4.0,
        offset: [0.0; 2],
        hollow: false,
    }, accent[3]);
    canvas.masked_rect(&container, fill, accent, SpriteBlend::Normal);
}

/// lazer 源码: HealthDisplay.startInitialAnimation starts a linear
/// increment every 150 ms and finishes the last transform at full HP.
fn finish_startup(sample: &mut Sample, start: f64, now: f64) {
    const INITIAL_DELAY: f64 = 150.0;
    const COMPLETE: f64 = 20.0 * INITIAL_DELAY;
    const STEP: f64 = 1_000.0 / 60.0;
    let elapsed = (now - start).max(0.0);
    if elapsed < INITIAL_DELAY {
        return;
    }
    let ramp_end = elapsed.min(COMPLETE);
    let ramp_time = ramp_end - INITIAL_DELAY;
    let slope = 0.05 / INITIAL_DELAY;
    let whole = (ramp_time / STEP).floor();
    let partial = ramp_time - whole * STEP;
    // If the target rises by c each step, lag = r * (previous lag + c).
    let remaining = (1.0 - STEP / 200.0).powi(5);
    let lag = slope * STEP * remaining * (1.0 - remaining.powf(whole)) / (1.0 - remaining);
    sample.hp = slope * ramp_time;
    sample.fill = advance_fill(whole * STEP * slope - lag, sample.hp, partial);
    sample.bulged_at = start + ramp_end;
    let flash = start + (ramp_end / INITIAL_DELAY).floor() * INITIAL_DELAY;
    sample.flashed_at = sample.flashed_at.max(flash);
    if elapsed >= COMPLETE {
        sample.hp = 1.0;
        sample.fill = advance_fill(sample.fill, sample.hp, elapsed - COMPLETE);
    }
}

fn fill_colour(hp: f64) -> [f32; 4] {
    // LegacyUtils.InterpolateNonLinear interpolates directly in sRGB.
    if hp < 0.2 {
        [((0.2 - hp) / 0.2) as f32, 0.0, 0.0, 1.0]
    } else if hp < 0.5 {
        let channel = (hp / 0.5) as f32;
        [channel, channel, channel, 1.0]
    } else {
        [1.0; 4]
    }
}

pub(super) fn draw(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement,
    assets: &Assets, skin: &LegacyHud, frame: Frame<'_>,
) {
    let input = &skin.health;
    let assets_get = |index: Option<usize>| index.and_then(|index| assets.get(index));
    let bg = assets_get(input.background);
    let fresh = input.marker.is_some();
    let sample = sample(frame);
    let fill = input.fill.as_ref().and_then(|anim| {
        let frame = anim.frame(frame.now - frame.play_start);
        Some((assets.get(anim.first())?, assets.get(frame)?))
    });
    let fill_position = if fresh { [7.5 * 1.6, 7.8 * 1.6] } else { [3.0 * 1.6, 10.0 * 1.6] };
    let (fill_width, fill_height) = fill.map_or((0.0, 0.0), |(tex, _)| (tex.width * sample.fill as f32, tex.height));
    let marker = if fresh {
        assets_get(input.marker)
    } else {
        let index = if sample.hp < 0.2 { 2 } else if sample.hp < 0.5 { 1 } else { 0 };
        assets_get(input.old_markers[index])
    };
    let marker_pos = [fill_position[0] + fill_width, fill_position[1] + if fresh { fill_height / 2.0 } else { 0.0 }];
    let marker_scale = value_at(frame.now, 1.2, 0.8, sample.bulged_at, sample.bulged_at + 150.0, Easing::None) as f32;
    let marker_scale = if sample.bulged_at.is_finite() { marker_scale } else { 1.0 };
    let marker_size = marker.map_or([0.0; 2], |tex| [tex.width * marker_scale, tex.height * marker_scale]);
    let size = [
        bg.map_or(0.0, |tex| tex.width).max(fill_position[0] + fill_width).max(marker_pos[0] + marker_size[0] / 2.0),
        bg.map_or(0.0, |tex| tex.height).max(fill_position[1] + fill_height).max(marker_pos[1] + marker_size[1] / 2.0),
    ];
    let to_screen = viewport.to_screen.compose(&placement.transform(viewport.size, size));
    if let Some(bg) = bg {
        canvas.sprite(to_screen, [0.0, 0.0, bg.width, bg.height], bg, [1.0; 4], SpriteBlend::Normal);
    }
    let colour = if fresh { fill_colour(sample.hp) } else { [1.0; 4] };
    if let Some((_, tex)) = fill {
        let width = fill_width.min(tex.width);
        if width > 0.0 {
            canvas.sprite_uv(to_screen, [fill_position[0], fill_position[1], width, tex.height], tex,
                [0.0, 0.0, width / tex.width, 1.0], colour, SpriteBlend::Normal);
        }
    }
    if let Some(tex) = marker {
        let blend = if fresh && sample.hp >= 0.5 { SpriteBlend::Additive } else { SpriteBlend::Normal };
        let draw_marker = |canvas: &mut Canvas<'_>, tex: Tex, scale: f32, colour, blend| {
            let [width, height] = [tex.width * scale, tex.height * scale];
            canvas.sprite(to_screen, [marker_pos[0] - width / 2.0, marker_pos[1] - height / 2.0, width, height], tex, colour, blend);
        };
        draw_marker(canvas, tex, marker_scale, colour, blend);
        let elapsed = frame.now - sample.flashed_at;
        if elapsed < 120.0 {
            let epic = sample.hp >= 0.5;
            let end_scale = if epic { 2.0 } else { 1.6 };
            let scale = value_at(elapsed, 1.0, end_scale, 0.0, 120.0, Easing::Out) as f32;
            let alpha = value_at(elapsed, 1.0, 0.0, 0.0, 120.0, Easing::Out) as f32;
            let blend = if epic { SpriteBlend::Additive } else { SpriteBlend::Normal };
            draw_marker(canvas, tex, scale, [colour[0], colour[1], colour[2], alpha], blend);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn misses_on_hold_ends_take_half_the_health_of_a_tap_miss() {
        let rules = HealthRules { drain: 7.0, multiplier: 2.0 };
        assert!((rules.apply(1.0, 5, false) - 0.94).abs() < 1e-9);
        assert!((rules.apply(1.0, 5, true) - 0.97).abs() < 1e-9);
        assert!((rules.apply(0.5, 0, false) - 0.504).abs() < 1e-9);
    }

    #[test]
    fn completed_steps_equal_the_original_update_recurrence() {
        let mut fill = 0.0;
        let dt = 1000.0 / 60.0;
        for _ in 0..6 {
            fill = value_at(dt, fill, 0.8, 0.0, 200.0, Easing::OutQuint);
        }
        assert!((advance_fill(0.0, 0.8, 100.0) - fill).abs() < 1e-9);
    }
}
