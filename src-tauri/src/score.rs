//! Scoring metrics.
//!
//! Port of YAVSRG prelude `Gameplay/Scoring/ScoreProcessor.fs` (F#, MIT),
//! osu!mania pathway only: accuracy points per judgement, combo
//! bookkeeping. Consumes the event stream produced by
//! [`crate::judge::Processor`] (the mania equivalent of prelude's
//! `HandleEvent` override).
//!
//! The V1 judgement stream scores one tap or one LN tail. A held tick
//! adds combo only. Head misses, drops and repeated breaks can reset
//! combo without adding another accuracy result. Mode-specific scoring
//! and HUD values are handled by HubCalculator.

use crate::judge::{EventInner, GameplayEvent, ManiaJudge, DEFAULT_JUDGEMENT};

/// Accuracy points per judgement index (osu!mania.fs).
pub const ACCURACY_WEIGHTS: [f64; 6] = [1.0, 1.0, 2.0 / 3.0, 1.0 / 3.0, 1.0 / 6.0, 0.0];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScoreProcessor {
    pub judgement_counts: [usize; 6],
    pub points_scored: f64,
    pub max_possible_points: f64,
    pub current_combo: i32,
    pub best_combo: i32,
    pub combo_breaks: i32,
    pub max_possible_combo: i32,
}

impl ScoreProcessor {
    /// Only the MISS judgement breaks combo (osu!mania.fs BreaksCombo).
    pub fn breaks_combo(judgement: usize) -> bool {
        judgement == DEFAULT_JUDGEMENT
    }

    fn incr_combo(&mut self) {
        self.max_possible_combo += 1;
        self.current_combo += 1;
        self.best_combo = self.best_combo.max(self.current_combo);
    }

    fn break_combo(&mut self, would_have_increased: bool) {
        if would_have_increased {
            self.max_possible_combo += 1;
        }
        self.combo_breaks += 1;
        self.current_combo = 0;
    }

    fn score_points(&mut self, judgement: usize) {
        self.max_possible_points += 1.0;
        self.points_scored += ACCURACY_WEIGHTS[judgement];
        self.judgement_counts[judgement] += 1;
    }

    /// Consume a full event stream (order matters for combo).
    pub fn process(&mut self, judge: &ManiaJudge, events: &[GameplayEvent]) {
        for ev in events {
            match &ev.inner {
                EventInner::Hit { .. } | EventInner::Release { .. } => {
                    let judgement = judge
                        .judgement_of_event(ev)
                        .expect("hit/release events always carry a judgement");
                    self.score_points(judgement);
                    if Self::breaks_combo(judgement) {
                        self.break_combo(true);
                    } else {
                        self.incr_combo();
                    }
                }
                EventInner::Hold { missed, .. } => {
                    // V1 awards the object combo at the tail.
                    if *missed {
                        self.break_combo(true);
                    } else if judge.set != crate::judge::WindowSet::V1 {
                        self.incr_combo();
                    }
                }
                EventInner::HoldTick => self.incr_combo(),
                EventInner::DropHold => {
                    // Break without max-possible increment: the tail is
                    // still judged later.
                    self.break_combo(false);
                }
                EventInner::ComboBreak => self.break_combo(false),
                EventInner::RepeatDropHold | EventInner::RegrabHold | EventInner::GhostTap => {}
            }
        }
    }

    /// points / max possible, 1.0 when nothing was scored (prelude).
    pub fn accuracy(&self) -> f64 {
        if self.max_possible_points == 0.0 {
            1.0
        } else {
            self.points_scored / self.max_possible_points
        }
    }
}
