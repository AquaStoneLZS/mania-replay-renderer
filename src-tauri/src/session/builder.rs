//! Replay and Auto differ at the input boundary. Both build the same session.

use std::collections::HashMap;

use super::{AspectRatio, LazerState, RenderMode, RenderSession, ScoreState, SongSelect};
use crate::beatmap_resources::{self, BeatmapResources, SetFiles};
use crate::intro::{Opening, SkipMode};
use crate::judge::{decode_osr_key_events, note_data, ManiaJudge};
use crate::osr::Replay;
use crate::osu::Beatmap;
use crate::render::{chart_scroll_speed_px_per_ms, scroll, SkinPixels, StageRenderer};
use crate::skin::{ElementKind, LoadedSkin};

impl RenderSession {
    pub fn from_replay(
        osr_bytes: &[u8],
        chart_text: &str,
        images: HashMap<String, Vec<u8>>,
        date_text: &str,
    ) -> Result<Self, String> {
        let replay = Replay::parse(osr_bytes).map_err(|e| format!("replay: {e}"))?;
        Self::from_text(chart_text, images, Some(&replay), replay.rate(), date_text)
    }

    /// Auto has no replay marker or mods. Its key stream is generated from the chart.
    pub fn from_auto(
        chart_text: &str,
        images: HashMap<String, Vec<u8>>,
        rate: f32,
        date_text: &str,
    ) -> Result<Self, String> {
        let rate = if rate > 0.0 { rate } else { 1.0 };
        Self::from_text(chart_text, images, None, rate, date_text)
    }

    fn from_text(
        chart_text: &str,
        images: HashMap<String, Vec<u8>>,
        replay: Option<&Replay>,
        rate: f32,
        date_text: &str,
    ) -> Result<Self, String> {
        let chart_text = chart_text.strip_prefix('\u{feff}').unwrap_or(chart_text);
        let chart = Beatmap::parse(chart_text).map_err(|e| format!("chart: {e}"))?;
        let resources = beatmap_resources::collect(chart_text, &SetFiles::Folder(Default::default()));
        Self::from_parsed(chart_text, &chart, &resources, replay, rate, images, date_text)
    }

    /// Native export already has the validated replay, chart and opening resources.
    pub(crate) fn from_parsed(
        chart_text: &str,
        chart: &Beatmap,
        resources: &BeatmapResources,
        replay: Option<&Replay>,
        rate: f32,
        images: HashMap<String, Vec<u8>>,
        date_text: &str,
    ) -> Result<Self, String> {
        // Replay skins may use mixed-case names. The aliases borrow the original bytes.
        let lower = replay.map(|_| images.iter()
            .map(|(name, bytes)| (name.to_lowercase(), bytes)).collect::<HashMap<_, _>>());
        let probe = &|rel: &str| images.get(rel)
            .or_else(|| lower.as_ref()?.get(&rel.to_lowercase()).copied()).cloned();
        let mods = replay.map(|r| crate::mods::ReplayMods(r.mods)).unwrap_or_default();
        let mut notes = note_data(chart).map_err(|e| format!("notes: {e}"))?;
        let keys = notes.keys;
        let columns = if let Some(replay) = replay {
            let columns = replay.column_order(keys)?;
            notes.reorder_columns(&columns);
            columns
        } else {
            (0..keys).collect()
        };

        let (first_hit_ms, last_hit_ms) = playable_bounds(&notes);
        let (mut loaded, opening) = session_skin(probe, keys, chart, resources, first_hit_ms, replay)?;
        #[cfg(target_arch = "wasm32")]
        let skin_texture_slots = skin_texture_slots(&loaded);
        let pending_grades = defer_grades(&mut loaded, probe);
        let missing = skin_report(&loaded);

        let bpm = chart
            .timing_points
            .iter()
            .find_map(|tp| match tp {
                crate::osu::TimingPoint::Uninherited { beat_length, .. } => {
                    Some(60_000.0 / *beat_length as f32)
                }
                _ => None,
            })
            .unwrap_or(120.0);
        let scroll_setting = replay.and_then(|r| {
            let marker = scroll::y_marker(r).unwrap_or(0.0);
            scroll::scroll_setting(marker, bpm, rate)
        }).unwrap_or(28.0);
        let scroll_px_per_ms = chart_scroll_speed_px_per_ms(scroll_setting, rate);

        let mut judge = ManiaJudge::create(chart.overall_difficulty, mods.window_mode())
            .map_err(|e| format!("judge: {e}"))?;
        judge.set_rate(rate);
        let key_events = match replay {
            Some(r) => decode_osr_key_events(r),
            None => crate::judge::auto_key_events(&notes),
        };
        let stable_frames = replay.map(crate::judge::decode_stable_frames).unwrap_or_default();
        let hub_mod_multiplier =
            crate::hub::mod_multiplier(mods.hub_mods(crate::hub::ScoreMode::V1));
        // Only visibility is needed until the tail probe finishes the prepass.
        let hub_params = crate::hub::HubParams::from_events(
            &judge, &[], keys, mods.hp_drain(chart.hp_drain), hub_mod_multiplier,
        );
        // Both renderers use the session's byte map, including in WASM.
        let mut pixels = SkinPixels::new(probe);
        let renderer = StageRenderer::with_pixels(&loaded, &mut pixels);
        let mut gpu_skin = crate::gpu::GpuSkin::with_pixels(&loaded, &mut pixels);
        if images.contains_key("__bg__.png") && let Some(bg) = pixels.get("__bg__.png") {
            gpu_skin.add_dynamic("__bg__", bg);
        }
        drop(pixels);
        let player_name = replay.map_or("osu!", |r| r.player_name.as_str());
        let info = super::selection::SceneInfo {
            chart,
            player: player_name,
            date_text,
            counts: note_census(&notes),
            length_ms: last_hit_ms / rate,
            bpm_text: super::selection::bpm_display_text(chart, last_hit_ms, bpm, rate),
        };
        let select = SongSelect::new(&mut gpu_skin, &images, info);
        let mod_icons = crate::gpu::mod_icons::slots(mods, |bit| {
            gpu_skin.meta(&crate::skin::ElementKind::ModIcon(bit)).is_some()
        });
        if let Some(font) = &select.font {
            crate::gpu::mod_icons::add_badges(&mut gpu_skin, font, &mod_icons);
        }

        let mut session = RenderSession {
            notes,
            renderer,
            key_events,
            stable_frames,
            judge,
            processor: None,
            history: Default::default(),
            score: ScoreState::new(hub_params),
            visible: Default::default(),
            rate,
            rate_mod: replay.and_then(Replay::rate_mod),
            stable_scroll_setting: scroll_setting,
            scroll_override: None,
            scroll_px_per_ms,
            scroll_playback_rate: rate,
            #[cfg(target_arch = "wasm32")]
            bpm,
            now_offset_ms: first_hit_ms,
            play_start_ms: opening.start,
            duration_ms: last_hit_ms,
            notes_end_ms: last_hit_ms,
            #[cfg(target_arch = "wasm32")]
            keys,
            aspect: AspectRatio::default(),
            stage_follow_skin: true,
            stage_pan_x: 0.0,
            bg_brightness: None,
            render_mode: RenderMode::Stable,
            missing,
            mods,
            cover_clock: super::visual_cover::CoverClock::new(chart_text, mods, rate),
            columns,
            meter_mode: Default::default(),
            meter_size: 1.0,
            progress_bar: Default::default(),
            full_combo: replay.is_none_or(|r| r.full_combo),
            failed_grade: None,
            mod_icons,
            #[cfg(target_arch = "wasm32")]
            skin_texture_slots,
            pending_grades,
            // Results show the retry control in the player's own view.
            watching_replay: false,
            results_curve: None,
            select,
            skip: opening.skip(SkipMode::Follow, f64::from(rate)),
            skip_mode: SkipMode::Follow,
            opening,
            board_visible: true,
            player_name: player_name.to_owned(),
            first_hit_ms,
            last_hit_ms,
            gpu_skin,
            gpu_draw_list: Vec::new(),
            gpu_tier: crate::gpu::GPU_TIER_FULL,
            lazer: LazerState::new(chart_text, replay, rate),
        };
        session.prepare_opening();
        session.fit_play_window();
        Ok(session)
    }

    /// Replace every slot that resolved to this file, including animation frames.
    #[cfg(target_arch = "wasm32")]
    pub fn load_skin_element(&mut self, name: &str, bytes: &[u8]) -> bool {
        let Some(slots) = self.skin_texture_slots.get(name) else {
            return false;
        };
        // A file can also serve another element. Only the badge waits for
        // the final score; ordinary slots still share one decoded image.
        let mut pixels = None;
        let is2x = name.to_lowercase().contains("@2x");
        let mut loaded = true;
        for (kind, frame) in slots {
            if matches!(kind, ElementKind::RankingGrade { .. }) {
                if frame.is_none() {
                    self.pending_grades.insert(kind.clone(), (name.to_owned(), GradeImage::new(bytes.to_vec())));
                }
                continue;
            }
            let Some(pm) = pixels.get_or_insert_with(|| crate::render::decode_pixmap_bytes(bytes)) else {
                return false;
            };
            loaded &= self.gpu_skin.replace_texture(kind, *frame, pm.clone(), is2x).is_some();
        }
        loaded
    }

    fn prepare_opening(&mut self) {
        let Some(font) = self.select.font.as_ref().filter(|_| self.opening.countdown.is_some()) else { return };
        for (index, (name, label)) in crate::intro::COUNTDOWN_IMAGES.into_iter()
            .zip(["Ready", "3", "2", "1", "Go"]).enumerate()
        {
            if self.gpu_skin.meta(&crate::skin::ElementKind::Countdown(index)).is_some_and(|m| m.decoded) {
                continue;
            }
            if let Some((w, h, pixels)) = font.rasterize(label, 54.0, self.gpu_skin.render_scale()) {
                self.gpu_skin.add_raster(name, (w, h), pixels);
            }
        }
    }
}

fn session_skin(
    probe: crate::skin::elements::Probe,
    keys: usize,
    chart: &Beatmap,
    resources: &BeatmapResources,
    first_hit_ms: f32,
    replay: Option<&Replay>,
) -> Result<(LoadedSkin, Opening), String> {
    let mut skin = crate::skin::load_selection(probe, keys)?;
    let opening = Opening::new(chart, resources, first_hit_ms, f64::from(skin.layout.hit_position), replay);
    // Resolution and the fallback report still cover the whole skin.
    skin.found.retain(|(kind, _)| opening.needs(kind));
    skin.anims.retain(|(kind, _)| opening.needs(kind));
    Ok((skin, opening))
}

// Keep compressed badges lazy. A cache marker, however, must be resolved
// before a later candidate session can evict its pixels from the cache.
pub(super) type PendingGrades = HashMap<ElementKind, (String, GradeImage)>;

pub(super) enum GradeImage {
    Encoded(Vec<u8>),
    #[cfg(any(target_arch = "wasm32", test))]
    Cached(std::sync::Arc<tiny_skia::Pixmap>),
}

impl GradeImage {
    pub(super) fn new(bytes: Vec<u8>) -> Self {
        #[cfg(any(target_arch = "wasm32", test))]
        if let Some(pm) = crate::content_cache::marker_key(&bytes).and_then(crate::content_cache::preview::pixmap) {
            return Self::Cached(pm);
        }
        Self::Encoded(bytes)
    }

    pub(super) fn decode(self) -> Option<std::sync::Arc<tiny_skia::Pixmap>> {
        match self {
            Self::Encoded(bytes) => crate::render::decode_pixmap_bytes(&bytes),
            #[cfg(any(target_arch = "wasm32", test))]
            Self::Cached(pm) => Some(pm),
        }
    }
}

fn defer_grades(skin: &mut LoadedSkin, probe: crate::skin::elements::Probe) -> PendingGrades {
    let mut grades = HashMap::new();
    skin.found.retain(|(kind, name)| {
        if !matches!(kind, ElementKind::RankingGrade { .. }) {
            return true;
        }
        // The results draw list only looks up static badges, never a sequence.
        if !skin.anims.iter().any(|(animated, _)| animated == kind) {
            let name = name.to_string_lossy().into_owned();
            if let Some(bytes) = probe(&name) {
                // The preview seeds empty placeholders before its upload batch.
                // An actual zero-byte upload is still an invalid image.
                if !cfg!(target_arch = "wasm32") || !bytes.is_empty() {
                    grades.insert(kind.clone(), (name, GradeImage::new(bytes)));
                }
            }
        }
        false
    });
    skin.anims.retain(|(kind, _)| !matches!(kind, ElementKind::RankingGrade { .. }));
    grades
}

#[cfg(target_arch = "wasm32")]
pub(super) type SkinTextureSlots = HashMap<String, Vec<(crate::skin::ElementKind, Option<usize>)>>;

#[cfg(target_arch = "wasm32")]
fn skin_texture_slots(skin: &crate::skin::LoadedSkin) -> SkinTextureSlots {
    let frames: HashMap<_, _> = skin.anims.iter().map(|(kind, frames)| (kind, frames)).collect();
    let mut slots = SkinTextureSlots::new();
    for (kind, name) in &skin.found {
        let frame = frames
            .get(kind)
            .and_then(|frames| frames.iter().position(|p| p == name));
        slots
            .entry(name.to_string_lossy().into_owned())
            .or_default()
            .push((kind.clone(), frame));
    }
    slots
}

/// Elements the user's skins lack: filled from the built-in default
/// skin, or (truly missing everywhere) drawn as placeholders.
fn skin_report(skin: &crate::skin::LoadedSkin) -> Vec<String> {
    skin.from_base
        .iter()
        .map(|kind| format!("{kind:?}"))
        .chain(skin.missing.iter().map(|(kind, names)| {
            format!("{kind:?}: {}", names.first().cloned().unwrap_or_default())
        }))
        .collect()
}

fn playable_bounds(notes: &crate::judge::NoteData) -> (f32, f32) {
    let first = notes.rows.first().map(|r| r.time).unwrap_or(0.0);
    let mut last = first;
    for (ri, row) in notes.rows.iter().enumerate() {
        for (k, cell) in row.cells.iter().enumerate() {
            let t = if *cell == crate::judge::NoteCell::HoldHead {
                let tr = notes.tail_row[ri][k];
                if tr >= 0 {
                    notes.rows[tr as usize].time
                } else {
                    row.time
                }
            } else {
                row.time
            };
            last = last.max(t);
        }
    }
    (first, last)
}

/// Shared by the song-select panel and the preview metadata.
pub(crate) fn note_census(notes: &crate::judge::NoteData) -> (usize, usize) {
    let mut taps = 0usize;
    let mut holds = 0usize;
    for row in &notes.rows {
        for cell in &row.cells {
            match cell {
                crate::judge::NoteCell::Normal => taps += 1,
                crate::judge::NoteCell::HoldHead => holds += 1,
                _ => {}
            }
        }
    }
    (taps, holds)
}
