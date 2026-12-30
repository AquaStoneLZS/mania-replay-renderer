//! WASM preview host: the SAME renderer core
//! (skin/judge/render) compiled for the webview. The JS side feeds all
//! input bytes once (replay, chart text, skin files), then calls `frame`
//! per animation tick — zero cross-process hops, so hit feedback carries
//! no pipeline latency. Native export reuses the identical core.

use std::collections::HashMap;
use wasm_bindgen::prelude::*;
use crate::session::{RenderSession, SceneFrame, note_census};

use crate::audio::{song::SongAudio, tempo::Tempo};

/// The preview plays songs up to an hour long.
const PREVIEW_LIMIT_SECONDS: u32 = 60 * 60;

/// AudioWorklet owns the decoded song and advances it in small PCM blocks.
#[wasm_bindgen]
pub struct WasmTempo {
    audio: SongAudio,
    tempo: Tempo,
    output: Vec<f32>,
    start: usize,
    rate: f64,
    output_rate: u32,
    emitted: usize,
    output_frames: usize,
    phase: f64,
    left: [f32; 2],
    right: [f32; 2],
}

#[wasm_bindgen]
impl WasmTempo {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Result<WasmTempo, JsValue> {
        let audio = SongAudio::open(bytes, Some(PREVIEW_LIMIT_SECONDS)).map_err(|e| JsValue::from_str(&e))?;
        // Warm the decoder and the stretch while loading: their first, cold
        // runs (a seek, then the first second of play) take longer than a
        // render quantum.
        let mut warm = Tempo::adjusted(&audio, audio.frames / 2, 1.5, 1.0);
        for _ in 0..audio.sample_rate {
            warm.sample(&audio);
        }
        let tempo = Tempo::new(&audio, 0, 1.0);
        let output_rate = audio.sample_rate;
        let output_frames = tempo.len();
        Ok(Self {
            audio,
            tempo,
            output: vec![0.0; 128 * 2],
            start: 0,
            rate: 1.0,
            output_rate,
            emitted: 0,
            output_frames,
            phase: 0.0,
            left: [0.0; 2],
            right: [0.0; 2],
        })
    }

    #[wasm_bindgen(js_name = sampleRate)]
    pub fn sample_rate(&self) -> u32 { self.audio.sample_rate }

    #[wasm_bindgen(js_name = numFrames)]
    pub fn frames(&self) -> usize { self.audio.frames }

    /// `frequency`: the part of `rate` played by resampling (pitch).
    pub fn reset(&mut self, start: usize, rate: f64, output_rate: u32, frequency: f64) {
        let start = start.min(self.audio.frames);
        let rate = if rate.is_finite() { rate.clamp(0.5, 2.0) } else { 1.0 };
        let frequency = if frequency.is_finite() { frequency.clamp(0.5, 2.0) } else { 1.0 };
        let output_rate = output_rate.max(1);
        self.tempo = Tempo::adjusted(&self.audio, start, rate, frequency);
        self.start = start;
        self.rate = rate;
        self.output_rate = output_rate;
        self.emitted = 0;
        self.phase = 0.0;
        self.output_frames = if output_rate == self.audio.sample_rate {
            self.tempo.len()
        } else {
            ((self.audio.frames - start) as f64 * f64::from(output_rate)
                / (rate * f64::from(self.audio.sample_rate))).round() as usize
        };
        if output_rate != self.audio.sample_rate {
            self.left = self.tempo.sample(&self.audio).unwrap_or([0.0; 2]);
            self.right = self.tempo.sample(&self.audio).unwrap_or([0.0; 2]);
        }
    }

    /// Position of the next audible sample, excluding resampler look-ahead.
    pub fn position(&self) -> f64 {
        let next = self.start as f64 + self.emitted as f64 * self.rate
            * f64::from(self.audio.sample_rate) / f64::from(self.output_rate);
        next.min(self.audio.frames as f64)
    }

    #[wasm_bindgen(js_name = outputPtr)]
    pub fn output_ptr(&self) -> *const f32 { self.output.as_ptr() }

    pub fn render(&mut self, frames: usize) -> usize {
        let frames = frames.min(self.output_frames - self.emitted).min(self.output.len() / 2);
        self.emitted += frames;
        if self.output_rate == self.audio.sample_rate {
            for stereo in self.output.chunks_exact_mut(2).take(frames) {
                stereo.copy_from_slice(&self.tempo.sample(&self.audio).unwrap_or([0.0; 2]));
            }
            return frames;
        }
        let step = f64::from(self.audio.sample_rate) / f64::from(self.output_rate);
        for stereo in self.output.chunks_exact_mut(2).take(frames) {
            for (c, sample) in stereo.iter_mut().enumerate() {
                *sample = self.left[c] + (self.right[c] - self.left[c]) * self.phase as f32;
            }
            self.phase += step;
            while self.phase >= 1.0 {
                self.left = self.right;
                self.right = self.tempo.sample(&self.audio).unwrap_or([0.0; 2]);
                self.phase -= 1.0;
            }
        }
        frames
    }
}

/// WebView bindings and surface presentation for the common session.
#[wasm_bindgen]
pub struct WasmPreview {
    session: RenderSession,
    gpu_renderer: Option<crate::gpu::pipeline::SurfaceRenderer>,
}

#[wasm_bindgen]
impl WasmPreview {
    #[wasm_bindgen(constructor)]
    pub fn new(
        osr_bytes: &[u8],
        chart_text: &str,
        names: Box<[JsValue]>,
        bytes: Box<[JsValue]>,
        deferred_names: Box<[JsValue]>,
        date_text: &str,
        preview_height: Option<u32>,
    ) -> Result<WasmPreview, JsValue> {
        let session = build_session(preview_height, || {
            let images = image_map(&names, &bytes, &deferred_names)?;
            RenderSession::from_replay(osr_bytes, chart_text, images, date_text).map_err(|e| JsValue::from_str(&e))
        })?;
        Ok(Self { session, gpu_renderer: None })
    }

    #[wasm_bindgen(js_name = newAuto)]
    pub fn new_auto(
        chart_text: &str,
        names: Box<[JsValue]>,
        bytes: Box<[JsValue]>,
        deferred_names: Box<[JsValue]>,
        rate: f32,
        date_text: &str,
        preview_height: Option<u32>,
    ) -> Result<WasmPreview, JsValue> {
        let session = build_session(preview_height, || {
            let images = image_map(&names, &bytes, &deferred_names)?;
            RenderSession::from_auto(chart_text, images, rate, date_text).map_err(|e| JsValue::from_str(&e))
        })?;
        Ok(Self { session, gpu_renderer: None })
    }

    #[wasm_bindgen(js_name = setSongselect)]
    pub fn set_songselect(&mut self, json: &str) -> Result<(), JsValue> {
        self.session.set_songselect(json).map_err(|e| JsValue::from_str(&e))
    }

    #[wasm_bindgen(js_name = loadSkinElement)]
    pub fn load_skin_element(&mut self, name: &str, bytes: &[u8]) -> bool {
        self.session.load_skin_element(name, bytes)
    }

    #[wasm_bindgen(js_name = editIntro)]
    pub fn edit_intro(&mut self, time_ms: f32, command: &str, x: f32, y: f32) -> Option<String> {
        self.session.edit_intro(time_ms, command, x, y)
    }

    #[wasm_bindgen(js_name = restoreIntro)]
    pub fn restore_intro(&mut self, json: &str) -> Result<(), JsValue> {
        let actions = serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.session.set_intro_actions(actions).map_err(|e| JsValue::from_str(&e))
    }

    #[wasm_bindgen(js_name = hasLazerSelect)]
    pub fn has_lazer_select(&self) -> bool {
        self.session.has_lazer_select()
    }

    #[wasm_bindgen(js_name = applySettings)]
    pub fn apply_settings(&mut self, json: &str) -> Result<(), JsValue> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct PreviewSettings {
            aspect_ratio: crate::render::AspectRatio,
            render: crate::session::settings::RenderSettings,
        }
        let settings: PreviewSettings = serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        settings.render.apply_to(&mut self.session, settings.aspect_ratio).map_err(|e| JsValue::from_str(&e))
    }

    #[wasm_bindgen(js_name = setScoreMeter)]
    pub fn set_score_meter(&mut self, mode: &str, size: f32) {
        use crate::gpu::score_meter::Mode;
        let mode = match mode {
            "off" => Mode::Off,
            "colour" => Mode::Colour,
            _ => Mode::Error,
        };
        self.session.set_score_meter(mode, size);
    }

    #[wasm_bindgen(js_name = setProgressBar)]
    pub fn set_progress_bar(&mut self, style: &str) {
        self.session.set_progress_bar(crate::hub::ProgressBar::from_name(style));
    }

    #[wasm_bindgen(js_name = setScoreboard)]
    pub fn set_scoreboard(&mut self, visible: bool) {
        self.session.set_scoreboard(visible);
    }

    /// 前奏跳过模式：`follow` / `off` / `at`（`at_ms` = 游玩开始后的成片毫秒）。
    #[wasm_bindgen(js_name = setSkipMode)]
    pub fn set_skip_mode(&mut self, mode: &str, at_ms: f64) -> Result<(), JsValue> {
        let mode = crate::intro::SkipMode::parse(mode, at_ms).map_err(|e| JsValue::from_str(&e))?;
        self.session.set_skip_mode(mode);
        Ok(())
    }

    /// 前奏跳过：`null` = 不可跳；否则 `{ targetMs, clickMs, landMs }`（谱面毫秒，
    /// 没点跳过时后两项为 null）。
    #[wasm_bindgen(js_name = skipPlan)]
    pub fn skip_plan(&self) -> String {
        let plan = self.session.skip().map(|skip| serde_json::json!({
            "targetMs": skip.target_ms,
            "clickMs": skip.jump.map(|(click, _)| click),
            "landMs": skip.jump.map(|(_, land)| land),
        }));
        serde_json::to_string(&plan).expect("skip plan serialization")
    }

    #[wasm_bindgen(js_name = framePrepare)]
    pub fn frame_prepare(&mut self, now_ms: f32) {
        self.session.frame_prepare(now_ms);
    }

    #[wasm_bindgen(js_name = framePrepareSplit)]
    pub fn frame_prepare_split(&mut self, now_ms: f32) -> Vec<f64> {
        self.session.frame_prepare_split(now_ms)
    }

    #[wasm_bindgen(js_name = framePrepareLazer)]
    pub fn frame_prepare_lazer(&mut self, now_ms: f32, limit: usize) -> Vec<u32> {
        self.session.frame_prepare_lazer(now_ms, limit)
    }

    #[wasm_bindgen(js_name = lazerTile)]
    pub fn lazer_tile(&self, index: usize, target: &js_sys::Uint8Array) -> usize {
        let bytes = self.session.lazer_tile(index);
        let len = bytes.len();
        if len == 0 || len > target.length() as usize {
            return 0;
        }
        target.subarray(0, len as u32).copy_from(&bytes);
        len
    }

    #[wasm_bindgen(js_name = drawLazerTile)]
    pub fn draw_lazer_tile(&mut self, index: usize) {
        self.session.draw_lazer_tile(index);
    }

    #[wasm_bindgen(js_name = finishLazerFrame)]
    pub fn finish_lazer_frame(&mut self) -> bool {
        self.session.finish_lazer_frame()
    }

    #[wasm_bindgen(js_name = cpuLightBand)]
    pub fn cpu_light_band(&self, start: usize, end: usize) -> Vec<f64> {
        self.session.cpu_light_band(start, end)
    }

    #[wasm_bindgen(js_name = blendCpuRows)]
    pub fn blend_cpu_rows(&mut self, start: usize, end: usize) {
        self.session.blend_cpu_rows(start, end);
    }

    #[wasm_bindgen(js_name = framePrepareGpu)]
    pub fn frame_prepare_gpu(&mut self, now_ms: f64) {
        let duration_ms = f64::from(self.session.duration_ms());
        let play_start_ms = f64::from(self.session.play_start_ms());
        let frame = if now_ms >= duration_ms {
            SceneFrame::Results((now_ms - duration_ms) as f32)
        } else if now_ms < play_start_ms {
            SceneFrame::Select((now_ms - play_start_ms) as f32)
        } else {
            SceneFrame::Play(now_ms as f32)
        };
        self.session.prepare_gpu(frame);
    }

    /// Audio length (song ms) once decoded: caps the play window's tail at
    /// the audio's end. Returns the new play end (`duration_ms`).
    #[wasm_bindgen(js_name = setSongMs)]
    pub fn set_song_ms(&mut self, song_ms: f64) -> f64 {
        f64::from(self.session.set_song_ms(song_ms as f32))
    }

    /// Song-select audition start (song ms): drives the leaderboard beat pulse.
    #[wasm_bindgen(js_name = setAuditionMs)]
    pub fn set_audition_ms(&mut self, source_ms: f64) {
        self.session.set_audition_ms(source_ms);
    }

    #[wasm_bindgen(js_name = setGpuTier)]
    pub fn set_gpu_tier(&mut self, tier: u32) {
        self.session.set_gpu_tier(tier);
    }

    #[wasm_bindgen(js_name = setAspectRatio)]
    pub fn set_aspect_ratio(&mut self, width: u32, height: u32) -> Result<(), JsValue> {
        let aspect = crate::render::AspectRatio::from_size(width, height)
            .ok_or_else(|| JsValue::from_str("unsupported aspect ratio"))?;
        self.session.set_aspect_ratio(aspect);
        Ok(())
    }

    #[wasm_bindgen(js_name = setStageLayout)]
    pub fn set_stage_layout(&mut self, follow_skin: bool, pan_x: f32) {
        self.session.set_stage_layout(follow_skin, pan_x);
    }

    #[wasm_bindgen(js_name = setLaneColours)]
    pub fn set_lane_colours(&mut self, json: &str) -> Result<(), JsValue> {
        let colours = serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.session.set_lane_colours(&colours);
        Ok(())
    }

    #[wasm_bindgen(js_name = skinLaneColours)]
    pub fn skin_lane_colours(&self, lazer: bool) -> Vec<u8> {
        self.session.skin_lane_colours(lazer)
    }

    #[wasm_bindgen(js_name = setBgBrightness)]
    pub fn set_bg_brightness(&mut self, brightness: f64) {
        self.session.set_bg_brightness(brightness);
    }

    #[wasm_bindgen(js_name = setScrollPlaybackRate)]
    pub fn set_scroll_playback_rate(&mut self, rate: f32) {
        self.session.set_scroll_playback_rate(rate);
    }

    #[wasm_bindgen(js_name = setScrollSetting)]
    pub fn set_scroll_setting(&mut self, setting: Option<f64>) -> Result<(), JsValue> {
        self.session.set_scroll_setting(setting).map_err(|e| JsValue::from_str(&e))
    }

    #[wasm_bindgen(js_name = setScoreMode)]
    pub fn set_score_mode(&mut self, mode: &str) -> Result<(), JsValue> {
        self.session.set_score_mode(mode).map_err(|e| JsValue::from_str(&e))
    }

    #[wasm_bindgen(js_name = setRenderMode)]
    pub fn set_render_mode(&mut self, mode: &str) -> Result<(), JsValue> {
        let mode = crate::session::RenderMode::parse(mode).map_err(|e| JsValue::from_str(&e))?;
        self.session.set_render_mode(mode);
        if mode == crate::session::RenderMode::Stable {
            self.session.release_lazer_preview();
            if let Some(renderer) = self.gpu_renderer.as_mut() {
                renderer.release_lazer();
            }
        }
        Ok(())
    }

    /// The part of the music's speed played by resampling (pitch follows).
    #[wasm_bindgen(js_name = musicFrequency)]
    pub fn music_frequency(&self) -> f64 {
        self.session.music_frequency()
    }

    /// The lazer gameplay scene as resolved by `lazer_play_scene`.
    #[wasm_bindgen(js_name = setLazerScene)]
    pub fn set_lazer_scene(&mut self, json: &str) -> Result<(), JsValue> {
        let spec = serde_json::from_str(json).map_err(|e| JsValue::from_str(&format!("lazer scene: {e}")))?;
        self.session.set_lazer_scene(spec).map_err(|e| JsValue::from_str(&e))
    }

    #[wasm_bindgen(js_name = gpuSpriteCount)]
    pub fn gpu_sprite_count(&self) -> u32 {
        self.session.gpu_sprite_count()
    }

    #[wasm_bindgen(js_name = resourceStats)]
    pub fn resource_stats(&self) -> String {
        self.session.resource_stats(self.gpu_renderer.as_ref())
    }

    #[wasm_bindgen(js_name = renderState)]
    pub fn render_state(&self) -> String {
        self.session.render_state().to_string()
    }

    /// Return a badge warning only after a successful draw. A device failure
    /// leaves it pending for the next GPU retry.
    #[wasm_bindgen(js_name = gpuDraw)]
    pub fn gpu_draw(&mut self) -> Result<Option<String>, JsValue> {
        let gpu = self.gpu_renderer.as_mut()
            .ok_or_else(|| JsValue::from_str("gpu: renderer not attached"))?;
        let frame = self.session.gpu_frame().map_err(|e| JsValue::from_str(&e))?;
        gpu.render(frame).map_err(|e| JsValue::from_str(&e))?;
        Ok(self.session.failed_grade.take())
    }

    /// Hand this session's GPU renderer (device, surface, pipelines) to the
    /// session replacing it, so a new session skips the GPU bring-up; the
    /// renderer drops this session's textures. Sampling scale is compiled
    /// into the sprite shader, so a different height needs a fresh pipeline.
    #[wasm_bindgen(js_name = gpuTransferTo)]
    pub fn gpu_transfer_to(&mut self, next: &mut WasmPreview) -> bool {
        if self.session.render_scale() != next.session.render_scale() {
            return false;
        }
        let Some(mut renderer) = self.gpu_renderer.take() else { return false };
        renderer.reset_textures();
        next.gpu_renderer = Some(renderer);
        true
    }

    #[wasm_bindgen(js_name = gpuAttached)]
    pub fn gpu_attached(&self) -> bool {
        self.gpu_renderer.is_some()
    }

    #[wasm_bindgen(js_name = gpuAttach)]
    pub fn gpu_attach(&mut self, device: GpuDeviceHandle) -> Result<JsValue, JsValue> {
        let renderer = crate::gpu::pipeline::SurfaceRenderer::new(device.inner, self.session.render_scale())
            .map_err(|e| JsValue::from_str(&e))?;
        let backend = renderer.backend_name().to_string();
        self.gpu_renderer = Some(renderer);
        Ok(JsValue::from_str(&backend))
    }

    /// Meta for the UI: keys, duration, scroll, bpm, rate, missing report,
    /// plus the note census (plain notes vs LN heads) for the
    /// beatmap details (mania has no circle/slider/spinner split — the
    /// honest object counts ARE tap/LN).
    #[wasm_bindgen(js_name = meta)]
    pub fn meta(&self) -> JsValue {
        let obj = js_sys::Object::new();
        let set = |k: &str, v: JsValue| {
            js_sys::Reflect::set(&obj, &JsValue::from_str(k), &v).unwrap();
        };
        set("keys", JsValue::from_f64(self.session.keys as f64));
        set("play_start_ms", JsValue::from_f64(self.session.play_start_ms() as f64));
        set("intro_ms", JsValue::from_f64(self.session.intro_ms() as f64));
        set("duration_ms", JsValue::from_f64(self.session.duration_ms() as f64));
        set("outro_ms", JsValue::from_f64(self.session.outro_ms() as f64));
        set("lazer_results", JsValue::from_bool(self.session.lazer_results()));
        set("scroll_setting", JsValue::from_f64(self.session.default_scroll_setting()));
        set("bpm", JsValue::from_f64(self.session.bpm as f64));
        set("rate", JsValue::from_f64(self.session.rate() as f64));
        set("skip_plan", JsValue::from_str(&self.skip_plan()));
        set("build", JsValue::from_str(env!("OSR_BUILD_HASH")));
        // 物件普查走共用 note_census（选曲信息栏同口径——单一来源）。
        let (taps, holds) = note_census(&self.session.notes);
        set("taps", JsValue::from_f64(taps as f64));
        set("holds", JsValue::from_f64(holds as f64));
        set(
            "missing",
            js_sys::Array::from_iter(
                self.session.missing()
                    .iter()
                    .map(|m| JsValue::from_str(m))
                    .collect::<Vec<_>>(),
            )
            .into(),
        );
        obj.into()
    }

    /// Borrow the last CPU canvas for synchronous display. Read a fresh
    /// memory view after frame preparation, as WASM memory can grow.
    #[wasm_bindgen(js_name = framePtr)]
    pub fn frame_ptr(&self) -> *const u8 {
        self.session.cpu_frame().map_or(std::ptr::null(), |pm| pm.data().as_ptr())
    }

    #[wasm_bindgen(js_name = frameLen)]
    pub fn frame_len(&self) -> usize {
        self.session.cpu_frame().map_or(0, |pm| pm.data().len())
    }

    #[wasm_bindgen(js_name = frameWidth)]
    pub fn frame_width(&self) -> u32 {
        self.session.cpu_frame().map_or(0, |pm| pm.width())
    }

    #[wasm_bindgen(js_name = frameHeight)]
    pub fn frame_height(&self) -> u32 {
        self.session.cpu_frame().map_or(0, |pm| pm.height())
    }

    /// The gain of lazer's UI samples relative to the music.
    #[wasm_bindgen(js_name = lazerEffectGain)]
    pub fn lazer_effect_gain(&self) -> f64 {
        self.session.lazer_effect_gain()
    }

    /// The lazer scene's gameplay samples (JSON `GameplayAudio`).
    #[wasm_bindgen(js_name = gameplayAudio)]
    pub fn gameplay_audio(&self) -> String {
        serde_json::to_string(&self.session.gameplay_audio()).unwrap_or_else(|_| "{}".into())
    }

    /// lazer's song select and results samples, JSON `AudioCue`s
    /// into the gameplay sound files.
    #[wasm_bindgen(js_name = uiAudio)]
    pub fn ui_audio(&mut self) -> String {
        serde_json::to_string(&self.session.ui_audio()).unwrap_or_else(|_| "[]".into())
    }

    #[wasm_bindgen(js_name = openingCues)]
    pub fn opening_cues(&self, include_select: bool) -> String {
        serde_json::to_string(&self.session.opening_cues(include_select)).expect("opening cue serialization")
    }
}

/// Keys of the decoded files the preview holds: the native load commands
/// send these as cache markers instead of their bytes (`content_cache`).
#[wasm_bindgen(js_name = cachedContentKeys)]
pub fn cached_content_keys() -> Vec<String> {
    crate::content_cache::preview::held_keys()
}

/// Parse the scene fonts ahead of the first session (`scene_fonts`
/// handover, same keys as a session byte map); later sessions reuse them.
#[wasm_bindgen(js_name = warmSceneFonts)]
pub fn warm_scene_fonts(names: Box<[JsValue]>, bytes: Box<[JsValue]>) -> Result<bool, JsValue> {
    let images = image_map(&names, &bytes, &[])?;
    Ok(crate::text::SceneFont::from_images(&images).is_some())
}

#[wasm_bindgen(js_name = auditionPlan)]
pub fn audition_plan(preview_ms: i32, song_ms: f64, intro_ms: f64, lazer_rate: Option<f64>) -> String {
    let plan = if let Some(rate) = lazer_rate {
        crate::intro::Audition::lazer(preview_ms, song_ms, intro_ms, rate)
    } else {
        crate::intro::Audition::new(preview_ms, song_ms, intro_ms)
    };
    serde_json::to_string(&plan)
        .expect("audition plan serialization")
}

/// The PlayerLoader's track filter cutoffs `l` ms after it entered
/// (Hz; 0 when detached): [low-pass, high-pass].
#[wasm_bindgen(js_name = loaderFilterCutoffs)]
pub fn loader_filter_cutoffs(l: f64) -> Vec<f64> {
    let (low, high) = crate::lazer_play::select::loader::filter_cutoffs(l);
    vec![low.filter(|&c| c < crate::audio::filter::MAX_LOWPASS_CUTOFF).unwrap_or(0.0), high.filter(|&c| c > 1.0).unwrap_or(0.0)]
}

#[wasm_bindgen(js_name = musicStartMs)]
pub fn music_start_ms(global: i16, local: i16, rate: f64) -> f64 {
    crate::audio::music_start_ms(global, local, rate)
}

/// Builds a session as one cache generation (`content_cache`): committed
/// when the build succeeds, rolled back when it fails.
fn build_session(
    preview_height: Option<u32>,
    build: impl FnOnce() -> Result<RenderSession, JsValue>,
) -> Result<RenderSession, JsValue> {
    use crate::content_cache::preview;
    let height = preview_height.unwrap_or(1080);
    if !matches!(height, 540 | 720 | 1080 | 1440 | 2160) {
        return Err(JsValue::from_str("unsupported preview height"));
    }
    let _scale = crate::gpu::RenderScaleGuard::set(height as f32 / 1080.0);
    preview::begin_session();
    let built = build();
    if built.is_ok() {
        preview::commit_session();
    } else {
        preview::abort_session();
    }
    built
}

fn image_map(
    skin_image_names: &[JsValue],
    skin_image_bytes: &[JsValue],
    deferred_names: &[JsValue],
) -> Result<HashMap<String, Vec<u8>>, JsValue> {
    let mut images: HashMap<String, Vec<u8>> = HashMap::new();
    for (name, bytes) in skin_image_names.iter().zip(skin_image_bytes.iter()) {
        let name = name
            .as_string()
            .ok_or_else(|| JsValue::from_str("image name must be a string"))?;
        let bytes = bytes
            .dyn_ref::<js_sys::Uint8Array>()
            .ok_or_else(|| JsValue::from_str("image bytes must be Uint8Array"))?
            .to_vec();
        images.insert(name, bytes);
    }
    // 分批占位播种：空字节让探针命中（解析层只记名字不解码）——
    // found/missing 与纹理槽位链路完整；空字节在 GpuSkin::build 里
    // 走既有解码失败路径 = decoded=false 的 fallback 槽位（无字节不占
    // uploads），loadSkinElement 的 replace_texture 因此有槽可换。
    // or_insert_with：跨家族共用同名图的 skin.ini（如布局键指向
    // menu-button-background）下真字节在场，占位不得覆盖游玩族字节。
    for name in deferred_names.iter() {
        if let Some(name) = name.as_string() {
            images.entry(name).or_insert_with(Vec::new);
        }
    }
    // Every skin layer's skin.ini rides in `images` under its layer key
    // (`skin::layer_key`); the stacked loader counts layers by those keys.
    Ok(images)
}

/// GPU init: opaque handle to an awaited wgpu device + canvas surface.
/// `gpuInit` is async (WebGPU/WebGL2 adapter acquisition is a JS promise);
/// everything after is sync, so the handle is handed to
/// [`WasmPreview::gpu_attach`].
#[wasm_bindgen]
pub struct GpuDeviceHandle {
    inner: crate::gpu::pipeline::GpuDevice,
}

/// JS retries with a fresh canvas and an explicit WebGL2 instance when
/// WebGPU is present but cannot create a device.
/// Rejections carry the reason for the status line.
#[wasm_bindgen(js_name = gpuInit)]
pub async fn gpu_init(canvas: web_sys::HtmlCanvasElement, webgl_only: bool) -> Result<GpuDeviceHandle, JsValue> {
    let inner = crate::gpu::pipeline::request(canvas, webgl_only)
        .await
        .map_err(|e| JsValue::from_str(&e))?;
    Ok(GpuDeviceHandle { inner })
}

