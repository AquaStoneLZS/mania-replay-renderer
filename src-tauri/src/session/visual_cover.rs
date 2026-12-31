//! Stable HD/FI covers grow with combo (osu 官方 wiki: Gameplay/Game_modifier/Fade_In).
//! The 768-unit limits match lazer 源码: osu.Game.Rulesets.Mania/Mods/ManiaModHidden.cs.

use crate::lazer_play::beatmap::ChartInfo;
use crate::mods::{ReplayMods, bits};
use crate::render::StageMasks;

const MIN_HEIGHT: f64 = 160.0;
const MAX_HEIGHT: f64 = 400.0;
const RETRACT_PER_MS: f64 = 120.0 / 1000.0;
const FADE_OUT_MS: f64 = 1000.0;
const FADE_IN_MS: f64 = 625.0;

/// Each break pauses retraction. The opacity at its start can be below
/// one if the preceding break ended less than a fade-in ago.
struct CoverBreak {
    start: f64,
    end: f64,
    active_ms: f64,
    opacity: f64,
}

impl CoverBreak {
    fn sample(&self, now: f64) -> (f64, f64) {
        let inside = now.min(self.end) - self.start;
        let after = (now - self.end).max(0.0);
        let faded = (self.opacity - inside / FADE_OUT_MS).max(0.0);
        (self.active_ms + after, (faded + after / FADE_IN_MS).min(1.0))
    }
}

/// Only judgement events move the height anchor. Drawing more frames
/// between two events must not change a later frame or a seek result.
pub struct CoverClock {
    mods: ReplayMods,
    rate: f64,
    breaks: Vec<CoverBreak>,
    last_active_ms: f64,
    height: f64,
    target: f64,
}

impl CoverClock {
    pub fn new(chart_text: &str, mods: ReplayMods, rate: f32) -> Self {
        let rate = f64::from(rate);
        let mut breaks: Vec<CoverBreak> = Vec::new();
        if mods.has(bits::HIDDEN | bits::FADE_IN) {
            for period in ChartInfo::parse(chart_text).breaks {
                if period.end <= period.start {
                    continue;
                }
                let (start, end) = (period.start / rate, period.end / rate);
                if let Some(last) = breaks.last_mut()
                    && start <= last.end
                {
                    last.end = last.end.max(end);
                    continue;
                }
                let (active_ms, opacity) = breaks.last().map_or((start, 1.0), |b| b.sample(start));
                breaks.push(CoverBreak { start, end, active_ms, opacity });
            }
        }
        Self { mods, rate, breaks, last_active_ms: f64::NEG_INFINITY, height: MIN_HEIGHT, target: MIN_HEIGHT }
    }

    pub(super) fn reset(&mut self) {
        self.last_active_ms = f64::NEG_INFINITY;
        self.height = MIN_HEIGHT;
        self.target = MIN_HEIGHT;
    }

    fn sample(&self, chart_ms: f32) -> (f64, f64) {
        let now = f64::from(chart_ms) / self.rate;
        let n = self.breaks.partition_point(|b| b.start <= now);
        self.breaks[..n].last().map_or((now, 1.0), |b| b.sample(now))
    }

    fn height_at(&self, active_ms: f64) -> f64 {
        let elapsed = (active_ms - self.last_active_ms).max(0.0);
        (self.height - elapsed * RETRACT_PER_MS).max(self.target)
    }

    /// Feed the same prefix as the HUD, including hold ticks and combo breaks.
    pub fn record(&mut self, chart_ms: f32, combo: i32) {
        if !self.mods.has(bits::HIDDEN | bits::FADE_IN) {
            return;
        }
        // Late events may have an earlier timestamp than the previous judgement.
        let active_ms = self.sample(chart_ms).0.max(self.last_active_ms);
        let target = (MIN_HEIGHT + f64::from(combo / 2)).min(MAX_HEIGHT);
        self.height = self.height_at(active_ms).max(target);
        self.target = target;
        self.last_active_ms = active_ms;
    }

    pub fn at(&self, chart_ms: f32) -> StageMasks {
        if !self.mods.has(bits::HIDDEN | bits::FADE_IN) {
            return StageMasks { mods: self.mods, ..Default::default() };
        }
        let (active_ms, opacity) = self.sample(chart_ms);
        StageMasks { mods: self.mods, height: self.height_at(active_ms) as f32, opacity: opacity as f32 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_grows_in_pairs_and_stops_at_480() {
        let mut clock = CoverClock::new("", ReplayMods(bits::HIDDEN), 1.0);
        assert_eq!(clock.at(-500.0).height, 160.0);
        for (combo, expected) in [(157, 238.0), (479, 399.0), (480, 400.0), (844, 400.0)] {
            clock.record(combo as f32, combo);
            assert_eq!(clock.at(combo as f32).height, expected);
        }
    }

    #[test]
    fn retraction_uses_real_time_and_stops_at_the_new_combo() {
        let mut clock = CoverClock::new("", ReplayMods(bits::FADE_IN), 1.5);
        for _ in 0..2 {
            assert_eq!(clock.at(0.0).height, 160.0);
            clock.record(1500.0, 480);
            clock.record(3000.0, 0);
            assert_eq!(clock.at(6000.0).height, 160.0);
            assert_eq!(clock.at(4500.0).height, 280.0);
            clock.record(4500.0, 60);
            assert_eq!(clock.at(4500.0).height, 280.0);
            assert_eq!(clock.at(6000.0).height, 190.0);
            clock.reset();
        }
    }

    #[test]
    fn breaks_fade_independently_of_combo_and_pause_retraction() {
        let chart = "[Events]\n2,1500,3000\n2,1200,1800\nBreak,3250,4000";
        let mut clock = CoverClock::new(chart, ReplayMods(bits::HIDDEN), 1.0);
        clock.record(500.0, 480);
        clock.record(700.0, 0);
        assert_eq!(clock.at(1700.0).opacity, 0.5);
        assert_eq!(clock.at(2200.0).opacity, 0.0);
        assert_eq!(clock.at(3000.0).height, 340.0);
        assert_eq!(clock.at(3250.0).opacity, 0.4);
        assert_eq!(clock.at(4000.0).height, 310.0);
        assert_eq!(clock.at(4625.0).opacity, 1.0);
    }

    #[test]
    fn flashlight_passes_through_without_a_lane_cover() {
        let mods = ReplayMods(bits::FLASHLIGHT);
        let mut clock = CoverClock::new("[Events]\n2,1000,5000", mods, 1.0);
        clock.record(100.0, 480);
        let mask = clock.at(3000.0);
        assert_eq!(mask, StageMasks { mods, ..Default::default() });
    }
}
