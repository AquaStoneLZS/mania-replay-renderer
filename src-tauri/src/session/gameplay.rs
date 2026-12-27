//! The common judgement prefix, visible notes and HUD for both drawing pipelines.

use std::collections::HashSet;

use super::{FrameParams, RenderSession};
use crate::gpu::scoreboard_draw as board;
use crate::judge::{EventInner, GameplayEvent, ManiaJudge, Processor};

/// All five sets are filled together and reused when the playhead moves.
#[derive(Default)]
pub(super) struct VisibleNotes {
    pub(super) hidden: HashSet<(usize, usize)>,
    pub(super) held: HashSet<(usize, usize)>,
    pub(super) reheld: HashSet<(usize, usize)>,
    pub(super) dropped: HashSet<(usize, usize)>,
    pub(super) missed: HashSet<(usize, usize)>,
}

/// Score and HUD history track the same prefix of the processor's events.
/// A rewind or a scoring rule change always resets them together.
pub(super) struct ScoreState {
    pub(super) hub: crate::hub::HubCalculator,
    pub(super) mode: crate::hub::ScoreMode,
    pub(super) meter_history: crate::gpu::score_meter::History,
    pub(super) consumed: usize,
    pub(super) last_now_rel: f32,
    pub(super) params: crate::hub::HubParams,
    pub(super) ranks: RankHistory,
    last_judgement: Option<(usize, f64)>,
}

impl ScoreState {
    pub(super) fn new(params: crate::hub::HubParams) -> Self {
        Self {
            hub: params.calculator(),
            mode: crate::hub::ScoreMode::V1,
            meter_history: Default::default(),
            consumed: 0,
            last_now_rel: f32::MIN,
            params,
            ranks: RankHistory::default(),
            last_judgement: None,
        }
    }

    fn reset_hub(&mut self) {
        self.hub = self.params.calculator();
        self.hub.set_mode(self.mode);
        self.consumed = 0;
        self.last_judgement = None;
        self.meter_history.clear();
    }

    fn update_meter(&mut self, judge: &ManiaJudge, rate: f32, ev: &GameplayEvent) {
        self.meter_history.push(ev, judge, rate);
        match &ev.inner {
            EventInner::Hit { .. } | EventInner::Release { .. } => {
                if let Some(j) = judge.judgement_of_event(ev) {
                    self.last_judgement = Some((j, ev.time as f64));
                }
            }
            // A hit on a hold head also flashes its judgement.
            EventInner::Hold { delta, missed, .. } if !*missed => {
                let j = judge.ms_to_judgement(*delta);
                self.last_judgement = Some((j, ev.time as f64));
            }
            _ => {}
        }
    }
}

#[derive(Default)]
pub(super) struct RankHistory {
    pub(super) changes: Vec<(f32, usize)>,
    index: usize,
}

impl RankHistory {
    fn reset(&mut self, index: usize) {
        self.changes.clear();
        self.index = index;
    }

    fn record(&mut self, at: f32, index: usize) {
        if index == self.index {
            return;
        }
        // A late judgement can arrive out of order. Merge all changes at
        // the same instant, including consecutive notes in a chord.
        let at = self.changes.last().map_or(at, |&(previous, _)| at.max(previous));
        match self.changes.last_mut() {
            Some((time, rank)) if *time == at => *rank = index,
            _ => self.changes.push((at, index)),
        }
        self.index = index;
    }
}

impl RenderSession {
    /// Shared per-frame prefix of both pipelines: judgement advance, the
    /// visible-row state sets, the pressed bitmask, and the frame params.
    pub(super) fn advance(&mut self, now_ms: f32) -> FrameParams {
        self.advance_rows(now_ms, None)
    }

    /// [`Self::advance`] with the judge's render sets filled for `rows`
    /// instead of the stable stage's visible rows (the lazer stage scrolls
    /// differently).
    pub(super) fn advance_rows(&mut self, now_ms: f32, rows: Option<(usize, usize)>) -> FrameParams {
        let now_rel = now_ms - self.now_offset_ms;
        self.advance_processor(now_rel, rows.is_some());
        let processor = self.processor.as_ref().unwrap();
        // Row-visit window shared with the renderer's loop (semantics:
        // sets are never queried outside it -- see judge::render_sets).
        // While the preview's rate slider is moving, the audio clock may
        // change before the session's judgement rate is rebuilt.
        let scroll_px_per_ms = self.scroll_px_per_ms * (self.rate / self.scroll_playback_rate);
        let hit = self.renderer.hit_position();
        let (start, end) = rows.unwrap_or_else(|| {
            (
                self.notes.first_visible_row(now_ms, scroll_px_per_ms, hit),
                self.notes.visible_end_row(now_ms, scroll_px_per_ms, self.renderer.horizon_units()),
            )
        });
        processor.render_sets(
            now_rel,
            start,
            end,
            &mut self.visible.hidden,
            &mut self.visible.held,
            &mut self.visible.reheld,
            &mut self.visible.dropped,
            &mut self.visible.missed,
        );
        // Binary search the last key event at/below now (events are
        // time-sorted); a linear walk would rescan the whole replay
        // history every frame.
        let idx = self
            .key_events
            .partition_point(|&(t, _)| (t as f32 - self.now_offset_ms) <= now_rel);
        let pressed = if idx > 0 { self.key_events[idx - 1].1 } else { 0 };
        self.consume_events(rows.is_some());

        let processor = self.processor.as_ref().unwrap();
        // lightingN flash clock: per-column elapsed since the last real
        // hit, on the processor's chart-relative axis (f32::MAX = none).
        let hit_elapsed_ms = processor
            .hit_elapsed(now_rel)
            .into_iter()
            .map(|e| e.unwrap_or(f32::MAX))
            .collect();
        // Lighting fade clocks: hold start/release + key release edges.
        let (since_hold_start_ms, since_hold_release_ms, since_key_release_ms) =
            processor.light_fx_elapsed(now_rel);
        FrameParams {
            now_ms,
            scroll_px_per_ms,
            pressed,
            hit_elapsed_ms,
            light_fx: crate::render::LightFx {
                since_hold_start_ms,
                since_hold_release_ms,
                since_key_release_ms,
            },
            hub: Some(self.frame_hud(now_rel, now_ms)),
            ..self.base_frame()
        }
    }

    fn advance_processor(&mut self, now_rel: f32, lazer: bool) {
        let rewind_tolerance = if lazer { 0.0 } else { crate::hub::REWIND_TOLERANCE_MS };
        if self.processor.is_none() || now_rel < self.score.last_now_rel - rewind_tolerance {
            // A reset V2 processor replays its original frame schedule in the shared update below.
            if !self.processor.as_mut().is_some_and(Processor::reset_v2) {
                let mut proc = Processor::new(
                    self.judge.clone(),
                    self.notes.clone(),
                    self.rate,
                    &self.key_events,
                );
                proc.update(now_rel);
                self.processor = Some(proc);
            }
            self.score.reset_hub();
            self.lazer.reset_judgements();
            let rank = self.select.data.as_ref().map_or(0, |data| board::live_index(&data.play_board, 0, &self.player_name));
            self.score.ranks.reset(rank);
            self.score.last_now_rel = now_rel;
        } else {
            // Consecutive small clock reversals must not add up to an
            // unbounded rewind past the already consumed judgements.
            self.score.last_now_rel = self.score.last_now_rel.max(now_rel);
        }
        let processor = self.processor.as_mut().unwrap();
        processor.update(now_rel);
    }

    fn consume_events(&mut self, record_hud: bool) {
        let processor = self.processor.as_ref().unwrap();
        let first = processor.first_note();
        for ev in &processor.events[self.score.consumed..] {
            self.score.update_meter(&self.judge, self.rate, ev);
            if record_hud && self.score.mode == crate::hub::ScoreMode::V1 {
                // Legacy hold ticks increase the highest combo between judgements.
                // Sample the last unjudged millisecond before applying the event,
                // so the lazer leaderboard sees the same peak after a seek.
                let relative = self.lazer.hud_events.last()
                    .map_or(f32::NEG_INFINITY, |last| last.time - self.now_offset_ms);
                if ev.time > relative {
                    self.score.hub.sample_combo(ev.time - 1.0);
                }
            }
            self.score.hub.apply(&self.judge, ev);
            if record_hud {
                self.lazer.record_hud(&self.judge, &self.score.hub, ev, first, self.now_offset_ms);
            }
            if let Some(data) = self.select.data.as_ref().filter(|d| !d.play_board.is_empty()) {
                let live = self.score.hub.snapshot().score.round() as i64;
                let index = board::live_index(&data.play_board, live, &self.player_name);
                self.score.ranks.record(ev.time + self.now_offset_ms, index);
            }
        }
        self.score.consumed = processor.events.len();
    }

    fn frame_hud(&mut self, now_rel: f32, now_ms: f32) -> crate::hub::HubSnapshot {
        // Fold hold ticks into max_combo before taking the snapshot.
        let disp = self.score.hub.display(now_rel);
        let mut snap = self.score.hub.snapshot();
        snap.judgement = self.score.last_judgement.map(|(idx, t)| (idx, now_rel - t as f32));
        snap.display = Some(disp);
        snap.first_hit_ms = self.first_hit_ms;
        snap.last_hit_ms = self.last_hit_ms;
        snap.progress_bar = self.progress_bar;
        snap.mod_icons = self.mod_icons.clone();
        snap.gameplay_elapsed_ms = self.video_elapsed_ms(now_ms);
        snap
    }

    /// Rebuild windows, score and HUD history without changing the play clock.
    pub fn set_score_mode(&mut self, mode: &str) -> Result<(), String> {
        let (set, hub_mode) = match mode {
            "v1" => (crate::judge::WindowSet::V1, crate::hub::ScoreMode::V1),
            "v2" => (crate::judge::WindowSet::ScoreV2, crate::hub::ScoreMode::V2),
            "lazer" | "v3" => (crate::judge::WindowSet::Lazer, crate::hub::ScoreMode::Lazer),
            other => {
                return Err(format!("unknown score mode: {other}"))
            }
        };
        if self.score.mode == hub_mode && self.judge.set == set {
            return Ok(());
        }
        let mut judge = ManiaJudge::create_with(self.judge.od, self.judge.mode, set)
            .map_err(|e| format!("judge: {e}"))?;
        judge.set_rate(self.rate);
        // Keep drain and recompute the mod multiplier for the chosen ruleset.
        let mut pre = Processor::new(judge.clone(), self.notes.clone(), self.rate, &self.key_events);
        pre.process_entire();
        if let Some(counts) = self.lazer.recorded_counts {
            judge.reconcile_lazer_tails(&pre.events, counts);
        }
        self.score.params = crate::hub::HubParams::from_events(
            &judge,
            &pre.events,
            self.notes.keys,
            self.score.params.drain_rate,
            crate::hub::mod_multiplier(self.mods.hub_mods(hub_mode)),
        );
        self.judge = judge;
        self.score.mode = hub_mode;
        self.lazer.cancel_tiles();
        self.score.reset_hub();
        self.processor = None;
        self.score.last_now_rel = f32::NEG_INFINITY;
        // Rebuild the results curve from the new scoring mode on the next results frame.
        self.results_curve = None;
        if self.lazer.scene.is_some() {
            self.lazer.completed_at = self.last_judgement_ms();
        }
        Ok(())
    }

    /// Audio and the results transition both need the last judgement
    /// without seeking the interactive playhead.
    pub(super) fn complete_judgements(&self) -> Processor {
        let mut all = Processor::new(self.judge.clone(), self.notes.clone(), self.rate, &self.key_events);
        all.update(f32::MAX / 4.0);
        all
    }

    /// The chart time of the replay's last judgement under the current
    /// judge: lazer's score completes once every judgement is applied.
    pub(super) fn last_judgement_ms(&self) -> Option<f64> {
        let all = self.complete_judgements();
        all.events.iter().map(|e| e.time).reduce(f32::max).map(|t| f64::from(t + self.now_offset_ms))
    }

    /// Current rendered state for native/WebView fixture comparisons.
    pub fn render_state(&self) -> serde_json::Value {
        let snapshot = self.score.hub.snapshot();
        let judgements: Vec<_> = self.processor.iter().flat_map(|p| &p.events)
            .filter_map(|ev| {
                self.judge.judgement_of_event(ev)
                    .map(|grade| (ev.time, ev.column, grade))
            })
            .collect();
        serde_json::json!({
            "score": snapshot.score.round() as i64,
            "accuracy": snapshot.acc,
            "combo": snapshot.combo,
            "max_combo": snapshot.max_combo,
            "counts": snapshot.counts,
            "last_judgement": self.score.last_judgement,
            "board_index": self.score.ranks.index,
            "board_changes": self.score.ranks.changes,
            "judgements": judgements,
            "full_combo": self.full_combo,
            "silver": self.silver_grade,
            "play_start_ms": self.play_start_ms,
            "skip": self.skip.map(|skip| serde_json::json!({ "target": skip.target_ms, "jump": skip.jump })),
        })
    }
}
