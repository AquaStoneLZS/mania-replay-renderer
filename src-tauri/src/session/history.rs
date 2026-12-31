//! Read-only queries over the judgement pass used for score parameters.

use std::sync::OnceLock;

use super::RenderSession;
use crate::hub::HubSnapshot;
use crate::judge::{GameplayEvent, Processor};

#[derive(Default)]
pub(super) struct History {
    events: Vec<GameplayEvent>,
    gates: Vec<f32>,
    final_score: OnceLock<HubSnapshot>,
    scores: OnceLock<Vec<Values>>,
    objects: OnceLock<Vec<(usize, usize)>>,
}

// No display animations, image slots or HP curves in the optional seek index.
struct Values {
    score: f64,
    acc: f64,
    hp: f64,
    combo: i32,
    max_combo: i32,
    counts: [u32; 6],
}

impl History {
    pub(super) fn from_processor(processor: Processor) -> Self {
        let (events, gates) = processor.into_timed_events();
        Self { events, gates, ..Self::default() }
    }
}

impl RenderSession {
    /// Full replay in processor order. Event times are relative to first_hit_ms.
    pub fn judgement_events(&self) -> &[GameplayEvent] {
        &self.history.events
    }

    fn prefix_at(&self, chart_ms: f32) -> usize {
        let relative = chart_ms - self.now_offset_ms;
        self.history.gates.partition_point(|&gate| gate <= relative)
    }

    /// Events first visible in (after_ms, through_ms] on the chart clock.
    /// Adjacent ranges concatenate even for simultaneous or backwards polls.
    pub fn events_between(&self, after_ms: f32, through_ms: f32) -> &[GameplayEvent] {
        let end = self.prefix_at(through_ms);
        &self.history.events[self.prefix_at(after_ms).min(end)..end]
    }

    /// Most recent transition of the original chart object, including hold
    /// drops, regrabs and releases. None before its first event.
    pub fn object_event_at(&self, object_id: usize, chart_ms: f32) -> Option<&GameplayEvent> {
        let index = self.history.objects.get_or_init(|| {
            let mut index: Vec<_> = self.judgement_events().iter().enumerate().filter_map(|(i, ev)| {
                Some((self.notes.object_id(ev.object_row?, ev.column), i))
            }).collect();
            index.sort_unstable();
            index
        });
        let key = (object_id, self.prefix_at(chart_ms));
        let end = index.partition_point(|&entry| entry < key);
        let &(id, i) = index.get(end.checked_sub(1)?)?;
        (id == object_id).then(|| &self.history.events[i])
    }

    fn history_hub(&self) -> crate::hub::HubCalculator {
        let mut hub = self.score.params.calculator();
        hub.set_mode(self.score.mode);
        hub
    }

    /// Numeric score of the displayed prefix, without HUD interpolation.
    pub fn current_score(&self) -> HubSnapshot {
        if self.score.selecting || self.processor.is_none() {
            self.history_hub().snapshot()
        } else {
            self.score.hub.snapshot()
        }
    }

    /// Absolute chart milliseconds, with the same f32 subtraction as playback.
    pub fn score_at(&self, chart_ms: f32) -> HubSnapshot {
        let Some(i) = self.prefix_at(chart_ms).checked_sub(1) else {
            return self.history_hub().snapshot();
        };
        let values = self.history.scores.get_or_init(|| {
            let mut hub = self.history_hub();
            let values = self.judgement_events().iter().map(|event| {
                hub.apply(&self.judge, event);
                let HubSnapshot { score, acc, hp, combo, max_combo, counts, .. } = hub.snapshot();
                Values { score, acc, hp, combo, max_combo, counts }
            }).collect();
            let _ = self.history.final_score.set(hub.snapshot());
            values
        });
        let Values { score, acc, hp, combo, max_combo, counts } = values[i];
        HubSnapshot { score, acc, hp, combo, max_combo, counts, ..Default::default() }
    }

    /// The common results-only path never needs the per-event score index.
    pub fn final_score(&self) -> HubSnapshot {
        self.history.final_score.get_or_init(|| {
            let mut hub = self.history_hub();
            for ev in self.judgement_events() {
                hub.apply(&self.judge, ev);
            }
            hub.snapshot()
        }).clone()
    }
}
