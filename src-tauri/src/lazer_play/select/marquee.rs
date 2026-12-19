//! `MarqueeContainer`: content wider than its container scrolls left at
//! 50 px/s after a 1 s pause, a copy following 50 px behind, and loops.
//!
//! Lazer source: osu.Game/Overlays/MarqueeContainer.cs. The instant
//! `MoveToX(0)` is applied by osu-framework's
//! osu.Framework/Graphics/Transforms/Transformable.cs (`AddTransform`)
//! before TransformSequence.cs (`Loop`) schedules the next reset.
//! Fitting content eases back from its current X.

use crate::framework::easing::Easing;

/// `MarqueeContainer.InitialMoveDelay` (default) and `pixels_per_second`.
const INITIAL_MOVE_DELAY: f64 = 1000.0;
const PIXELS_PER_SECOND: f32 = 50.0;

/// One content change: its time, the content's width, the container's
/// width and `OverflowSpacing`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Content {
    pub time: f64,
    pub width: f32,
    pub available: f32,
    pub spacing: f32,
}

impl Content {
    fn overflows(&self) -> bool {
        self.width - self.available > 0.0
    }
}

/// X for the content's current cycle. Only fitting content inherits X
/// from the previous title.
fn position(content: &Content, time: f64, previous_x: f32) -> f32 {
    let elapsed = time - content.time;
    if content.overflows() {
        let target = content.width + content.spacing;
        let duration = f64::from(target * 1000.0 / PIXELS_PER_SECOND);
        let cycle = elapsed.rem_euclid(INITIAL_MOVE_DELAY + duration);
        -target * ((cycle - INITIAL_MOVE_DELAY).max(0.0) / duration) as f32
    } else {
        let progress = Easing::OutQuint.apply((elapsed / 300.0).clamp(0.0, 1.0));
        previous_x * (1.0 - progress) as f32
    }
}

/// The flow's X at `time` and whether the copy shows, given the content
/// changes so far (`contents` in time order).
pub fn offset(contents: &[Content], time: f64) -> (f32, bool) {
    let mut shown = None;
    let mut previous_x = 0.0;
    for c in contents.iter().take_while(|c| c.time <= time) {
        if let Some(previous) = shown {
            previous_x = position(previous, c.time, previous_x);
        }
        shown = Some(c);
    }
    shown.map_or((0.0, false), |c| (position(c, time, previous_x), c.overflows()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(time: f64, width: f32) -> Content {
        Content { time, width, available: 400.0, spacing: 50.0 }
    }

    #[test]
    fn fitting_content_stays_put() {
        assert_eq!(offset(&[content(0.0, 400.0)], 5000.0), (0.0, false));
    }

    #[test]
    fn overflow_waits_a_second_scrolls_at_50_px_per_second_and_loops() {
        // target = 450 + 50 = 500 px → 10 s of scrolling, period 11 s.
        let c = [content(100.0, 450.0)];
        assert_eq!(offset(&c, 1100.0), (0.0, true));
        assert!((offset(&c, 2100.0).0 + 50.0).abs() < 1e-3);
        assert!((offset(&c, 11_099.0).0 + 499.95).abs() < 1e-2);
        // Back home, paused for a second, then round again.
        assert_eq!(offset(&c, 11_100.0).0, 0.0);
        assert_eq!(offset(&c, 12_000.0).0, 0.0);
        assert!((offset(&c, 13_100.0).0 + 50.0).abs() < 1e-3);
        // Ten periods on: paused at home, then 1 s into the scroll.
        assert_eq!(offset(&c, 110_600.0).0, 0.0);
        assert!((offset(&c, 112_100.0).0 + 50.0).abs() < 1e-2);
    }

    #[test]
    fn changing_overflowing_content_resets_immediately_and_restarts_the_pause() {
        let c = [content(100.0, 450.0), content(2100.0, 550.0)];
        assert!(offset(&c, 2099.0).0 < -49.0);
        assert_eq!(offset(&c, 2100.0), (0.0, true));
        assert_eq!(offset(&c, 3100.0), (0.0, true));
        assert!((offset(&c, 4100.0).0 + 50.0).abs() < 1e-3);
        assert_eq!(offset(&c, 15_100.0), (0.0, true));
    }

    #[test]
    fn shrinking_content_eases_home() {
        let c = [content(100.0, 450.0), Content { width: 300.0, ..content(6100.0, 0.0) }];
        let (x, copy) = offset(&c, 6100.0);
        assert!((x + 250.0).abs() < 1e-2 && !copy);
        assert_eq!(offset(&c, 6400.0).0, 0.0);
    }
}
