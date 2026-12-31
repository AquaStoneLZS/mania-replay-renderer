//! Live mania PP from the replay's judgement history.

use super::legacy::{Frame, Roll};
use crate::{
    framework::easing::Easing,
    judge::{EventInner, GameplayEvent},
    lazer_play::difficulty::{performance, Difficulty},
    mods::{bits, ReplayMods},
    osr::Replay,
};

pub(crate) struct Mods {
    pub rate: f64,
    no_fail: bool,
    easy: bool,
}

impl Mods {
    /// Lazer source: osu.Game/Scoring/Legacy/LegacyReplaySoloScoreInfo.cs,
    /// osu.Game/Utils/ModUtils.cs and osu.Game/Rulesets/Mods/ModRateAdjust.cs.
    /// `auto_rate`: the rate of an Auto play, which has no replay.
    pub(crate) fn from_replay(replay: Option<&Replay>, auto_rate: f64) -> Self {
        let bits = ReplayMods(replay.map_or(0, |replay| replay.mods));
        let rate = replay.map_or(auto_rate, |replay| replay.rate_mod().map_or(1.0, |m| m.speed));
        let info = replay.and_then(|replay| replay.score_info_json.as_deref())
            .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok());
        let Some(mods) = info.as_ref().and_then(|info| info["mods"].as_array()) else {
            return Self { rate, no_fail: bits.has(bits::NO_FAIL), easy: bits.has(bits::EASY) };
        };
        let has = |code: &str| mods.iter().any(|mod_| mod_["acronym"] == code);
        Self { rate, no_fail: has("NF"), easy: has("EZ") }
    }

    /// The final score's PP at `stars` (`PerformanceStatistic`).
    pub(crate) fn final_performance(&self, stars: f64, counts: [u32; 6]) -> f64 {
        performance(stars, counts, self.no_fail, self.easy)
    }

    /// Lazer source: osu.Game/Screens/Play/HUD/PerformancePointsCounter.cs.
    /// Current is rounded away from zero before the roll begins.
    pub(crate) fn target(&self, difficulty: &Difficulty, end: f64, counts: [u32; 6]) -> Option<i32> {
        let attributes = difficulty.at(end)?;
        Some(performance(attributes.stars, counts, self.no_fail, self.easy).round() as i32)
    }
}

/// Converts replay judgement times back to the scheduled object times.
/// Lazer source: osu.Game/Screens/Play/HUD/PerformancePointsCounter.cs
/// uses JudgementResult.HitObject.GetEndTime(), even on an early release.
pub(crate) fn judgement_end(event: &GameplayEvent, first: f32) -> Option<f64> {
    let relative = match event.inner {
        EventInner::Hit { note_time, .. } => note_time,
        EventInner::Hold { head_time, .. } => head_time,
        EventInner::Release { tail_time, .. } => tail_time,
        _ => return None,
    };
    Some(f64::from(relative) + f64::from(first))
}

/// Lazer source: osu.Game/Screens/Play/HUD/{PerformancePointsCounter,ArgonPerformancePointsCounter}.cs
/// and osu.Game/Skinning/Triangles/TrianglesPerformancePointsCounter.cs.
/// RollingCounter is under the gameplay clock. The timed attributes are
/// prepared alongside the scene, so the validity fade begins at entry.
pub(super) fn displayed(frame: Frame<'_>, duration: f64, invalid_alpha: f32) -> (String, f32) {
    let mut roll = Roll::constant(0.0);
    for event in frame.events {
        let time = f64::from(event.time);
        if time > frame.now {
            break;
        }
        if let Some(pp) = event.pp {
            roll.replace(time, duration, f64::from(pp), Easing::OutQuad, true);
        }
    }
    let fade = if frame.pp_available {
        Easing::OutQuint.apply(((frame.now - frame.play_start) / 1000.0).clamp(0.0, 1.0)) as f32
    } else {
        0.0
    };
    let alpha = invalid_alpha + (1.0 - invalid_alpha) * fade;
    let count = roll.at(frame.now, Easing::OutQuad).round_ties_even() as i32;
    (count.to_string(), alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pp_miss_uses_the_scheduled_object_instead_of_the_expiry_frame() {
        let event = GameplayEvent {
            time: 123.0,
            column: 0,
            object_row: None,
            inner: EventInner::Hit { delta: 0.0, missed: true, note_time: 20.0 },
        };
        assert_eq!(judgement_end(&event, 1000.0), Some(1020.0));
    }
}
