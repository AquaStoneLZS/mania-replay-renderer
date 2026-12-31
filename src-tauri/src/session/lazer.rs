//! The lazer scene and its frame histories. CPU and GPU consume the same quads.

use std::collections::HashMap;

use super::{AspectRatio, FrameParams, RenderSession, black_background};
use crate::judge::{EventInner, GameplayEvent, ManiaJudge, Processor};
use crate::osr::Replay;
use crate::osu::Beatmap;

/// Match the input chosen by the active judge. Only the key-only V2
/// fallback merges edges into a sorted schedule (judge/v2.rs).
pub(super) fn animation_frames<'a>(
    set: crate::judge::WindowSet, polls: &'a [(i64, u16)], edges: &'a [(i64, u16)],
) -> std::borrow::Cow<'a, [(i64, u16)]> {
    use crate::judge::WindowSet;
    if set != WindowSet::Lazer && !polls.is_empty() {
        return polls.into();
    }
    if set == WindowSet::ScoreV2 && !edges.is_sorted_by_key(|f| f.0) {
        let mut ordered = edges.to_vec();
        ordered.sort_by_key(|f| f.0);
        return ordered.into();
    }
    edges.into()
}

/// The lazer gameplay scene and what it keeps between frames.
pub(super) struct LazerState {
    pub(super) scene: Option<crate::lazer_play::LazerPlay>,
    pub(super) chart_text: String,
    /// Hold note states from the judge's events, keyed (head row, column).
    holds: HashMap<(usize, usize), crate::lazer_play::HoldState>,
    /// When each hold was held, keyed as `holds`.
    intervals: HashMap<(usize, usize), Vec<(f64, f64)>>,
    /// The judgements the lazer stage displays, by time.
    results: Vec<crate::lazer_play::judgement::LazerResult>,
    pub(super) hud_events: Vec<crate::lazer_play::hud::HudEvent>,
    pp_difficulty: Option<crate::lazer_play::difficulty::Difficulty>,
    pp_mods: crate::lazer_play::hud::performance::Mods,
    pub(super) recorded_counts: Option<[u32; 6]>,
    pub(super) score_multiplier: Option<f64>,
    pub(super) hud_canvas: [f32; 2],
    /// The hold each column is on (head row), for drop/regrab events.
    current: Vec<Option<usize>>,
    /// Judge events already folded into `holds`.
    consumed: usize,
    pub(super) quads: Vec<crate::gpu::quad::Quad>,
    pub(super) blur_layers: Vec<crate::gpu::quad::BlurLayer>,
    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) stage: std::ops::Range<usize>,
    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) pending: Option<crate::render::lazer_cpu::tiles::Plan>,
    /// Whether the prepared GPU frame uses the lazer quad buffers.
    pub(super) drawn: bool,
    /// A lazer replay (its own skip is not recorded).
    pub(super) lazer_replay: bool,
    /// When the replay's last judgement lands (lazer
    /// `ScoreProcessor.HasCompleted`), chart ms.
    pub(super) completed_at: Option<f64>,
    /// Song select's carousel simulation, kept between frames.
    pub(super) select_cache: Option<crate::lazer_play::select::carousel::Carousel>,
    pub(super) select_actions: Vec<crate::intro::Action>,
}

impl LazerState {
    pub(super) fn new(chart_text: &str, replay: Option<&Replay>, rate: f32) -> Self {
        LazerState {
            scene: None,
            chart_text: chart_text.to_string(),
            holds: HashMap::new(),
            intervals: HashMap::new(),
            results: Vec::new(),
            hud_events: Vec::new(),
            pp_difficulty: None,
            pp_mods: crate::lazer_play::hud::performance::Mods::from_replay(replay, f64::from(rate)),
            recorded_counts: replay.and_then(Replay::lazer_counts),
            score_multiplier: replay.and_then(Replay::lazer_score_multiplier),
            hud_canvas: AspectRatio::default().canvas(),
            current: Vec::new(),
            consumed: 0,
            quads: Vec::new(),
            blur_layers: Vec::new(),
            #[cfg(any(target_arch = "wasm32", test))]
            stage: 0..0,
            #[cfg(any(target_arch = "wasm32", test))]
            pending: None,
            drawn: false,
            lazer_replay: replay.is_some_and(|r| r.score_info_json.is_some()),
            completed_at: None,
            select_cache: None,
            select_actions: Vec::new(),
        }
    }

    pub(super) fn cancel_tiles(&mut self) {
        #[cfg(any(target_arch = "wasm32", test))]
        {
            self.pending = None;
        }
    }

    pub(super) fn reset_judgements(&mut self) {
        self.cancel_tiles();
        self.holds.clear();
        self.intervals.clear();
        self.results.clear();
        self.hud_events.clear();
        self.current.clear();
        self.consumed = 0;
    }

    pub(super) fn record_hud(
        &mut self,
        judge: &ManiaJudge,
        hub: &crate::hub::HubCalculator,
        ev: &GameplayEvent,
        first: f32,
        offset: f32,
    ) {
        let values = hub.snapshot();
        let pp = self.pp_difficulty.as_ref().and_then(|difficulty| {
            judge.judgement_of_event(ev)?;
            let end = crate::lazer_play::hud::performance::judgement_end(ev, first)?;
            self.pp_mods.target(difficulty, end, values.counts)
        });
        let events = &mut self.hud_events;
        let time = ev.time + offset;
        // The judgement queue defines update order for the bindables.
        let time = events.last().map_or(time, |last| last.time.max(time));
        events.push(crate::lazer_play::hud::HudEvent {
            time,
            values,
            accuracy_bounds: hub.accuracy_bounds(),
            judgement: ev.clone(),
            pp,
        });
    }

    /// Folds new judge events into the hold note states.
    fn index_holds(&mut self, processor: &Processor, notes: &crate::judge::NoteData, judge: &ManiaJudge) {
        use crate::judge::NoteCell;
        let first = processor.first_note();
        self.current.resize(notes.keys, None);
        for ev in &processor.events[self.consumed.min(processor.events.len())..] {
            let t = f64::from(ev.time + first);
            let k = ev.column;
            // Scoring follows the replay: the judge's grades, best first.
            if let Some(grade) = judge.judgement_of_event(ev) {
                let result = crate::lazer_play::judgement::LazerResult { time: t, column: k, result: 5 - grade.min(5) };
                let at = self.results.partition_point(|r| r.time <= t);
                self.results.insert(at, result);
            }
            match ev.inner {
                EventInner::Hold { missed: false, head_time, .. } => {
                    if let Some(head) = row_at(notes, head_time + first, k, NoteCell::HoldHead) {
                        self.current[k] = Some(head);
                        self.holds.entry((head, k)).or_default().holding_since = Some(t);
                        self.intervals.entry((head, k)).or_default().push((t, f64::INFINITY));
                    }
                }
                EventInner::RegrabHold => {
                    if let Some(head) = self.current[k] {
                        self.holds.entry((head, k)).or_default().holding_since = Some(t);
                        self.intervals.entry((head, k)).or_default().push((t, f64::INFINITY));
                    }
                }
                EventInner::DropHold | EventInner::RepeatDropHold => {
                    if let Some(head) = self.current[k] {
                        close_interval(&mut self.intervals, (head, k), t);
                        let state = self.holds.entry((head, k)).or_default();
                        if state.drop.is_none() && t > f64::from(notes.rows[head].time) {
                            state.drop = Some(t);
                        }
                    }
                }
                EventInner::Release { tail_time, missed, .. } => {
                    let head = row_at(notes, tail_time + first, k, NoteCell::HoldTail).and_then(|tail| {
                        (0..=tail).rev().find(|&i| {
                            notes.rows[i].cells[k] == NoteCell::HoldHead && notes.tail_row[i][k] == tail as i32
                        })
                    });
                    if let Some(head) = head {
                        close_interval(&mut self.intervals, (head, k), t);
                        self.holds.entry((head, k)).or_default().settle = Some((t, missed));
                        if self.current[k] == Some(head) {
                            self.current[k] = None;
                        }
                    }
                }
                _ => {}
            }
        }
        self.consumed = processor.events.len();
    }
}

/// Ends a hold's open holding interval at `t`.
fn close_interval(intervals: &mut HashMap<(usize, usize), Vec<(f64, f64)>>, key: (usize, usize), t: f64) {
    if let Some(last) = intervals.get_mut(&key).and_then(|v| v.last_mut()) {
        if last.1.is_infinite() {
            last.1 = t;
        }
    }
}

/// The row at `time` in column `k` holding `cell`.
fn row_at(notes: &crate::judge::NoteData, time: f32, k: usize, cell: crate::judge::NoteCell) -> Option<usize> {
    let mut i = notes.rows.partition_point(|r| r.time < time);
    while i < notes.rows.len() && notes.rows[i].time == time {
        if notes.rows[i].cells.get(k) == Some(&cell) {
            return Some(i);
        }
        i += 1;
    }
    None
}

impl RenderSession {
    /// The preview requests a fresh scene on re-entry. Keep the chart,
    /// replay and intro edits, but retire all scene-owned resources now.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn release_lazer_preview(&mut self) {
        let lazer = &mut self.lazer;
        lazer.scene = None;
        lazer.select_cache = None;
        lazer.pp_difficulty = None;
        lazer.completed_at = None;
        lazer.reset_judgements();
        lazer.quads = Vec::new();
        lazer.blur_layers = Vec::new();
        lazer.stage = 0..0;
        lazer.drawn = false;
        self.gpu_skin.lazer.clear_preview();
    }

    /// Sets the lazer gameplay scene (its skin and settings resolved by the
    /// native side).
    pub fn set_lazer_scene(&mut self, mut spec: crate::lazer_play::SceneSpec) -> Result<(), String> {
        if spec.stage.columns.len() != self.notes.keys {
            return Err(format!("lazer scene: {} columns for a {}K chart", spec.stage.columns.len(), self.notes.keys));
        }
        let chart = Beatmap::parse(&self.lazer.chart_text).map_err(|e| format!("chart: {e}"))?;
        let new_difficulty = spec.hud.uses_pp() && self.lazer.pp_difficulty.is_none();
        if new_difficulty && self.score.consumed > 0 {
            // Rebuild the judgement history if a skin adds a PP counter
            // after a frame was already prepared.
            self.score.last_now_rel = f32::INFINITY;
        }
        if new_difficulty {
            self.lazer.pp_difficulty = Some(crate::lazer_play::difficulty::Difficulty::new(
                &chart, self.lazer.pp_mods.rate,
            ));
        }
        self.lazer.cancel_tiles();
        let assets = self.gpu_skin.load_lazer_assets(&mut spec);
        // Key presses stay in their recorded columns (Mirror and Random
        // move the notes only, as the judge does).
        let mut scene = crate::lazer_play::LazerPlay::new(
            spec,
            assets,
            &chart,
            &self.lazer.chart_text,
            f64::from(self.rate),
            &animation_frames(self.judge.set, &self.stable_frames, &self.key_events),
            self.score.params.drain_rate,
        );
        if let Some(brightness) = self.bg_brightness {
            scene.set_bg_brightness(brightness);
        }
        scene.set_surface(self.aspect.canvas());
        self.lazer.scene = Some(scene);
        self.update_lazer_scroll();
        self.lazer.completed_at = self.last_judgement_ms();
        self.apply_play_timing();
        Ok(())
    }

    /// Both pipelines use the same gameplay commands. The results fade
    /// requests only the player's layers, without the background stack.
    pub(super) fn collect_lazer_play_frame(&mut self, now_ms: f32, background: bool) -> FrameParams {
        // A final-score query consumes judgements without recording HUD
        // events. The suspended player still needs them during its fade.
        if self.lazer.hud_events.len() < self.score.consumed {
            self.score.last_now_rel = f32::INFINITY;
        }
        let rows = self.lazer.scene.as_ref().map_or((0, 0), |scene| scene.visible_rows(&self.notes, f64::from(now_ms)));
        // Keep animating at now_ms, but stop judging at the results push.
        // Otherwise lazer_final rewinds from each fade frame to the push
        // and discards the HUD history we just built.
        let judge_ms = if background { now_ms } else { self.duration_ms() };
        let params = self.advance_rows(judge_ms, Some(rows));
        if let Some(processor) = &self.processor {
            self.lazer.index_holds(processor, &self.notes, &self.judge);
        }
        let late_window = self.processor.as_ref().map_or(0.0, |p| f64::from(p.late_note_window()));
        let (skip, start, rate) = (self.skip, f64::from(self.play_start_ms), f64::from(self.rate));
        let clock = crate::lazer_play::skip_overlay::PlayClock { start, rate, skip };
        let RenderSession { notes, visible, lazer, .. } = self;
        let judged = crate::lazer_play::Judged {
            hidden: &visible.hidden,
            held: &visible.held,
            reheld: &visible.reheld,
            missed: &visible.missed,
            late_window,
            holds: &lazer.holds,
            intervals: &lazer.intervals,
            results: &lazer.results,
            events: &lazer.hud_events,
            completed: lazer.completed_at,
        };
        lazer.quads.clear();
        lazer.blur_layers.clear();
        #[cfg(any(target_arch = "wasm32", test))]
        {
            lazer.stage = 0..0;
        }
        if let Some(scene) = lazer.scene.as_ref() {
            if background {
                scene.draw_background(
                    &mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas,
                    f64::from(now_ms), lazer.completed_at, &clock,
                );
            }
            let under = lazer.quads.len();
            scene.draw(
                &mut lazer.quads, crate::gpu::SLOT_WHITE, notes, f64::from(now_ms), &judged,
                self.renderer.lane_overrides(),
            );
            #[cfg(any(target_arch = "wasm32", test))]
            {
                lazer.stage = under..lazer.quads.len();
            }
            let frame = crate::lazer_play::hud::legacy::Frame {
                now: f64::from(now_ms),
                play_start: f64::from(self.play_start_ms),
                first_hit: f64::from(self.first_hit_ms),
                last_hit: f64::from(self.last_hit_ms),
                events: &lazer.hud_events,
                snapshot: params.hub.as_ref(),
                player: &self.player_name,
                judge: &self.judge,
                score_mode: self.score.mode,
                rate: self.rate,
                health_rules: scene.health_rules,
                completed: lazer.completed_at,
                pp_available: lazer.pp_difficulty.as_ref()
                    .is_some_and(|difficulty| !difficulty.timed_attributes().is_empty()),
                clock,
                no_fail: self.mods.has(crate::mods::bits::NO_FAIL),
                breaks: scene.breaks(),
            };
            let (lowest_top, hud_alpha) = scene.draw_hud(&mut lazer.quads, crate::gpu::SLOT_WHITE, lazer.hud_canvas, frame);
            // `ModHidden.AdjustRank` (mania's FadeIn derives from it) and
            // `ModFlashlight.AdjustRank`.
            use crate::mods::bits::{FADE_IN, FLASHLIGHT, HIDDEN};
            let progress = crate::lazer_play::break_overlay::Progress::at(
                params.hub.as_ref(), self.mods.has(HIDDEN | FLASHLIGHT | FADE_IN),
            );
            scene.draw_break(
                &mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas, f64::from(now_ms), &progress,
            );
            scene.draw_skip(
                &mut lazer.quads, crate::gpu::SLOT_WHITE, lazer.hud_canvas, f64::from(now_ms), &clock, lazer.completed_at,
            );
            // The HUD's mod display; the replay player's own overlay is
            // not drawn, so the render looks like a local play.
            scene.draw_replay(
                &mut lazer.quads, crate::gpu::SLOT_WHITE, lazer.hud_canvas, clock.real(f64::from(now_ms)), lowest_top, hud_alpha,
            );
            // The PlayerLoader under the entering player; without
            // one, song select's fade over the start of gameplay.
            let real = clock.real(f64::from(now_ms));
            #[cfg(any(target_arch = "wasm32", test))]
            let before_loader = lazer.quads.len();
            scene.draw_loader_exit(&mut lazer.quads, crate::gpu::SLOT_WHITE, lazer.hud_canvas, real, under);
            // The loader may insert its own commands before the player.
            #[cfg(any(target_arch = "wasm32", test))]
            if before_loader != lazer.quads.len() {
                lazer.stage = 0..0;
            }
            let loader = scene.spec().select.as_ref().is_some_and(|s| s.loader.is_some());
            if !loader && scene.spec().select.is_some() && (0.0..crate::lazer_play::select::timeline::EXIT_MS).contains(&real) {
                let rate = f64::from(self.rate);
                let t = crate::lazer_play::select::timeline::confirm(rate) + clock.real(f64::from(now_ms));
                scene.draw_select(&mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas,
                    &lazer.select_actions, &mut lazer.select_cache, t, rate);
            }
        }
        params
    }

    pub(super) fn render_lazer_play_frame(&mut self, now_ms: f32, background: bool) {
        self.collect_lazer_play_frame(now_ms, background);
        self.finish_lazer_frame_gpu();
    }

    /// lazer's song select; `now_ms` runs up to 0 at play start.
    pub(super) fn render_lazer_select_frame(&mut self, now_ms: f32) {
        let rate = f64::from(self.rate);
        let t = crate::lazer_play::select::timeline::real(f64::from(now_ms) + f64::from(self.intro_ms()), rate);
        let lazer = &mut self.lazer;
        lazer.quads.clear();
        lazer.blur_layers.clear();
        if let Some(scene) = lazer.scene.as_ref() {
            scene.draw_select(&mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas,
                &lazer.select_actions, &mut lazer.select_cache, t, rate);
        }
        self.finish_lazer_frame_gpu();
    }

    /// lazer's results screen; `ms` is chart ms since the push.
    pub(super) fn render_lazer_results_frame(&mut self, ms: f32) {
        let rate = f64::from(self.rate);
        let r = f64::from(ms) / rate;
        let play_end = f64::from(self.duration_ms());
        // `Player.OnSuspending` → `fadeOut`: the suspended player fades out
        // over 250 ms under the results screen, its clock running on.
        let fade = crate::lazer_play::select::results::PLAYER_FADE_OUT;
        let player = if r < fade {
            self.render_lazer_play_frame((play_end + r * rate) as f32, false);
            let alpha = 1.0 - (r / fade) as f32;
            std::mem::take(&mut self.lazer.quads).into_iter().map(|mut q| {
                q.colours.iter_mut().for_each(|c| c[3] *= alpha);
                if let Some(mask) = &mut q.mask {
                    mask.border_colour[3] *= alpha;
                }
                q
            }).collect()
        } else {
            self.lazer.blur_layers.clear();
            Vec::new()
        };
        let fin = self.lazer_final();
        // The toolbar's clock runs on through song select, the loader and
        // the played video; the track plays on from the play's end.
        let clock = crate::lazer_play::skip_overlay::PlayClock { start: f64::from(self.play_start_ms), rate, skip: self.skip };
        let toolbar = crate::lazer_play::select::timeline::real(f64::from(self.intro_ms()), rate) + clock.real(play_end) + r;
        let preview = self.lazer_select().map_or(0.0, |s| s.preview_ms);
        let beat = (play_end + r * rate - preview) / rate;
        let lazer = &mut self.lazer;
        lazer.quads.clear();
        if let Some(scene) = lazer.scene.as_mut() {
            self.gpu_skin.load_lazer_rank(fin.rank, scene.assets_mut());
            scene.draw_results(
                &mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas, &fin, r, toolbar, beat, player,
            );
        }
        self.finish_lazer_frame_gpu();
    }

    fn finish_lazer_frame_gpu(&mut self) {
        self.lazer.drawn = true;
        // A black sprite backs all lazer quads. The static layer determines
        // the target size, and only needs rebuilding if that size changed.
        self.gpu_draw_list.clear();
        self.gpu_draw_list.push(black_background(self.aspect.width() as f32));
        let size = self.render_size();
        if !self.renderer.cached_static_layer().is_some_and(|(_, w, h, _)| [w, h] == size) {
            self.select_static_layer();
        }
    }

    /// The replay's final score for lazer's results screen, judged to the
    /// end of the play.
    pub(super) fn lazer_final(&mut self) -> crate::lazer_play::select::results::Final {
        use crate::mods::bits::{FADE_IN, FLASHLIGHT, HIDDEN};
        let end = self.duration_ms();
        if self.processor.is_none() || self.score.last_now_rel != end - self.now_offset_ms {
            self.advance(end);
        }
        let snap = self.score.hub.snapshot();
        let rank = crate::lazer_play::break_overlay::rank(snap.acc, &snap.counts, self.mods.has(HIDDEN | FLASHLIGHT | FADE_IN));
        let stars = self.lazer_select().and_then(|s| s.results.as_ref()).map_or(0.0, |r| r.stars);
        crate::lazer_play::select::results::Final {
            score: snap.score.round() as i64,
            accuracy: snap.acc,
            max_combo: snap.max_combo.max(0) as u32,
            counts: snap.counts,
            rank,
            pp: Some(self.lazer.pp_mods.final_performance(stars, snap.counts)),
        }
    }
}
