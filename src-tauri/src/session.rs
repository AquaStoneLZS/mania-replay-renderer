//! Scene preparation and replay state shared by both hosts.

mod audio;
mod builder;
#[cfg(any(target_arch = "wasm32", test))]
mod cpu;
mod gameplay;
mod lazer;
mod selection;
pub mod settings;
mod stable;
mod timing;
pub mod visual_cover;

#[cfg(test)]
mod tests;

use crate::intro::Opening;
use crate::judge::{ManiaJudge, Processor};
use crate::render::{chart_scroll_speed_px_per_ms, AspectRatio, FrameParams, StageRenderer};

use gameplay::{ScoreState, VisibleNotes};
use lazer::LazerState;
use selection::SongSelect;

#[cfg(target_arch = "wasm32")]
pub(crate) use builder::note_census;
pub(crate) use selection::group_thousands;

#[derive(Debug, PartialEq)]
pub enum SceneFrame {
    Select(f32),
    Play(f32),
    Results(f32),
}

/// Render mode (decision D14): which game's screens the scenes imitate.
/// Independent of the replay's origin; scoring still follows the replay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderMode {
    #[default]
    Stable,
    Lazer,
}

impl RenderMode {
    /// config.json `render_mode` / CLI `--render-mode` value.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "stable" => Ok(Self::Stable),
            "lazer" => Ok(Self::Lazer),
            other => Err(format!("unknown render mode: {other}")),
        }
    }
}

/// Scene and judgement state shared by preview and export.
pub struct RenderSession {
    pub(crate) notes: crate::judge::NoteData,
    renderer: StageRenderer,
    key_events: Vec<(i64, u16)>,
    stable_frames: Vec<(i64, u16)>,
    judge: ManiaJudge,
    processor: Option<Processor>,
    score: ScoreState,
    visible: VisibleNotes,
    rate: f32,
    /// The replay's rate mod (DT/NC/HT/DC and its settings).
    rate_mod: Option<crate::osr::RateMod>,
    stable_scroll_setting: f32,
    scroll_override: Option<f64>,
    scroll_px_per_ms: f32,
    scroll_playback_rate: f32,
    #[cfg(target_arch = "wasm32")]
    pub(crate) bpm: f32,
    now_offset_ms: f32,
    /// Gameplay spans [play_start_ms, duration_ms) on the chart clock.
    play_start_ms: f32,
    duration_ms: f32,
    /// First empty frame after the last visible note, before song-end padding.
    notes_end_ms: f32,
    #[cfg(target_arch = "wasm32")]
    pub(crate) keys: usize,
    aspect: AspectRatio,
    stage_follow_skin: bool,
    stage_pan_x: f32,
    /// Without an override, stable uses its default and lazer reads the scene's DimLevel.
    bg_brightness: Option<f64>,
    render_mode: RenderMode,
    missing: Vec<String>,
    /// Recompute the score multiplier on each rule change. Empty for Auto.
    mods: crate::mods::ReplayMods,
    cover_clock: visual_cover::CoverClock,
    /// The played column of each chart column (`Replay::column_order`).
    columns: Vec<usize>,
    meter_mode: crate::gpu::score_meter::Mode,
    meter_size: f32,
    progress_bar: crate::hub::ProgressBar,
    /// The recorded FC flag, or true for Auto.
    full_combo: bool,
    #[cfg(target_arch = "wasm32")]
    skin_texture_slots: builder::SkinTextureSlots,
    pending_grades: builder::PendingGrades,
    /// Consumed by the preview after the first draw that needed this badge.
    pub(crate) failed_grade: Option<String>,
    mod_icons: Vec<crate::gpu::mod_icons::ModIconSlot>,
    watching_replay: bool,
    results_curve: Option<crate::gpu::results_draw::HpCurve>,
    select: SongSelect,
    opening: Opening,
    skip: Option<crate::intro::Skip>,
    skip_mode: crate::intro::SkipMode,
    board_visible: bool,
    player_name: String,
    /// Progress bounds, including the final hold tail.
    first_hit_ms: f32,
    last_hit_ms: f32,
    /// GPU path (decision D11): the skin's texture table for the draw-list
    /// builder (metadata + upload bytes).
    gpu_skin: crate::gpu::GpuSkin,
    /// GPU path: the current frame's sprite list (built by
    /// framePrepareGpu, drawn by gpuDraw).
    gpu_draw_list: Vec<crate::gpu::Sprite>,
    /// The active render tier (0 static-only /
    /// 1 +white receptors / 2 +tap+receptor textures / 3 full). The JS
    /// host cycles it with G; the draw-list build filters by it.
    gpu_tier: u32,
    /// The lazer gameplay scene (decision D14).
    lazer: LazerState,
}

impl RenderSession {
    pub fn rate(&self) -> f32 { self.rate }

    pub fn key_count(&self) -> usize { self.notes.keys }

    pub fn missing(&self) -> &[String] { &self.missing }

    pub fn set_score_meter(&mut self, mode: crate::gpu::score_meter::Mode, size: f32) {
        self.meter_mode = mode;
        self.meter_size = if size.is_finite() { size.clamp(0.5, 5.0) } else { 1.0 };
    }

    pub fn set_progress_bar(&mut self, style: crate::hub::ProgressBar) {
        self.progress_bar = style;
    }

    /// In-game leaderboard visibility (enabled by default).
    pub fn set_scoreboard(&mut self, visible: bool) {
        self.board_visible = visible;
    }

    /// Switch the GPU draw-list tier (0..=3,
    /// clamped). Takes effect on the next framePrepareGpu; the JS host
    /// re-renders immediately after calling this.
    #[cfg(target_arch = "wasm32")]
    pub fn set_gpu_tier(&mut self, tier: u32) {
        self.gpu_tier = tier.min(crate::gpu::GPU_TIER_FULL);
    }

    /// Use the skin's ColumnStart or pan the centred stage. The static-layer
    /// cache key requires a finite offset even when skin placement is active.
    pub fn set_stage_layout(&mut self, follow_skin: bool, pan_x: f32) {
        self.stage_follow_skin = follow_skin;
        self.stage_pan_x = if pan_x.is_finite() {
            pan_x.clamp(
                -crate::render::STAGE_PAN_LIMIT,
                crate::render::STAGE_PAN_LIMIT,
            )
        } else {
            0.0
        };
    }

    pub fn set_lane_colours(&mut self, colours: &crate::render::LaneColours) {
        self.lazer.cancel_tiles();
        self.renderer.set_lane_colours(colours);
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn skin_lane_colours(&self, lazer: bool) -> Vec<u8> {
        if !lazer {
            return (0..self.notes.keys).flat_map(|k| self.renderer.skin_lane_colour(k)).collect();
        }
        let Some(scene) = &self.lazer.scene else { return Vec::new() };
        (0..self.notes.keys).flat_map(|k| scene.skin_lane_colour(k).map(|v| (v * 255.0).round() as u8)).collect()
    }

    pub fn set_bg_brightness(&mut self, brightness: f64) {
        self.lazer.cancel_tiles();
        let brightness = if brightness.is_finite() {
            brightness.clamp(0.0, 1.0)
        } else {
            f64::from(crate::render::DEFAULT_BG_BRIGHTNESS)
        };
        self.bg_brightness = Some(brightness);
        if let Some(scene) = &mut self.lazer.scene {
            scene.set_bg_brightness(brightness);
        }
    }

    pub fn set_render_mode(&mut self, mode: RenderMode) {
        self.lazer.cancel_tiles();
        if mode == RenderMode::Lazer && self.render_mode != mode {
            // Capture the same judgement prefix as a session opened in lazer mode.
            self.processor = None;
        }
        self.render_mode = mode;
        self.apply_play_timing();
    }

    /// The stage, scene overlays and hit tests share one virtual frame.
    pub fn set_aspect_ratio(&mut self, aspect: AspectRatio) {
        self.aspect = aspect;
        self.lazer.cancel_tiles();
        self.lazer.select_cache = None;
        self.lazer.hud_canvas = aspect.canvas();
        if let Some(scene) = self.lazer.scene.as_mut() {
            scene.set_surface(aspect.canvas());
        }
    }

    /// Requested canvas dimensions of the native frame sampler.
    pub fn set_lazer_hud_canvas(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.lazer.hud_canvas = [width as f32, height as f32];
        }
    }

    /// The replay's game-clock HUD animation inputs through the prepared frame.
    pub fn lazer_hud_events(&self) -> &[crate::lazer_play::hud::HudEvent] {
        &self.lazer.hud_events
    }

    #[cfg(target_arch = "wasm32")]
    pub fn set_scroll_playback_rate(&mut self, rate: f32) {
        if rate.is_finite() && rate > 0.0 {
            self.scroll_playback_rate = rate;
            self.update_lazer_scroll();
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn default_scroll_setting(&self) -> f64 {
        self.lazer.scene.as_ref().filter(|_| self.render_mode == RenderMode::Lazer)
            .map_or(f64::from(self.stable_scroll_setting), |scene| scene.spec().settings.scroll_speed)
    }

    pub fn set_scroll_setting(&mut self, setting: Option<f64>) -> Result<(), String> {
        if setting.is_some_and(|value| !(1.0..=40.0).contains(&value)) {
            return Err("scroll setting must be between 1 and 40".into());
        }
        self.scroll_override = setting;
        let stable_setting = stable_scroll_setting(setting, self.stable_scroll_setting);
        self.scroll_px_per_ms = chart_scroll_speed_px_per_ms(stable_setting, self.rate);
        self.update_lazer_scroll();
        Ok(())
    }

    fn update_lazer_scroll(&mut self) {
        self.lazer.cancel_tiles();
        if let Some(scene) = &mut self.lazer.scene {
            scene.set_scroll_setting(self.scroll_override, self.scroll_playback_rate);
        }
    }

    pub fn set_scroll_speed(&mut self, scroll_px_per_ms: f32) -> Result<(), String> {
        if !scroll_px_per_ms.is_finite() || scroll_px_per_ms <= 0.0 {
            return Err("scroll speed must be finite and positive".into());
        }
        self.scroll_px_per_ms = scroll_px_per_ms;
        Ok(())
    }

    pub(crate) fn render_scale(&self) -> f32 {
        self.gpu_skin.render_scale()
    }

    fn render_size(&self) -> [u32; 2] {
        self.aspect.canvas().map(|v| (v * self.render_scale()).round() as u32)
    }

    // The static layer cache key must match during play and between scenes.
    // A blank frame only needs the viewport and stage configuration.
    fn base_frame(&self) -> FrameParams {
        FrameParams {
            now_ms: 0.0,
            scroll_px_per_ms: 0.0,
            canvas_w: self.aspect.width(),
            canvas_h: 1080,
            stage_centered: !self.stage_follow_skin,
            stage_pan_x: self.stage_pan_x,
            pressed: 0,
            hit_elapsed_ms: Vec::new(),
            light_fx: crate::render::LightFx::default(),
            masks: Default::default(),
            bg_brightness: self.bg_brightness.map_or(crate::render::DEFAULT_BG_BRIGHTNESS, |b| b as f32),
            hub: None,
        }
    }

    fn select_static_layer(&mut self) {
        self.renderer.static_layer_rgba(&self.base_frame());
    }

    /// Sprites in the last built GPU draw list — HUD/status diagnostic.
    #[cfg(target_arch = "wasm32")]
    pub fn gpu_sprite_count(&self) -> u32 {
        self.gpu_draw_list.len() as u32
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn resource_stats(&self, surface: Option<&crate::gpu::pipeline::SurfaceRenderer>) -> String {
        let skin = &self.gpu_skin;
        let gpu = surface.map(|surface| {
            let mut groups = skin.texture_groups();
            if let Some(scene) = &self.lazer.scene {
                scene.classify_textures(&mut groups);
            }
            surface.snapshot(&groups)
        });
        // One buffer can be held by multiple slots and both caches.
        let mut seen = std::collections::HashSet::new();
        let mut unique = |pm: &std::sync::Arc<tiny_skia::Pixmap>| {
            if seen.insert(pm.data().as_ptr()) { pm.data().len() as u64 } else { 0 }
        };
        let pixels = skin.uploads().iter().chain(skin.lazer.active.values())
            .map(|(_, pm)| unique(pm)).sum::<u64>();
        let mut cached = skin.pending_rank_pixels().map(&mut unique).sum::<u64>();
        for (_, image) in self.pending_grades.values() {
            if let builder::GradeImage::Cached(pm) = image {
                cached += unique(pm);
            }
        }
        crate::content_cache::preview::visit_pixels(|pm| cached += unique(pm));
        serde_json::json!({ "gpu": gpu, "pixels": pixels, "cached": cached }).to_string()
    }

    pub fn prepare_gpu(&mut self, frame: SceneFrame) {
        self.score.selecting = matches!(frame, SceneFrame::Select(_));
        self.lazer.cancel_tiles();
        self.lazer.drawn = false;
        match (self.render_mode, frame) {
            // Until its scene arrives the lazer stage is a blank frame (not
            // a flash of the stable stage).
            (RenderMode::Lazer, SceneFrame::Play(ms)) => self.render_lazer_play_frame(ms, true),
            (RenderMode::Lazer, SceneFrame::Select(ms)) if self.has_lazer_select() => {
                self.render_lazer_select_frame(ms)
            }
            (RenderMode::Lazer, SceneFrame::Results(ms)) if self.lazer_select().is_some_and(|s| s.results.is_some()) => {
                self.render_lazer_results_frame(ms)
            }
            // Results and song select without a lazer spec use the stable path.
            (_, frame) => self.prepare_gpu_stable(frame),
        }
    }

    pub fn gpu_frame(&self) -> Result<crate::gpu::pipeline::GpuFrame<'_>, String> {
        if self.gpu_draw_list.is_empty() {
            return Err(format!("gpu: empty draw list at tier {}", self.gpu_tier));
        }
        let static_layer = self.renderer.cached_static_layer()
            .ok_or("gpu: static layer missing (prepare first)")?;
        Ok(crate::gpu::pipeline::GpuFrame {
            skin: &self.gpu_skin,
            sprites: &self.gpu_draw_list,
            quads: if self.lazer.drawn { &self.lazer.quads } else { &[] },
            blur_layers: if self.lazer.drawn { &self.lazer.blur_layers } else { &[] },
            static_layer,
            tier: self.gpu_tier,
        })
    }
}

fn black_background(width: f32) -> crate::gpu::Sprite {
    crate::gpu::Sprite {
        tex: crate::gpu::SLOT_WHITE,
        tint: [0.0, 0.0, 0.0, 1.0],
        dst: [0.0, 0.0, width, 1080.0],
        uv: [0.0, 0.0, 1.0, 1.0],
        angle: 0.0,
        mode: crate::gpu::SpriteBlend::Normal,
    }
}

/// The scroll speed setting stable draws with. stable's setting is a whole
/// number, so a chosen one (typed, or carried over from lazer's 0.1 steps)
/// is rounded the way the speed panel shows it; the one recovered from the
/// replay is kept as recovered. lazer reads the chosen one unrounded.
fn stable_scroll_setting(chosen: Option<f64>, from_replay: f32) -> f32 {
    chosen.map_or(from_replay, |value| value.round() as f32)
}

#[cfg(test)]
mod render_mode_tests {
    use super::RenderMode;

    #[test]
    fn parses_the_config_and_cli_values() {
        assert_eq!(RenderMode::parse("stable"), Ok(RenderMode::Stable));
        assert_eq!(RenderMode::parse("lazer"), Ok(RenderMode::Lazer));
        assert!(RenderMode::parse("Lazer").is_err());
        for mode in ["stable", "lazer", "Lazer", ""] {
            let from_settings = serde_json::from_value::<RenderMode>(mode.into());
            assert_eq!(from_settings.ok(), RenderMode::parse(mode).ok());
        }
        assert_eq!(RenderMode::default(), RenderMode::Stable);
    }

    #[test]
    fn stable_rounds_a_chosen_scroll_setting_only() {
        use super::stable_scroll_setting;
        assert_eq!(stable_scroll_setting(Some(32.1), 20.0), 32.0);
        assert_eq!(stable_scroll_setting(Some(32.5), 20.0), 33.0);
        assert_eq!(stable_scroll_setting(Some(32.0), 20.0), 32.0);
        assert_eq!(stable_scroll_setting(None, 22.7), 22.7);
    }
}
