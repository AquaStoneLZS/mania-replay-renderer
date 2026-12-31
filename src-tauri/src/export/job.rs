//! One complete export run, shared by the export-replay CLI and the GUI.

use std::{
    collections::HashMap, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use crate::audio::{self, DecodedAudio, song::SongAudio};

use crate::shell::volumes::Volumes;

use super::{Progress, Source, Timeline, VideoSettings, encoder, soundtrack};

/// Values resolved from the active preview after client and skin selection.
#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSettings {
    pub bg_brightness: Option<f64>,
    pub lane_colours: Option<crate::render::LaneColours>,
    pub scroll_setting: Option<f64>,
    pub global_offset_ms: i16,
    pub local_offset_ms: i16,
    pub master_volume: Option<f32>,
    pub music_volume: Option<f32>,
    pub effect_volume: Option<f32>,
    pub stable_beatmap_hitsounds: Option<bool>,
}

impl PlaybackSettings {
    // The GUI freezes all three levels when it queues the job. CLI flags
    // may override individual channels without changing client settings.
    pub fn volumes(&self, stable: bool, root: Option<&Path>) -> Volumes {
        let defaults = if self.master_volume.is_some() && self.music_volume.is_some() && self.effect_volume.is_some() {
            Volumes::default()
        } else if stable {
            Volumes::stable(root)
        } else {
            Volumes::lazer()
        };
        Volumes {
            master: self.master_volume.unwrap_or(defaults.master).clamp(0.0, 1.0),
            music: self.music_volume.unwrap_or(defaults.music).clamp(0.0, 1.0),
            effect: self.effect_volume.unwrap_or(defaults.effect).clamp(0.0, 1.0),
        }
    }
}

pub struct ExportJob {
    pub source: Source,
    /// Skin stack top-down (empty = default layers only).
    pub skin_dirs: Vec<PathBuf>,
    /// Resolved at queue time. A later client or preview change cannot switch the artwork.
    pub texture_mode: crate::skin::TextureMode,
    pub stable_skin_source: crate::skin::StableSkinSource,
    pub output: PathBuf,
    pub osu_root: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
    pub render: crate::session::settings::RenderSettings,
    pub playback: PlaybackSettings,
    /// The lazer-mode skin stack (`lazer:<guid>` / `import:<id>`; `None`
    /// = lazer's current skin) and the store imported skins live in.
    pub lazer_stack: Option<Vec<String>>,
    pub lazer_store: Option<PathBuf>,
    pub intro_actions: Vec<crate::intro::Action>,
    /// The app's lazer edits use the lazer carousel's ordering.
    pub lazer_intro_actions: Option<Vec<crate::intro::Action>>,
    /// Local seconds since midnight when the preview opened the session.
    pub lazer_clock_start: Option<u32>,
    pub include_music_edges: bool,
    pub video: VideoSettings,
    /// Replace an existing output, but only once the new MP4 is complete.
    pub replace_existing: bool,
    /// Song-select user panel overrides (app settings; CLI uses none).
    pub profile: crate::songselect_data::Profile,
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
    // Do not start another scene or FFmpeg decode after cancellation.
    let check_cancelled = || -> Result<(), String> {
        if cancelled.load(Ordering::Relaxed) { Err("export cancelled".into()) } else { Ok(()) }
    };
    check_cancelled()?;
    let ffmpeg = encoder::ffmpeg_path(job.ffmpeg.clone())?;
    // Held for the whole run: the session and its textures are built for the
    // output resolution.
    let _scale = crate::gpu::RenderScaleGuard::set(job.video.render_scale());
    let playback = &job.playback;
    let mut input = super::load(
        &job.source, job.osu_root.as_deref(), &job.skin_dirs, job.texture_mode,
        job.stable_skin_source, &job.profile, &job.font,
    )?;
    check_cancelled()?;
    job.render.apply_to(&mut input.session, job.video.aspect)?;
    // The lazer scene's gameplay sample files, kept past the scene's
    // own use of its files.
    let mut sound_files = HashMap::new();
    if job.render.render_mode == crate::session::RenderMode::Lazer {
        let (replay, auto_rate) = match &job.source {
            Source::Replay { osr, .. } => (Some(osr.as_path()), 1.0),
            Source::Auto { rate, .. } => (None, f64::from(*rate)),
        };
        let mut spec = crate::lazer::play::scene_spec_with_profile(
            &input.chart_path, job.lazer_stack.as_deref(), job.lazer_store.as_deref(), replay, auto_rate, &job.profile,
            job.texture_mode,
        )?;
        check_cancelled()?;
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
    if let Some(brightness) = playback.bg_brightness {
        input.session.set_bg_brightness(brightness);
    }
    if let Some(colours) = &playback.lane_colours {
        input.session.set_lane_colours(colours);
    }
    let actions = if input.session.has_lazer_select() {
        job.lazer_intro_actions.as_ref().unwrap_or(&job.intro_actions)
    } else {
        &job.intro_actions
    };
    input.session.set_intro_actions(actions.clone())?;
    if let Some(setting) = playback.scroll_setting {
        input.session.set_scroll_setting(Some(setting))?;
    }
    check_cancelled()?;
    let source = input.resources.audio_path.as_ref().ok_or("beatmap does not name a song")?;
    let song = read_audio(source)?;
    let song_ms = 1000.0 * song.frames as f64 / f64::from(song.sample_rate);
    let music_start_ms = audio::music_start_ms(playback.global_offset_ms, playback.local_offset_ms, f64::from(input.session.rate()));
    let music_end_ms = song_ms + music_start_ms;
    input.session.set_song_ms(music_end_ms as f32);
    input.session.set_audition_ms(
        crate::intro::Audition::new(input.resources.preview_time_ms, song_ms, 0.0).source_ms,
    );
    let timeline = Timeline::new(&input.session, music_end_ms, job.include_music_edges, job.video.fps);
    check_cancelled()?;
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
        check_cancelled()?;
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
    let opening: Vec<_> = cues.iter().filter_map(|cue| {
        let name = if cue.fallback_count && !samples.contains_key("count3s") { "count" } else { cue.sample };
        Some((timeline.video_ms(cue.time_ms), samples.get(name)?, [1.0; 2], 1.0))
    }).collect();
    let mut gameplay_audio = input.session.gameplay_audio();
    // lazer's song select and results samples share the sound files.
    gameplay_audio.cues.extend(input.session.ui_audio());
    // One file may be used by many Sample events and by playable notes.
    let stable = job.render.render_mode == crate::session::RenderMode::Stable;
    let volumes = playback.volumes(stable, job.osu_root.as_deref());
    let hits = if volumes.master * volumes.effect > 0.0 {
        crate::skin::hits::resolve(
            &gameplay_audio.sounds, Some(&input.files), &input.skins,
            stable && playback.stable_beatmap_hitsounds.unwrap_or(true),
        )
    } else {
        Default::default()
    };
    let mut hit_audio = Vec::with_capacity(hits.files.len());
    for bytes in hits.files {
        check_cancelled()?;
        hit_audio.push(soundtrack::decode_sound_bytes(&ffmpeg, bytes, song.sample_rate)
            .map_err(|e| eprintln!("warning: skipping unreadable hit sample: {e}")).ok());
    }
    let mut decode_sample = |name: &str| -> Option<DecodedAudio> {
        if name.starts_with("sample:") || (stable && name.starts_with("hit:")) {
            return None;
        }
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
    };
    let mut sounds = Vec::with_capacity(gameplay_audio.sounds.len());
    for name in &gameplay_audio.sounds {
        check_cancelled()?;
        sounds.push(decode_sample(name));
    }
    check_cancelled()?;
    let gameplay: Vec<_> = gameplay_audio.cues.iter()
        .filter(|cue| !timeline.in_cut(cue.time))
        .filter_map(|cue| {
            let sound = match hits.slots.get(cue.sound) {
                Some(Some(slot)) => hit_audio[*slot].as_ref()?,
                _ => sounds.get(cue.sound)?.as_ref()?,
            };
            Some((timeline.video_ms(cue.time), sound, cue.gain, f64::from(cue.rate)))
        })
        .collect();
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let dir = parent.join(format!(".phase2-{}", std::process::id()));
    fs::create_dir(&dir).map_err(|e| format!("create temporary export directory: {e}"))?;
    let temp = TemporaryExport { pcm: dir.join("soundtrack.f32le"), video: dir.join("partial.mp4"), dir };
    progress(Progress::Mixing);
    soundtrack::write_pcm(
        &timeline, &song, input.session.music_frequency(), music_start_ms, input.resources.preview_time_ms,
        applause.as_ref(), &opening, &gameplay, volumes, &temp.pcm, cancelled,
    )?;
    encoder::encode(
        &ffmpeg, &mut input.session, &timeline, &temp.pcm, song.sample_rate, job.video, &temp.video,
        cancelled, progress,
    )?;
    check_cancelled()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelling_during_preparation_skips_encoder_and_input_lookup() {
        let request: serde_json::Value =
            serde_json::from_str(include_str!("../../../tools/tests/fixtures/export-request.json")).unwrap();
        let job = ExportJob {
            source: serde_json::from_value(request["source"].clone()).unwrap(),
            render: serde_json::from_value(request["render"].clone()).unwrap(),
            output: "unused.mp4".into(),
            ffmpeg: Some("missing-encoder.exe".into()),
            replace_existing: true,
            video: Default::default(),
            playback: Default::default(),
            texture_mode: Default::default(),
            stable_skin_source: Default::default(),
            skin_dirs: vec![],
            osu_root: None,
            lazer_stack: None,
            lazer_store: None,
            intro_actions: vec![],
            lazer_intro_actions: None,
            lazer_clock_start: None,
            include_music_edges: false,
            profile: Default::default(),
            font: Default::default(),
        };
        let cancel = AtomicBool::new(false);
        let result = run(&job, &cancel, &mut |event| {
            assert!(matches!(event, Progress::Preparing));
            cancel.store(true, Ordering::Relaxed);
        });
        assert_eq!(result.err().as_deref(), Some("export cancelled"));
    }
}
