//! lazer's mania scrolling: control points, the sequential scroll
//! algorithm, the visible time range and bar lines.
//!
//! Ported from lazer (MIT, tag `2026.1117.0-lazer`):
//! - `osu.Game/Beatmaps/Formats/LegacyBeatmapDecoder.cs` (`handleTimingPoint`,
//!   `addControlPoint`, `flushPendingPoints`, the SliderMultiplier clamp);
//! - `osu.Game/Beatmaps/ControlPoints/ControlPointInfo.cs` (`Add`,
//!   `CheckAlreadyExisting`), `TimingControlPoint.cs` (beat length range),
//!   `EffectControlPoint.cs` (scroll speed range, `IsRedundant`);
//! - `osu.Game/Beatmaps/Beatmap.cs` (`GetMostCommonBeatLength`);
//! - `osu.Game/Rulesets/UI/Scrolling/DrawableScrollingRuleset.cs` (merging
//!   timing and effect points into multiplier points);
//! - `osu.Game.Rulesets.Mania/UI/DrawableManiaRuleset.cs` (velocity 1,
//!   base beat length, time range);
//! - `osu.Game/Rulesets/Timing/MultiplierControlPoint.cs`;
//! - `osu.Game/Rulesets/UI/Scrolling/Algorithms/SequentialScrollAlgorithm.cs`;
//! - `osu.Game/Rulesets/Objects/BarLineGenerator.cs`.

use crate::osu::{Beatmap, ObjectKind, TimingPoint as ChartPoint};

/// `DrawableManiaRuleset.MAX_TIME_RANGE` (scroll speed 1).
pub const MAX_TIME_RANGE: f64 = 11485.0;
/// `LegacyManiaSkinConfiguration.DEFAULT_HIT_POSITION`.
pub const DEFAULT_HIT_POSITION: f32 = (480.0 - 402.0) * 1.6;
/// `TimingControlPoint.DEFAULT_BEAT_LENGTH`.
const DEFAULT_BEAT_LENGTH: f64 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimingPoint {
    pub time: f64,
    /// Clamped to 6..=60000 like `BeatLengthBindable`.
    pub beat_length: f64,
    /// `TimeSignature.Numerator`.
    pub numerator: i32,
    pub omit_first_bar_line: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectPoint {
    pub time: f64,
    /// Clamped to 0.01..=10 like `ScrollSpeedBindable`.
    pub scroll_speed: f64,
    pub kiai: bool,
}

const DEFAULT_TIMING: TimingPoint =
    TimingPoint { time: 0.0, beat_length: DEFAULT_BEAT_LENGTH, numerator: 4, omit_first_bar_line: false };
const DEFAULT_EFFECT: EffectPoint = EffectPoint { time: 0.0, scroll_speed: 1.0, kiai: false };

/// `BindableBeatDivisor.PREDEFINED_DIVISORS`.
const PREDEFINED_DIVISORS: [i32; 11] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 16];

/// `ControlPointInfo.getClosestPositiveSnappedTime`.
fn closest_positive_snapped_time(point: TimingPoint, time: f64, divisor: i32) -> f64 {
    let beat_length = point.beat_length / f64::from(divisor);
    let beats = (time.max(0.0) - point.time) / beat_length;
    // `Math.Round(…, MidpointRounding.AwayFromZero)`, cast to int.
    let rounded = beats.round() as i32;
    let snapped = point.time + f64::from(rounded) * beat_length;
    if snapped >= 0.0 { snapped } else { snapped + beat_length }
}

/// `ControlPointInfo.GetClosestBeatDivisor`: the smallest divisor whose
/// snap is closest to `time` (`Precision.DefinitelyBigger`, 1e-7).
pub fn closest_beat_divisor(points: &ControlPoints, time: f64) -> i32 {
    let point = points.timing_at(time);
    let mut time = time;
    if time < 0.0 {
        time += (-time / point.beat_length).ceil() * point.beat_length;
    }
    let (mut closest, mut distance) = (0, f64::MAX);
    for divisor in PREDEFINED_DIVISORS {
        let d = (time - closest_positive_snapped_time(point, time, divisor)).abs();
        if distance - 1e-7 > d {
            closest = divisor;
            distance = d;
        }
    }
    closest
}

/// `BindableBeatDivisor.GetColourFor` (straight RGBA).
pub fn divisor_colour(divisor: i32) -> [f32; 4] {
    let hex: u32 = match divisor {
        1 => 0xffffff,
        2 => 0xed1121,
        4 => 0x66ccff,
        8 => 0xffcc22,
        16 => 0x6644cc,
        3 => 0x8866ee,
        6 => 0xeeaa00,
        12 => 0xcc6600,
        5 | 7 | 9 => 0xb3d944,
        // `Color4.Red`.
        _ => 0xff0000,
    };
    [((hex >> 16) & 0xff) as f32 / 255.0, ((hex >> 8) & 0xff) as f32 / 255.0, (hex & 0xff) as f32 / 255.0, 1.0]
}

/// The timing and effect points lazer decodes from a chart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlPoints {
    pub timing: Vec<TimingPoint>,
    pub effect: Vec<EffectPoint>,
}

fn clamp_beat_length(raw: f64) -> f64 {
    // The chart parser stores a raw 0 as +inf; lazer clamps 0 up to 6.
    let raw = if raw == f64::INFINITY { 0.0 } else { raw };
    raw.clamp(6.0, 60000.0)
}

fn clamp_scroll_speed(speed: f64) -> f64 {
    speed.clamp(0.01, 10.0)
}

impl ControlPoints {
    /// Lines sharing a time are flushed together: the timing point comes
    /// from the first red line, the effect point from the last green line
    /// (else the first red line); an effect point equal to the one already
    /// active is redundant and dropped.
    pub fn from_chart(chart: &Beatmap) -> Self {
        let mut points = ControlPoints::default();
        let lines = &chart.timing_points;
        let mut i = 0;
        while i < lines.len() {
            let time = lines[i].time_ms();
            let mut j = i;
            while j < lines.len() && lines[j].time_ms() == time {
                j += 1;
            }
            let group = &lines[i..j];
            let first_red = group.iter().find_map(|p| match p {
                ChartPoint::Uninherited { beat_length, meter, effects, .. } => Some((*beat_length, *meter, *effects)),
                ChartPoint::Inherited { .. } => None,
            });
            let last_green = group.iter().rev().find_map(|p| match p {
                ChartPoint::Inherited { multiplier, effects, .. } => Some((*multiplier, *effects)),
                ChartPoint::Uninherited { .. } => None,
            });
            if let Some((beat_length, meter, effects)) = first_red {
                points.timing.push(TimingPoint {
                    time,
                    beat_length: clamp_beat_length(beat_length),
                    numerator: if meter < 1 { 4 } else { meter },
                    omit_first_bar_line: effects & 8 != 0,
                });
            }
            let effect = match (last_green, first_red) {
                (Some((multiplier, effects)), _) => Some((multiplier, effects)),
                (None, Some((beat_length, _, effects))) => {
                    Some((if beat_length < 0.0 { 100.0 / -beat_length } else { 1.0 }, effects))
                }
                (None, None) => None,
            };
            if let Some((speed, effects)) = effect {
                let point = EffectPoint { time, scroll_speed: clamp_scroll_speed(speed), kiai: effects & 1 != 0 };
                let active = points.effect.last().copied().unwrap_or(DEFAULT_EFFECT);
                if active.kiai != point.kiai || active.scroll_speed != point.scroll_speed {
                    points.effect.push(point);
                }
            }
            i = j;
        }
        points
    }

    /// `ControlPointInfo.TimingPointAt`.
    pub fn timing_at(&self, time: f64) -> TimingPoint {
        let i = self.timing.partition_point(|p| p.time <= time);
        if i == 0 { self.timing.first().copied().unwrap_or(DEFAULT_TIMING) } else { self.timing[i - 1] }
    }
}

/// Start and end times of the chart's objects (`HitObject.StartTime`,
/// `GetEndTime`).
fn object_times(chart: &Beatmap) -> impl Iterator<Item = (f64, f64)> + '_ {
    chart.hit_objects.iter().map(|o| {
        let start = f64::from(o.time_ms);
        let end = match &o.kind {
            ObjectKind::Hold { end_ms, .. } | ObjectKind::Spinner { end_ms, .. } => f64::from(*end_ms),
            _ => start,
        };
        (start, end)
    })
}

/// `IBeatmap.GetLastObjectTime`.
pub fn last_object_time(chart: &Beatmap) -> Option<f64> {
    object_times(chart).map(|(_, end)| end).reduce(f64::max)
}

/// `Beatmap.GetMostCommonBeatLength`.
pub fn most_common_beat_length(points: &ControlPoints, last_object: Option<f64>) -> f64 {
    let timing = &points.timing;
    let last = last_object.unwrap_or_else(|| timing.last().map_or(0.0, |p| p.time));
    // GroupBy keeps first-appearance order; OrderByDescending is stable.
    let mut groups: Vec<(f64, f64)> = Vec::new();
    for (i, p) in timing.iter().enumerate() {
        let duration = if p.time > last {
            0.0
        } else {
            let current = if i == 0 { 0.0 } else { p.time };
            let next = timing.get(i + 1).map_or(last, |n| n.time);
            next - current
        };
        let key = (p.beat_length * 1000.0).round_ties_even() / 1000.0;
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some(g) => g.1 += duration,
            None => groups.push((key, duration)),
        }
    }
    let mut best: Option<(f64, f64)> = None;
    for g in groups {
        if best.is_none_or(|b| g.1 > b.1) {
            best = Some(g);
        }
    }
    let Some((beat_length, _)) = best.filter(|b| b.0 != 0.0) else {
        return DEFAULT_BEAT_LENGTH;
    };
    let min = timing.iter().map(|p| p.beat_length).fold(f64::INFINITY, f64::min);
    let max = timing.iter().map(|p| p.beat_length).fold(f64::NEG_INFINITY, f64::max);
    beat_length.clamp(min, max)
}

/// `[Difficulty] SliderMultiplier`, clamped like the decoder (default 1.4).
pub fn slider_multiplier(chart_text: &str) -> f64 {
    let mut in_difficulty = false;
    let mut value = 1.4;
    for line in chart_text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_difficulty = line == "[Difficulty]";
            continue;
        }
        if in_difficulty {
            if let Some((key, v)) = line.split_once(':') {
                if key.trim() == "SliderMultiplier" {
                    if let Ok(v) = v.trim().parse::<f64>() {
                        value = v;
                    }
                }
            }
        }
    }
    value.clamp(0.4, 3.6)
}

/// One `MultiplierControlPoint` as mania builds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultiplierPoint {
    pub time: f64,
    pub multiplier: f64,
}

/// The multiplier points of a mania chart (`DrawableScrollingRuleset.load`
/// with `RelativeScaleBeatLengths`, then `DrawableManiaRuleset.load`).
pub fn multiplier_points(chart: &Beatmap, chart_text: &str) -> Vec<MultiplierPoint> {
    let points = ControlPoints::from_chart(chart);
    let last = last_object_time(chart);
    let sm = slider_multiplier(chart_text);
    // Factored out by the base class, multiplied back in by mania.
    let base = most_common_beat_length(&points, last) / sm * sm;
    let mut all: Vec<(f64, Option<TimingPoint>, Option<EffectPoint>)> = points
        .timing
        .iter()
        .map(|t| (t.time, Some(*t), None))
        .chain(points.effect.iter().map(|e| (e.time, None, Some(*e))))
        .collect();
    // Stable: a timing point stays ahead of an effect point at its time.
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut timing, mut effect) = (DEFAULT_TIMING, DEFAULT_EFFECT);
    let mut out: Vec<MultiplierPoint> = Vec::new();
    for (time, t, e) in all {
        if let Some(t) = t {
            timing = t;
        }
        if let Some(e) = e {
            effect = e;
        }
        if last.is_some_and(|last| time > last) {
            continue;
        }
        let point = MultiplierPoint { time, multiplier: effect.scroll_speed * base / timing.beat_length };
        match out.last_mut() {
            Some(prev) if prev.time == time => *prev = point,
            _ => out.push(point),
        }
    }
    if out.is_empty() {
        // The default point keeps the default base beat length.
        out.push(MultiplierPoint { time: 0.0, multiplier: DEFAULT_BEAT_LENGTH * sm / DEFAULT_BEAT_LENGTH });
    }
    out
}

/// `DrawableManiaRuleset.updateTimeRange` (with `ComputeScrollTime`): the
/// gameplay time a note at multiplier 1 takes to cross the scroll length,
/// scaled by the playback rate and by the hit position, clamped to the
/// `TimeRange` bindable's 1..=11485.
pub fn time_range(scroll_speed: f64, rate: f64, hit_position: f32) -> f64 {
    let length_to_default = 768.0 - DEFAULT_HIT_POSITION;
    let scale = (768.0 - hit_position) / length_to_default;
    (MAX_TIME_RANGE / scroll_speed * rate * f64::from(scale)).clamp(1.0, MAX_TIME_RANGE)
}

/// `SequentialScrollAlgorithm` for one time range.
#[derive(Clone, Debug)]
pub struct SequentialScroll {
    points: Vec<MultiplierPoint>,
    /// Relative position of each point.
    positions: Vec<f64>,
    time_range: f64,
}

impl SequentialScroll {
    pub fn new(points: Vec<MultiplierPoint>, time_range: f64) -> Self {
        let mut positions = Vec::with_capacity(points.len());
        if !points.is_empty() {
            positions.push(0.0);
            for w in points.windows(2) {
                // The segment length is narrowed to a float.
                let length = ((w[1].time - w[0].time) / time_range * w[0].multiplier) as f32;
                positions.push(positions[positions.len() - 1] + f64::from(length));
            }
        }
        SequentialScroll { points, positions, time_range }
    }

    pub fn time_range(&self) -> f64 {
        self.time_range
    }

    fn mapping(&self, time: f64) -> usize {
        match self.points.binary_search_by(|p| p.time.total_cmp(&time)) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    /// `relativePositionAt`.
    pub fn relative_position(&self, time: f64) -> f64 {
        if self.points.is_empty() {
            return time / self.time_range;
        }
        let i = self.mapping(time);
        self.positions[i] + (time - self.points[i].time) / self.time_range * self.points[i].multiplier
    }

    /// `PositionAt`: distance from `current` to `time` along the scroll
    /// axis, in units of `scroll_length`.
    pub fn position_at(&self, time: f64, current: f64, scroll_length: f32) -> f32 {
        ((self.relative_position(time) - self.relative_position(current)) * f64::from(scroll_length)) as f32
    }

    /// `GetLength`.
    pub fn length(&self, start: f64, end: f64, scroll_length: f32) -> f32 {
        ((self.relative_position(end) - self.relative_position(start)) * f64::from(scroll_length)) as f32
    }
}

/// One generated bar line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarLine {
    pub time: f64,
    pub major: bool,
}

/// osu-framework `Precision.DOUBLE_EPSILON`.
const DOUBLE_EPSILON: f64 = 1e-7;

/// `BarLineGenerator`.
pub fn bar_lines(chart: &Beatmap) -> Vec<BarLine> {
    let mut out = Vec::new();
    let Some(first_hit) = object_times(chart).map(|(start, _)| start).next() else {
        return out;
    };
    let last_hit = 1.0 + last_object_time(chart).unwrap_or(first_hit);
    let timing = ControlPoints::from_chart(chart).timing;
    for (i, point) in timing.iter().enumerate() {
        let generation_start = first_hit.min(0.0);
        let bar_length = point.beat_length * f64::from(point.numerator);
        let end = timing.get(i + 1).map_or(last_hit + bar_length, |next| next.time);
        let mut start = if point.time > generation_start {
            point.time
        } else {
            let count = ((generation_start - point.time) / bar_length).ceil() as i32;
            point.time + f64::from(count) * bar_length
        };
        if point.omit_first_bar_line {
            start += bar_length;
        }
        let mut t = start;
        let mut beat = 0;
        while end > t - DOUBLE_EPSILON {
            // Math.Round(t, MidpointRounding.AwayFromZero).
            let rounded = t.round();
            if (t - rounded).abs() <= DOUBLE_EPSILON {
                t = rounded;
            }
            out.push(BarLine { time: t, major: beat % point.numerator == 0 });
            t += bar_length;
            beat += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(text: &str) -> Beatmap {
        Beatmap::parse(text).unwrap()
    }

    const HEAD: &str = "osu file format v14\n\n[General]\nMode: 3\n\n[Difficulty]\nCircleSize:4\nSliderMultiplier:1.4\n\n";

    #[test]
    fn red_lines_reset_and_green_lines_win_at_their_time() {
        let c = chart(&format!(
            "{HEAD}[TimingPoints]\n0,500,4,1,0,100,1,0\n1000,-50,4,1,0,100,0,0\n1000,250,4,1,0,100,1,0\n2000,-100,4,1,0,100,0,1\n\n[HitObjects]\n64,192,0,1,0,0:0:0:0:\n64,192,3000,1,0,0:0:0:0:\n"
        ));
        let p = ControlPoints::from_chart(&c);
        assert_eq!(p.timing.iter().map(|t| (t.time, t.beat_length)).collect::<Vec<_>>(), [(0.0, 500.0), (1000.0, 250.0)]);
        // 0: the red line's default speed equals the fallback → redundant.
        // 1000: the green line (2x) overrides the red line at the same time.
        // 2000: speed 1 but kiai on.
        assert_eq!(
            p.effect.iter().map(|e| (e.time, e.scroll_speed, e.kiai)).collect::<Vec<_>>(),
            [(1000.0, 2.0, false), (2000.0, 1.0, true)]
        );
        // Most common: 500 for 1000 ms, 250 for 2000 ms → 250.
        assert_eq!(most_common_beat_length(&p, last_object_time(&c)), 250.0);
        let m = multiplier_points(&c, &format!("{HEAD}"));
        assert_eq!(m.len(), 3);
        let base = 250.0 / 1.4 * 1.4;
        assert_eq!(m[0], MultiplierPoint { time: 0.0, multiplier: base / 500.0 });
        assert_eq!(m[1].multiplier, 2.0 * base / 250.0);
        assert_eq!(m[2], MultiplierPoint { time: 2000.0, multiplier: base / 250.0 });
    }

    #[test]
    fn beat_lengths_and_speeds_clamp_like_the_bindables() {
        assert_eq!(clamp_beat_length(f64::INFINITY), 6.0);
        assert_eq!(clamp_beat_length(-5.0), 6.0);
        assert_eq!(clamp_beat_length(1e9), 60000.0);
        assert_eq!(clamp_scroll_speed(50.0), 10.0);
        assert_eq!(slider_multiplier("[Difficulty]\nSliderMultiplier: 9\n"), 3.6);
        assert_eq!(slider_multiplier(""), 1.4);
    }

    #[test]
    fn time_range_follows_scroll_speed_rate_and_hit_position() {
        // Speed 20 at the default hit position: 11485 / 20.
        assert!((time_range(20.0, 1.0, DEFAULT_HIT_POSITION) - 574.25).abs() < 1e-9);
        // DT stretches the gameplay-time range by the rate.
        assert!((time_range(20.0, 1.5, DEFAULT_HIT_POSITION) - 861.375).abs() < 1e-9);
        // Speed 1 at DT clamps to the maximum.
        assert_eq!(time_range(1.0, 1.5, DEFAULT_HIT_POSITION), MAX_TIME_RANGE);
        // Argon's 110: (768 - 110) / (768 - 124.8).
        let scale = f64::from((768.0f32 - 110.0) / (768.0 - DEFAULT_HIT_POSITION));
        assert!((time_range(10.0, 1.0, 110.0) - 1148.5 * scale).abs() < 1e-9);
    }

    #[test]
    fn sequential_positions_accumulate_segment_lengths() {
        let points = vec![
            MultiplierPoint { time: 0.0, multiplier: 1.0 },
            MultiplierPoint { time: 1000.0, multiplier: 2.0 },
        ];
        let s = SequentialScroll::new(points, 500.0);
        assert_eq!(s.relative_position(1000.0), 2.0);
        assert_eq!(s.relative_position(1250.0), 3.0);
        // Before the first point the first multiplier extends backwards.
        assert_eq!(s.relative_position(-500.0), -1.0);
        assert_eq!(s.position_at(1250.0, 1000.0, 600.0), 600.0);
        assert_eq!(s.length(500.0, 1250.0, 100.0), 200.0);
    }

    #[test]
    fn bar_lines_mark_majors_and_stop_past_the_last_object() {
        let c = chart(&format!(
            "{HEAD}[TimingPoints]\n100,250,4,1,0,100,1,0\n\n[HitObjects]\n64,192,100,1,0,0:0:0:0:\n64,192,2100,1,0,0:0:0:0:\n"
        ));
        let bars = bar_lines(&c);
        // Bar length 1000: 100, 1100, 2100 and 3100 (end = 2101 + 1000).
        assert_eq!(bars.iter().map(|b| b.time).collect::<Vec<_>>(), [100.0, 1100.0, 2100.0, 3100.0]);
        // The beat counter advances per bar line, so every fourth is major.
        assert_eq!(bars.iter().map(|b| b.major).collect::<Vec<_>>(), [true, false, false, false]);
    }
}
