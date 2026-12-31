//! Stable draw lists, including the gameplay probe used to trim the tail.

use super::{FrameParams, RenderSession, SceneFrame, black_background};
use crate::gpu::scoreboard_draw as board;
use crate::skin::ElementKind;

impl RenderSession {
    pub(super) fn prepare_gpu_stable(&mut self, frame: SceneFrame) {
        match frame {
            SceneFrame::Select(ms) => self.render_select_frame(ms),
            SceneFrame::Play(ms) => {
                self.render_play_frame(ms);
                if let Some(countdown) = self.opening.countdown {
                    countdown.draw(&mut self.gpu_draw_list, &self.gpu_skin, ms, self.aspect.width() as f32);
                }
                let (now, start, rate) = (f64::from(ms), f64::from(self.play_start_ms), f64::from(self.rate));
                if let Some(skip) = self.skip {
                    skip.draw_button(&mut self.gpu_draw_list, &self.gpu_skin, now, start, rate, self.aspect.width() as f32);
                }
                if !self.gpu_skin.tosu.as_ref().is_some_and(|hud| hud.hide_leaderboard) {
                    self.draw_scoreboard(ms);
                }
                self.blend_select_exit(ms);
                if let Some(skip) = self.skip {
                    skip.draw_flash(&mut self.gpu_draw_list, now, start, rate, self.aspect.width() as f32);
                }
            }
            SceneFrame::Results(ms) => self.render_results_frame(ms),
        }
    }

    fn build_select_layer(&self, list: &mut Vec<crate::gpu::Sprite>, t: f32) {
        let empty = crate::gpu::songselect_draw::SsData::default();
        let (bg, data) = match self.select.data.as_ref() {
            Some(data) => (self.gpu_skin.meta_dynamic("__bg__").map(|m| (m, m.w, m.h)), data),
            None => (None, &empty),
        };
        let target = data.diffs.iter().position(|diff| diff.selected).unwrap_or(0);
        let selection = crate::intro::Selection::at(t, target, &self.select.actions);
        crate::gpu::songselect_draw::build_interactive_draw_list(
            list,
            &self.gpu_skin,
            self.aspect.width() as f32,
            1080.0,
            bg,
            data,
            t,
            selection,
            &self.select.actions,
        );
    }

    fn render_select_frame(&mut self, now_ms: f32) {
        let mut list = std::mem::take(&mut self.gpu_draw_list);
        self.build_select_layer(&mut list, now_ms + crate::gpu::songselect_draw::c::CONFIRM_MS);
        self.gpu_draw_list = list;
        self.select_static_layer();
    }

    fn blend_select_exit(&mut self, now_ms: f32) {
        use crate::gpu::songselect_draw::c;
        let elapsed = self.video_elapsed_ms(now_ms);
        if !(0.0..c::TRANSITION_MS).contains(&elapsed) {
            return;
        }
        let mut overlay = std::mem::take(&mut self.select.overlay);
        self.build_select_layer(&mut overlay, c::CONFIRM_MS + elapsed);
        let reveal = crate::intro::play_reveal(elapsed);
        for sprite in &mut self.gpu_draw_list {
            sprite.tint = sprite.tint.map(|channel| channel * reveal);
        }
        // Select's background and dim go under play. Its retiring UI goes over play.
        let [bg, dim, ui @ ..] = overlay.as_slice() else { unreachable!("select background") };
        self.gpu_draw_list.splice(..0, [bg.clone(), dim.clone()]);
        self.gpu_draw_list.extend_from_slice(ui);
        self.select.overlay = overlay;
    }

    fn build_stage(&mut self, params: &FrameParams) -> usize {
        let visible = &self.visible;
        crate::gpu::build_frame_draw_list(
            &mut self.gpu_draw_list,
            &self.gpu_skin,
            &self.notes,
            &visible.hidden,
            &visible.held,
            &visible.reheld,
            &visible.dropped,
            &visible.missed,
            params,
            self.gpu_tier,
        )
    }

    pub(super) fn tail_fade_end_ms(&self) -> f32 {
        self.last_hit_ms
            + crate::gpu::results_draw::c::TAIL_HOLD_MS
            + crate::gpu::results_draw::c::TAIL_FADE_MS
    }

    /// Reuse the actual stage draw list so the tail probe sees long notes,
    /// speed changes and missed notes at the same positions as playback.
    pub(super) fn notes_on_screen(&mut self, now_ms: f32) -> bool {
        if now_ms > self.tail_fade_end_ms() {
            return false;
        }
        let mut params = self.advance(now_ms);
        params.hub = None;
        self.build_stage(&params) > 0
    }

    fn render_play_frame(&mut self, now_ms: f32) {
        let params = self.advance(now_ms);
        let tail_fade_end = self.tail_fade_end_ms();
        let width = params.canvas_w as f32;
        let tail_fade_start = tail_fade_end - crate::gpu::results_draw::c::TAIL_FADE_MS;
        if now_ms > tail_fade_end {
            // After the crossfade only the undimmed beatmap background remains.
            self.gpu_draw_list.clear();
            let bg = self.background_sprite(width).unwrap_or_else(|| black_background(width));
            self.gpu_draw_list.push(bg);
        } else {
            self.build_stage(&params);
            if self.gpu_tier == crate::gpu::GPU_TIER_FULL {
                if let Some(hud) = &self.gpu_skin.tosu {
                    hud.draw(&mut self.gpu_draw_list, &params, &self.score.meter_history,
                        now_ms - self.now_offset_ms, self.rate);
                }
                if !self.gpu_skin.tosu.as_ref().is_some_and(|hud| hud.replaces_meter()) {
                    self.draw_meter(now_ms, width);
                }
            }
            if now_ms > tail_fade_start {
                let f = 1.0 - (now_ms - tail_fade_start) / (tail_fade_end - tail_fade_start);
                if let Some(bg) = self.background_sprite(width) {
                    self.gpu_draw_list.insert(0, bg);
                }
                // The first layer always stays opaque, even without a beatmap image.
                for sprite in self.gpu_draw_list.iter_mut().skip(1) {
                    sprite.tint = sprite.tint.map(|channel| f * channel);
                }
            }
        }
        self.renderer.static_layer_rgba(&params);
    }

    fn draw_meter(&mut self, now_ms: f32, width: f32) {
        let arrow = self.gpu_skin
            .meta(&crate::skin::ElementKind::EditorRateArrow)
            .filter(|m| m.decoded)
            .map(|m| {
                let density = if m.is2x { 2.0 } else { 1.0 };
                crate::gpu::score_meter::ArrowTexture {
                    slot: m.slot, w: m.w as f32 / density, h: m.h as f32 / density,
                }
            });
        self.score.meter_history.draw(
            &mut self.gpu_draw_list, self.meter_mode, self.meter_size,
            now_ms - self.now_offset_ms, &self.judge, arrow, width,
        );
    }

    fn background_sprite(&self, width: f32) -> Option<crate::gpu::Sprite> {
        let meta = self.gpu_skin.meta_dynamic("__bg__").filter(|m| m.decoded && m.w > 0 && m.h > 0)?;
        let (bw, bh) = (meta.w as f32, meta.h as f32);
        let cover = (width / bw).max(1080.0 / bh);
        Some(crate::gpu::Sprite {
            tex: meta.slot,
            tint: [1.0, 1.0, 1.0, 1.0],
            dst: [(width - bw * cover) / 2.0, (1080.0 - bh * cover) / 2.0, bw * cover, bh * cover],
            uv: [0.0, 0.0, 1.0, 1.0],
            angle: 0.0,
            mode: crate::gpu::SpriteBlend::Normal,
        })
    }

    fn draw_scoreboard(&mut self, now_ms: f32) {
        let Some(data) = self.select.data.as_ref().filter(|d| self.board_visible && !d.play_board.is_empty()) else {
            return;
        };
        let snap = self.score.hub.snapshot();
        let changes: Vec<(f32, usize)> = self.score.ranks.changes.iter()
            .map(|&(time, index)| (self.video_elapsed_ms(time), index))
            .collect();
        let state = board::Board {
            locals: &data.play_board,
            player: &self.player_name,
            score: snap.score.round() as i64,
            combo: i64::from(snap.max_combo),
            changes: &changes,
            elapsed_ms: self.video_elapsed_ms(now_ms),
        };
        board::draw(&mut self.gpu_draw_list, &self.gpu_skin, &state);
    }

    fn render_results_frame(&mut self, t_rel: f32) {
        let params = self.advance(self.duration_ms);
        self.results_curve
            .get_or_insert_with(|| crate::gpu::results_draw::HpCurve::new(&self.score.hub.curve));
        {
            let RenderSession {
                gpu_skin,
                watching_replay,
                results_curve,
                full_combo,
                silver_grade,
                mod_icons,
                gpu_draw_list,
                ..
            } = self;
            let hub = &self.score.hub;
            let snap = hub.snapshot();
            // Grade on the full fraction. Round only the displayed percentage.
            let grade_idx = match crate::hub::rank_of(snap.acc) {
                "SS" => 0usize,
                "S" => 1,
                "A" => 2,
                "B" => 3,
                "C" => 4,
                _ => 5,
            };
            let kind = ElementKind::RankingGrade { grade: grade_idx, silver: *silver_grade };
            // A seek may precede the background batch. Leave an empty
            // placeholder pending until that batch supplies the real file.
            if self.pending_grades.get(&kind).is_some_and(|(_, bytes)| !bytes.is_empty()) {
                let (name, bytes) = self.pending_grades.remove(&kind).unwrap();
                gpu_skin.load_grade(kind, &name, &bytes);
            }
            let bg = gpu_skin.meta_dynamic("__bg__").map(|m| (m, m.w, m.h));
            let scene = crate::gpu::results_draw::ResultsScene {
                gpu_skin,
                score: snap.score.round() as i64,
                acc: hub.acc_percent_round2(),
                max_combo: snap.max_combo.max(0) as u32,
                counts: snap.counts,
                grade: grade_idx,
                full_combo: *full_combo,
                silver: *silver_grade,
                watching_replay: *watching_replay,
                hp_curve: results_curve.as_ref(),
                title_text_names: ["__res_title0", "__res_title1", "__res_title2"],
                mod_icons,
            };
            crate::gpu::results_draw::build_results_draw_list(
                gpu_draw_list,
                &scene,
                self.aspect.width() as f32,
                1080.0,
                bg,
                t_rel,
            );
        }
        self.renderer.static_layer_rgba(&params);
    }
}
