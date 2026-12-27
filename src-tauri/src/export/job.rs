//! One complete export run, shared by the export-replay CLI and the GUI.

use std::{
    collections::HashMap, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use crate::audio::{self, DecodedAudio, song::SongAudio};

use super::{Progress, Source, Timeline, VideoSettings, encoder, soundtrack};

/// Stage placement: the skin's ColumnStart, or centred plus a pan in osu
/// units (the preview's 跟随皮肤 switch and pan slider).
#[derive(Clone, Copy, Debug)]
pub struct StageLayout {
    pub follow_skin: bool,
    pub pan_x: f32,
}

pub struct ExportJob {
    pub source: Source,
    /// Skin stack top-down (empty = the built-in default skin only).
    pub skin_dirs: Vec<PathBuf>,
    pub output: PathBuf,
    pub osu_root: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
    pub render_mode: crate::session::RenderMode,
    /// The lazer-mode skin stack (`lazer:<guid>` / `import:<id>`; `None`
    /// = lazer's current skin) and the store imported skins live in.
    pub lazer_stack: Option<Vec<String>>,
    pub lazer_store: Option<PathBuf>,
    pub score_mode: String,
    pub score_meter: crate::gpu::score_meter::Mode,
    pub score_meter_size: f32,
    pub progress_bar: crate::hub::ProgressBar,
    pub scoreboard: bool,
    pub intro_actions: Vec<crate::intro::Action>,
    /// The app's lazer edits use the lazer carousel's ordering.
    pub lazer_intro_actions: Option<Vec<crate::intro::Action>>,
    /// Local seconds since midnight when the preview opened the session.
    pub lazer_clock_start: Option<u32>,
    pub include_music_edges: bool,
    pub video: VideoSettings,
    pub bg_brightness: Option<f64>,
    pub lane_colours: Option<crate::render::LaneColours>,
    /// `None` keeps the session default (follow the skin).
    pub stage: Option<StageLayout>,
    pub global_offset_ms: i16,
    pub local_offset_ms: i16,
    pub scroll_setting: Option<f64>,
    /// Replace an existing output, but only once the new MP4 is complete.
    pub replace_existing: bool,
    /// Song-select user panel overrides (app settings; CLI uses none).
    pub profile: crate::songselect_data::Profile,
    /// Intro skip: follow the replay, click at a time, or never.
    pub skip: crate::intro::SkipMode,
    /// Scene text font (settings; CLI `--font`).
    pub font: crate::fonts::Choice,
}

pub struct Finished {
    pub song_ms: f64,
}

pub fn run(
    job: &ExportJob,
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Finished, String> {
    let output = &job.output;
    if !output.extension().and_then(|a| a.to_str()).is_some_and(|a| a.eq_ignore_ascii_case("mp4")) {
        return Err("output file must end in .mp4".into());
    }
    if !job.replace_existing && output.exists() {
        return Err(format!("output already exists: {}", output.display()));
    }
    progress(Progress::Preparing);
    let ffmpeg = encoder::ffmpeg_path(job.ffmpeg.clone())?;
    // Held for the whole run: the session and its textures are built for the
    // output resolution.
    let _scale = crate::gpu::RenderScaleGuard::set(job.video.render_scale());
    let mut input = super::open(
        &job.source, job.osu_root.as_deref(), &job.skin_dirs, &job.score_mode, &job.profile, &job.font,
    )?;
    input.session.set_aspect_ratio(job.video.aspect);
    input.session.set_render_mode(job.render_mode);
    // The lazer scene's gameplay sample files, kept past the scene's
    // own use of its files.
    let mut sound_files = HashMap::new();
    if job.render_mode == crate::session::RenderMode::Lazer {
        let (replay, auto_rate) = match &job.source {
            Source::Replay { osr, .. } => (Some(osr.as_path()), 1.0),
            Source::Auto { rate, .. } => (None, f64::from(*rate)),
        };
        let mut spec = crate::lazer::play::scene_spec_with_profile(
            &input.chart_path, job.lazer_stack.as_deref(), job.lazer_store.as_deref(), replay, auto_rate, &job.profile,
        )?;
        if let (Some(clock), Some(chrome)) = (
            job.lazer_clock_start.filter(|&seconds| seconds < 86_400),
            spec.select.as_mut().and_then(|s| s.chrome.as_mut()),
        ) {
            chrome.toolbar.clock_start = clock;
        }
        for name in &spec.sounds.files {
            if let Some(bytes) = spec.files.get(name) {
                sound_files.insert(name.clone(), bytes.clone());
            }
        }
        input.session.set_lazer_scene(spec)?;
    }
    if let Some(brightness) = job.bg_brightness {
        input.session.set_bg_brightness(brightness);
    }
    if let Some(colours) = &job.lane_colours {
        input.session.set_lane_colours(colours);
    }
    input.session.set_score_meter(job.score_meter, job.score_meter_size);
    input.session.set_progress_bar(job.progress_bar);
    input.session.set_scoreboard(job.scoreboard);
    let actions = if input.session.has_lazer_select() {
        job.lazer_intro_actions.as_ref().unwrap_or(&job.intro_actions)
    } else {
        &job.intro_actions
    };
    input.session.set_intro_actions(actions.clone())?;
    input.session.set_skip_mode(job.skip);
    if let Some(stage) = job.stage {
        input.session.set_stage_layout(stage.follow_skin, stage.pan_x);
    }
    if let Some(setting) = job.scroll_setting {
        input.session.set_scroll_setting(Some(setting))?;
    }
    let source = input.resources.audio_path.as_ref().ok_or("beatmap does not name a song")?;
    let song = read_audio(source)?;
    let song_ms = 1000.0 * song.frames as f64 / f64::from(song.sample_rate);
    let music_start_ms = audio::music_start_ms(job.global_offset_ms, job.local_offset_ms, f64::from(input.session.rate()));
    let music_end_ms = song_ms + music_start_ms;
    input.session.set_song_ms(music_end_ms as f32);
    input.session.set_audition_ms(
        crate::intro::Audition::new(input.resources.preview_time_ms, song_ms, 0.0).source_ms,
    );
    let timeline = Timeline::new(&input.session, music_end_ms, job.include_music_edges, job.video.fps);
    // lazer's results screen plays its own applause among its samples.
    let applause = input.applause.as_deref().filter(|_| !timeline.lazer_results()).and_then(|path| match soundtrack::decode_skin_sound(&ffmpeg, path, song.sample_rate) {
        Ok(audio) => Some(audio),
        Err(e) => {
            eprintln!("warning: skipping unreadable applause: {e}");
            None
        }
    });
    let cues = input.session.opening_cues(true);
    let mut samples = HashMap::new();
    let skin_sound = |name: &str| ["wav", "mp3", "ogg"].map(|ext| format!("{name}.{ext}"));
    let wanted = cues.iter().map(|cue| (cue.sample, cue.lazer)).chain([("count", false)]);
    for (name, lazer) in wanted {
        let audio = if lazer {
            crate::lazer::play::sample(name)
                .and_then(|bytes| soundtrack::decode_sound_bytes(&ffmpeg, bytes, song.sample_rate).ok())
        } else {
            input.skins
                .find_file(&skin_sound(name).each_ref().map(String::as_str))
                .and_then(|(_, path)| soundtrack::decode_skin_sound(&ffmpeg, &path, song.sample_rate).ok())
        };
        if let Some(audio) = audio {
            samples.insert(name, audio);
        }
    }
    let effect_gain = input.session.lazer_effect_gain() as f32;
    let opening: Vec<_> = cues.iter().filter_map(|cue| {
        let name = if cue.fallback_count && !samples.contains_key("count3s") { "count" } else { cue.sample };
        let gain = if cue.lazer { effect_gain } else { 1.0 };
        Some((timeline.video_ms(cue.time_ms), samples.get(name)?, [gain; 2], 1.0))
    }).collect();
    let mut gameplay_audio = input.session.gameplay_audio();
    // lazer's song select and results samples share the sound files.
    gameplay_audio.cues.extend(input.session.ui_audio());
    // The stable style's gameplay sounds (NC's beat) are skin samples.
    let stable = job.render_mode == crate::session::RenderMode::Stable;
    let sounds: Vec<Option<DecodedAudio>> = gameplay_audio.sounds.iter().map(|name| {
        if stable {
            let (_, path) = input.skins.find_file(&skin_sound(name).each_ref().map(String::as_str))?;
            return soundtrack::decode_skin_sound(&ffmpeg, &path, song.sample_rate)
                .map_err(|e| eprintln!("warning: skipping unreadable skin sample {name}: {e}"))
                .ok();
        }
        let bytes = sound_files.remove(name)?;
        soundtrack::decode_sound_bytes(&ffmpeg, bytes, song.sample_rate)
            .map_err(|e| eprintln!("warning: skipping unreadable gameplay sample {name}: {e}"))
            .ok()
    }).collect();
    let gameplay: Vec<_> = gameplay_audio.cues.iter()
        .filter(|cue| !timeline.in_cut(cue.time))
        .filter_map(|cue| Some((timeline.video_ms(cue.time), sounds.get(cue.sound)?.as_ref()?, cue.gain, f64::from(cue.rate))))
        .collect();
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let dir = parent.join(format!(".phase2-{}", std::process::id()));
    fs::create_dir(&dir).map_err(|e| format!("create temporary export directory: {e}"))?;
    let temp = TemporaryExport { pcm: dir.join("soundtrack.f32le"), video: dir.join("partial.mp4"), dir };
    progress(Progress::Mixing);
    soundtrack::write_pcm(
        &timeline, &song, input.session.music_frequency(), music_start_ms, input.resources.preview_time_ms,
        applause.as_ref(), &opening, &gameplay, &temp.pcm, cancelled,
    )?;
    encoder::encode(
        &ffmpeg, &mut input.session, &timeline, &temp.pcm, song.sample_rate, job.video, &temp.video,
        cancelled, progress,
    )?;
    if cancelled.load(Ordering::Relaxed) {
        return Err("export cancelled".into());
    }
    publish(&temp.video, output, job.replace_existing)?;
    Ok(Finished { song_ms })
}

fn read_audio(path: &Path) -> Result<SongAudio, String> {
    let bytes = fs::read(path).map_err(|e| format!("read audio {}: {e}", path.display()))?;
    SongAudio::open(bytes, None).map_err(|e| format!("decode audio {}: {e}", path.display()))
}

struct TemporaryExport {
    pcm: PathBuf,
    video: PathBuf,
    dir: PathBuf,
}

impl Drop for TemporaryExport {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.pcm);
        let _ = fs::remove_file(&self.video);
        let _ = fs::remove_dir(&self.dir);
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn MoveFileExW(existing: *const u16, new_name: *const u16, flags: u32) -> i32;
}

#[cfg(windows)]
fn publish(from: &Path, to: &Path, replace: bool) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    let to_wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let from = to_wide(from);
    let to = to_wide(to);
    let flags = if replace { MOVEFILE_REPLACE_EXISTING } else { 0 };
    // MoveFileExW atomically renames on the same volume; without the replace
    // flag it rejects an existing target.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 {
        return Err(format!("publish MP4: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(not(windows))]
fn publish(_from: &Path, _to: &Path, _replace: bool) -> Result<(), String> {
    Err("export is supported on Windows".into())
}
