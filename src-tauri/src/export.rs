//! Native replay input and the video clock used by video export (CLI and GUI).

pub mod encoder;
pub mod job;
pub mod soundtrack;

use std::{collections::HashMap, fs, path::{Path, PathBuf}};

use md5::{Digest, Md5};

use crate::{
    beatmap_resources::{self, BeatmapResources, SetFiles},
    gpu::results_draw,
    osr::Replay,
    osu::Beatmap,
    osu_db,
    session::{RenderSession, SceneFrame},
};

pub struct LocalReplay {
    pub session: RenderSession,
    pub resources: BeatmapResources,
    pub applause: Option<PathBuf>,
    /// The skin stack the session was built from (skin sounds for export).
    pub skins: crate::skin::SkinStack,
    /// The matched chart (the lazer scene resolves its set from it).
    pub chart_path: PathBuf,
}

/// Load the same matched map, skin assets and scene metadata as the preview.
/// `skin_dirs` is the skin stack top-down (may be empty); the built-in
/// default skin is always the bottom layer.
pub fn open_replay(
    replay_path: &Path,
    osu_root: Option<&Path>,
    chart_path: Option<&Path>,
    skin_dirs: &[PathBuf],
    score_mode: &str,
    profile: &crate::songselect_data::Profile,
    font: &crate::fonts::Choice,
) -> Result<LocalReplay, String> {
    if let Some(dir) = skin_dirs.iter().find(|dir| !dir.is_dir()) {
        return Err(format!("skin directory not found: {}", dir.display()));
    }
    let osr_bytes = fs::read(replay_path).map_err(|e| format!("read replay: {e}"))?;
    let replay = Replay::parse(&osr_bytes).map_err(|e| format!("parse replay: {e}"))?;
    if replay.is_random() {
        return Err("Random (RD) replays are not supported: the shuffled columns are not reproduced".to_string());
    }
    let entries = osu_root.map(|root| osu_db::or_no_stable(osu_db::read_file(root))).unwrap_or_default();
    let entry = osu_db::find(&entries, &replay.beatmap_md5);
    // A chart from lazer's file store resolves its sidecar files through its
    // set; any other chart through its folder (decision D14).
    let in_lazer_store = |path: &Path| {
        crate::lazer::install::data_dir().is_some_and(|dir| path.starts_with(dir.join("files")))
    };
    let (chart_path, lazer_files) = match (chart_path, entry, osu_root) {
        (Some(path), _, _) if in_lazer_store(path) => {
            let found = crate::lazer::library::lookup(&replay.beatmap_md5)?
                .ok_or("replay beatmap not found in the lazer library")?;
            (path.to_path_buf(), Some(found.files))
        }
        (Some(path), _, _) => (path.to_path_buf(), None),
        (None, Some(entry), Some(root)) => {
            (root.join("Songs").join(&entry.folder_name).join(&entry.filename), None)
        }
        (None, _, _) => {
            let found = crate::lazer::library::lookup(&replay.beatmap_md5)?
                .ok_or("replay beatmap not found in osu!.db or the lazer library")?;
            (found.chart, Some(found.files))
        }
    };
    let files = lazer_files.unwrap_or_else(|| {
        SetFiles::Folder(chart_path.parent().unwrap_or(Path::new(".")).to_path_buf())
    });
    let chart_bytes = fs::read(&chart_path).map_err(|e| format!("read matched beatmap: {e}"))?;
    let chart_md5: String = Md5::digest(&chart_bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    if !chart_md5.eq_ignore_ascii_case(&replay.beatmap_md5) {
        return Err(format!(
            "beatmap contents do not match the replay: {}", chart_path.display()
        ));
    }
    let chart_text = std::str::from_utf8(&chart_bytes)
        .map_err(|e| format!("beatmap is not UTF-8: {e}"))?
        .trim_start_matches('\u{feff}');
    let chart = Beatmap::parse(chart_text).map_err(|e| e.to_string())?;
    if chart.mode != 3 || replay.mode != 3 {
        return Err("export requires an osu!mania replay and beatmap".into());
    }
    let resources = beatmap_resources::collect(chart_text, &files);
    let mut skins = crate::skin::SkinStack::new(skin_dirs);
    if let Some(root) = osu_root {
        skins = skins.with_stable_effects(root);
    }
    let mut images = HashMap::new();
    crate::read_skin_files(
        &skins, chart.circle_size.round().max(1.0) as usize,
        |_, name, bytes| { images.insert(name, bytes); },
    )?;
    images.extend(crate::fonts::scene_fonts(font.family.as_deref(), font.dir.as_deref())
        .into_iter().map(|(name, bytes)| (name.to_string(), bytes)));
    if let Some(bg) = &resources.background {
        match fs::read(&bg.path) {
            Ok(bytes) if bytes.len() <= 24 * 1024 * 1024 => {
                images.insert("__bg__.png".into(), bytes);
            }
            Ok(_) => eprintln!("warning: background exceeds the preview's 24 MiB limit"),
            Err(e) => eprintln!("warning: background unreadable: {e}"),
        }
    }
    let date_text = crate::format_osr_date_unix(
        (replay.timestamp_ticks - 621_355_968_000_000_000) / 10_000,
    );
    // A lazer chart lists its own set, exactly as the preview does.
    let set_entries = crate::lazer_set_entries(&files);
    let (ss_entries, ss_folder) = if set_entries.is_empty() {
        (&entries[..], entry.map(|e| e.folder_name.as_str()).filter(|s| !s.is_empty()))
    } else {
        (&set_entries[..], Some(crate::LAZER_SET_FOLDER))
    };
    let songselect = crate::songselect_data::build(
        ss_entries,
        ss_folder,
        &replay.beatmap_md5,
        &chart,
        &chart_path,
        &files,
        osu_root.unwrap_or(Path::new(".")),
        &replay.player_name,
        profile,
        &osu_root
            .and_then(|root| crate::scores_db::read_file(root).ok())
            .and_then(|all| crate::scores_db::find(&all, &replay.beatmap_md5).map(<[_]>::to_vec))
            .unwrap_or_default(),
        Some(&replay),
        replay.rate(),
    );
    images.extend(songselect.images);
    let mut session = RenderSession::from_replay(&osr_bytes, chart_text, images, &date_text)?;
    session.set_songselect(&songselect.payload.to_string())?;
    session.set_score_mode(score_mode)?;
    if !session.missing().is_empty() {
        eprintln!(
            "warning: {} skin elements come from the built-in default skin",
            session.missing().len()
        );
    }
    let applause = skins
        .find_file(&["applause.wav", "applause.mp3", "applause.ogg"])
        .map(|(_, path)| path);
    Ok(LocalReplay { session, resources, applause, skins, chart_path })
}

#[cfg(test)]
const SELECT_MS: f64 = crate::gpu::songselect_draw::c::CONFIRM_MS as f64;
#[cfg(test)]
const RESULTS_MS: f64 = results_draw::c::SEGMENT_MS as f64;
const APPLAUSE_MS: f64 = results_draw::c::COVER_HOLD_UNTIL_MS as f64;

/// Output video settings (GUI export dialog / CLI flags): 1080p renders
/// natively, 720p is the same 1080p frames scaled down by FFmpeg.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSettings {
    pub height: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub full_power: bool,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self { height: 1080, fps: 60, bitrate_mbps: 12, full_power: false }
    }
}

impl VideoSettings {
    pub fn new(height: u32, fps: u32, bitrate_mbps: u32) -> Result<Self, String> {
        if height != 1080 && height != 720 {
            return Err(format!("resolution must be 1080p or 720p, got {height}p"));
        }
        if !(1..=240).contains(&fps) {
            return Err(format!("frame rate must be 1–240 fps, got {fps}"));
        }
        if !(1..=200).contains(&bitrate_mbps) {
            return Err(format!("video bitrate must be 1–200 Mbps, got {bitrate_mbps}"));
        }
        Ok(Self { height, fps, bitrate_mbps, full_power: false })
    }

    /// Output frame size (16:9).
    pub fn size(&self) -> (u32, u32) {
        (self.height * 16 / 9, self.height)
    }
}

/// Export stage reported to the CLI output and the GUI progress overlay.
#[derive(Clone, Copy, Debug)]
pub enum Progress {
    Preparing,
    Mixing,
    Rendering { done: usize, total: usize },
    Finalizing,
}

pub struct Timeline {
    /// The intro before play start (chart ms): song select, and lazer's
    /// PlayerLoader.
    intro_ms: f64,
    play_start_ms: f64,
    play_end_ms: f64,
    rate: f64,
    fps: u32,
    lazer_select: bool,
    /// The results segment (chart ms), and whether it is lazer's.
    results_ms: f64,
    lazer_results: bool,
    /// Intro skip (click, land): the video jumps from click to land.
    skip: Option<(f64, f64)>,
}

impl Timeline {
    /// Keep the same lead-in as the preview. The optional music edge is
    /// the remaining song after the play window.
    pub fn new(session: &RenderSession, music_end_ms: f64, include_music_edges: bool, fps: u32) -> Self {
        let rate = f64::from(session.rate());
        let play_start_ms = f64::from(session.play_start_ms());
        let play_end_ms = f64::from(session.duration_ms());
        let play_end_ms = if include_music_edges { play_end_ms.max(music_end_ms) } else { play_end_ms };
        let skip = session.skip().and_then(|skip| skip.jump);
        let intro_ms = f64::from(session.intro_ms());
        Self {
            intro_ms, play_start_ms, play_end_ms, rate, fps, skip, lazer_select: session.has_lazer_select(),
            results_ms: f64::from(session.outro_ms()), lazer_results: session.lazer_results(),
        }
    }

    fn cut(&self) -> f64 { self.skip.map_or(0.0, |(click, land)| land - click) }

    fn play_span(&self) -> f64 { self.play_end_ms - self.play_start_ms - self.cut() }

    /// The chart time `play_ms` into the played (cut) play segment.
    fn chart_ms(&self, play_ms: f64) -> f64 {
        let chart = play_ms + self.play_start_ms;
        match self.skip {
            Some((click, land)) if chart >= click => chart + land - click,
            _ => chart,
        }
    }

    /// Whether a chart time falls in the skipped intro (never shown).
    pub fn in_cut(&self, chart_ms: f64) -> bool {
        self.skip.is_some_and(|(click, land)| chart_ms > click && chart_ms < land)
    }

    /// Song position (chart ms) right after the jump, and the video ms it
    /// is reached at.
    pub fn jump(&self) -> Option<(f64, f64)> {
        self.skip.map(|(click, land)| (land, self.video_ms(click)))
    }

    pub fn frames(&self) -> usize {
        let duration_ms = (self.intro_ms + self.play_span() + self.results_ms) / self.rate;
        (duration_ms * f64::from(self.fps) / 1000.0).ceil() as usize
    }

    pub fn frame(&self, index: usize) -> SceneFrame {
        let play_ms = index as f64 * self.rate * 1000.0 / f64::from(self.fps) - self.intro_ms;
        if play_ms < 0.0 {
            SceneFrame::Select(play_ms as f32)
        } else if play_ms < self.play_span() {
            SceneFrame::Play(self.chart_ms(play_ms) as f32)
        } else {
            SceneFrame::Results((play_ms - self.play_span()) as f32)
        }
    }

    /// Video ms of a chart time; times inside the cut map to the click.
    pub fn video_ms(&self, chart_ms: f64) -> f64 {
        let played = match self.skip {
            Some((_, land)) if chart_ms >= land => chart_ms - self.cut(),
            Some((click, _)) if chart_ms > click => click,
            _ => chart_ms,
        };
        (self.intro_ms + played - self.play_start_ms) / self.rate
    }

    pub fn confirm_ms(&self) -> f64 {
        self.video_ms(self.play_start_ms)
    }

    pub fn results_ms(&self) -> f64 {
        self.video_ms(self.play_end_ms)
    }

    pub fn rate(&self) -> f64 { self.rate }

    pub(crate) fn lazer_select(&self) -> bool { self.lazer_select }

    pub(crate) fn lazer_results(&self) -> bool { self.lazer_results }

    pub fn fps(&self) -> u32 { self.fps }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intro_skip_cuts_the_video_between_click_and_landing() {
        let timeline = Timeline {
            intro_ms: SELECT_MS, play_start_ms: 0.0, play_end_ms: 10_000.0, rate: 1.0, fps: 10, skip: Some((1_000.0, 4_000.0)), lazer_select: false,
            results_ms: RESULTS_MS, lazer_results: false,
        };
        assert_eq!(timeline.frames(), ((SELECT_MS + 7_000.0 + RESULTS_MS) / 100.0).ceil() as usize);
        assert_eq!(timeline.video_ms(4_000.0), timeline.video_ms(1_000.0));
        assert_eq!(timeline.video_ms(9_000.0), SELECT_MS + 6_000.0);
        assert!(timeline.in_cut(2_000.0) && !timeline.in_cut(1_000.0) && !timeline.in_cut(4_000.0));
        let at_click = ((SELECT_MS + 1_000.0) / 100.0) as usize;
        assert!(matches!(timeline.frame(at_click - 1), SceneFrame::Play(ms) if ms < 1_000.0));
        assert!(matches!(timeline.frame(at_click), SceneFrame::Play(ms) if ms == 4_000.0));
        assert_eq!(timeline.jump(), Some((4_000.0, SELECT_MS + 1_000.0)));
    }

    #[test]
    fn lazer_results_last_their_real_milliseconds() {
        let timeline = Timeline {
            intro_ms: SELECT_MS, play_start_ms: 0.0, play_end_ms: 10_000.0, rate: 1.5, fps: 10, skip: None, lazer_select: true,
            results_ms: RESULTS_MS * 1.5, lazer_results: true,
        };
        // 6500 real ms of results after the played video.
        assert_eq!(timeline.frames(), ((SELECT_MS + 10_000.0) / 1.5 / 100.0 + 65.0).ceil() as usize);
        assert!(matches!(timeline.frame(timeline.frames() - 1), SceneFrame::Results(ms) if ms > 9_000.0));
    }
}
