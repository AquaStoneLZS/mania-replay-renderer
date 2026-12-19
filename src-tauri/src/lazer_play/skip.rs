//! When lazer's gameplay starts and where its intro skip lands
//! (lazer 源码: osu.Game/Screens/Play/MasterGameplayClockContainer.cs,
//! osu.Game/Screens/Play/SkipOverlay.cs, osu.Game/Rulesets/UI/DrawableRuleset.cs).

use crate::intro::{Skip, SkipMode};

/// `MasterGameplayClockContainer.MINIMUM_SKIP_TIME`.
pub const MINIMUM_SKIP_TIME: f64 = 1000.0;

/// The play clock's start and the skip it offers, chart ms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayTiming {
    /// `GameplayClockContainer.StartTime`, where playback begins.
    pub start: f64,
    /// `DrawableRuleset.GameplayStartTime`: the first object − 2000.
    pub gameplay_start: f64,
}

impl PlayTiming {
    /// `findEarliestStartTime`: zero or earlier, moved back for storyboard
    /// events and the chart's own lead-in.
    pub fn new(first_object: f64, audio_lead_in: i32, storyboard_earliest: Option<f64>) -> Self {
        let gameplay_start = first_object - 2000.0;
        let mut start = gameplay_start.min(0.0);
        if let Some(earliest) = storyboard_earliest {
            start = start.min(earliest);
        }
        if audio_lead_in > 0 {
            start = start.min(first_object - f64::from(audio_lead_in));
        }
        PlayTiming { start, gameplay_start }
    }

    /// `SkipOverlay.fadeOutBeginTime`, the skip's target.
    pub fn skip_target(&self) -> f64 {
        self.gameplay_start - MINIMUM_SKIP_TIME
    }

    /// The overlay expires at load when nothing lies between the clock's
    /// start (its `displayTime`) and the target.
    pub fn skippable(&self) -> bool {
        self.skip_target() > self.start
    }

    /// `MasterGameplayClockContainer.Skip()` from a press at `click`: the
    /// target, or zero first for an intro that starts over 10 s before zero
    /// (storyboards) when the target is past 6 s.
    pub fn land(&self, click: f64) -> f64 {
        let target = self.skip_target();
        if self.start < -10_000.0 && click < 0.0 && target > 6000.0 { 0.0 } else { target }
    }

    /// The skip for a mode. A replay's own skip is unknown to lazer (its
    /// decoder drops stable's skip frames and its recorder merges idle
    /// frames), so `Follow` uses the click stable recorded and nothing for
    /// a lazer replay. A press only skips while the button is enabled:
    /// from the start until the target.
    pub fn skip(&self, mode: SkipMode, recorded_click: Option<f64>, rate: f64) -> Option<Skip> {
        if !self.skippable() {
            return None;
        }
        let target = self.skip_target();
        let click = match mode {
            SkipMode::Follow => recorded_click,
            SkipMode::At(video_ms) => Some(self.start + video_ms.max(0.0) * rate),
            SkipMode::Off => None,
        };
        let jump = click
            .filter(|&click| click >= self.start && click < target)
            .map(|click| (click, self.land(click)));
        Some(Skip { target_ms: target, jump })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_takes_the_earliest_source() {
        assert_eq!(PlayTiming::new(30_000.0, 0, None).start, 0.0);
        assert_eq!(PlayTiming::new(1000.0, 0, None).start, -1000.0);
        assert_eq!(PlayTiming::new(1000.0, 3000, None).start, -2000.0);
        assert_eq!(PlayTiming::new(30_000.0, 0, Some(-5000.0)).start, -5000.0);
    }

    #[test]
    fn skip_lands_three_seconds_before_the_first_object() {
        let timing = PlayTiming::new(30_000.0, 0, None);
        assert_eq!(timing.skip_target(), 27_000.0);
        let follow = timing.skip(SkipMode::Follow, Some(800.0), 1.5).unwrap();
        assert_eq!(follow.jump, Some((800.0, 27_000.0)));
        let at = timing.skip(SkipMode::At(1000.0), None, 1.5).unwrap();
        assert_eq!(at.jump, Some((1500.0, 27_000.0)));
        assert_eq!(timing.skip(SkipMode::Follow, Some(27_500.0), 1.0).unwrap().jump, None);
        assert_eq!(timing.skip(SkipMode::Off, Some(800.0), 1.0).unwrap().jump, None);
        // Nothing to skip when the first object is within three seconds.
        assert_eq!(PlayTiming::new(2500.0, 0, None).skip(SkipMode::Follow, None, 1.0), None);
    }

    #[test]
    fn long_storyboard_intros_skip_to_zero_first() {
        let timing = PlayTiming::new(30_000.0, 0, Some(-12_000.0));
        assert_eq!(timing.land(-11_000.0), 0.0);
        assert_eq!(timing.land(500.0), 27_000.0);
    }
}
