//! Native play input and the video clock used by video export (CLI and GUI).

pub mod encoder;
pub mod job;
pub mod queue;
pub mod soundtrack;
mod video;

pub use video::VideoSettings;

use std::{collections::HashMap, path::{Path, PathBuf}};

use crate::{
    beatmap_resources::BeatmapResources,
    gpu::results_draw,
    intro::Skip,
    osu_db,
    play_input::{self, Play, PlayInput},
    session::{RenderSession, SceneFrame},
};

/// What an export plays.
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Source {
    /// A replay, and its beatmap when the caller already matched it.
    Replay { osr: PathBuf, chart: Option<PathBuf> },
    /// The beatmap's Auto play (decision D12) at a playback rate. `date_text`:
    /// the play date the preview shows; `None` = now.
    Auto { chart: PathBuf, rate: f32, date_text: Option<String> },
}

pub struct LocalPlay {
    pub session: RenderSession,
    pub resources: BeatmapResources,
    pub(crate) files: crate::beatmap_resources::SetFiles,
    pub applause: Option<PathBuf>,
    /// The skin stack the session was built from (skin sounds for export).
    pub skins: crate::skin::SkinStack,
    /// The matched chart (the lazer scene resolves its set from it).
    pub chart_path: PathBuf,
}

/// Load the same matched map, skin assets and scene metadata as the preview.
/// `skin_dirs` is the skin stack top-down (may be empty); the built-in
/// default skin is always the bottom layer.
pub fn open(
    source: &Source,
    osu_root: Option<&Path>,
    skin_dirs: &[PathBuf],
    score_mode: &str,
    profile: &crate::songselect_data::Profile,
    font: &crate::fonts::Choice,
) -> Result<LocalPlay, String> {
    let mut input = load(
        source, osu_root, skin_dirs, crate::skin::TextureMode::Hd, Default::default(), profile, font,
    )?;
    input.session.set_score_mode(score_mode)?;
    Ok(input)
}

/// Load the selected skin variants before configuring the score and render settings.
pub fn load(
    source: &Source,
    osu_root: Option<&Path>,
    skin_dirs: &[PathBuf],
    texture_mode: crate::skin::TextureMode,
    stable_skin_source: crate::skin::StableSkinSource,
    profile: &crate::songselect_data::Profile,
    font: &crate::fonts::Choice,
) -> Result<LocalPlay, String> {
    if let Some(dir) = skin_dirs.iter().find(|dir| !dir.is_dir()) {
        return Err(format!("skin directory not found: {}", dir.display()));
    }
    let replay;
    let (play, chart, auto_date) = match source {
        Source::Replay { osr, chart } => {
            replay = play_input::read_replay(osr)?.1;
            (Play::Replay(&replay), chart.as_ref(), None)
        }
        Source::Auto { chart, rate, date_text } => (Play::Auto(*rate), Some(chart), date_text.as_deref()),
    };
    let entries = osu_root.map(|root| osu_db::or_no_stable(osu_db::read_file(root))).unwrap_or_default();
    let (chart_path, files) = match (chart, &play) {
        (Some(chart), _) => (chart.clone(), None),
        (None, Play::Replay(replay)) => match (osu_db::find(&entries, &replay.beatmap_md5), osu_root) {
            (Some(entry), Some(root)) => (root.join("Songs").join(&entry.folder_name).join(&entry.filename), None),
            _ => {
                let found = crate::lazer::library::lookup(&replay.beatmap_md5)?
                    .ok_or("replay beatmap not found in osu!.db or the lazer library")?;
                (found.chart, Some(found.files))
            }
        },
        (None, Play::Auto(_)) => unreachable!("Auto always has a chart"),
    };
    let input = PlayInput::load(&chart_path, files, play)?;
    let scores = osu_root
        .and_then(|root| crate::scores_db::read_file(root).ok())
        .and_then(|all| crate::scores_db::find(&all, &input.md5).map(<[_]>::to_vec))
        .unwrap_or_default();
    let songselect = input.songselect(&entries, osu_root, profile, &scores);
    let skins = play_input::skin_stack(skin_dirs, osu_root, texture_mode, stable_skin_source);
    let mut images = HashMap::new();
    images.extend(crate::fonts::scene_fonts(font, osu_root)
        .into_iter().map(|(name, bytes)| (name.to_string(), bytes)));
    if let Some(bg) = input.background() {
        images.insert("__bg__.png".into(), bg);
    }
    play_input::read_skin_files(
        &skins, skins.load(input.keys), &songselect,
        |_, name, bytes| { images.insert(name, bytes); },
    )?;
    images.extend(songselect.images);
    let date = input.date_text(auto_date);
    let mut session = RenderSession::from_parsed(
        input.text(), &input.chart, &input.resources, input.replay, input.rate, images, &date,
    )?;
    session.set_songselect(&songselect.payload.to_string())?;
    if !session.missing().is_empty() {
        eprintln!(
            "warning: {} skin elements come from the built-in default skin",
            session.missing().len()
        );
    }
    let applause = skins
        .find_file(&["applause.wav", "applause.mp3", "applause.ogg"])
        .map(|(_, path)| path);
    Ok(LocalPlay { session, resources: input.resources, files: input.files, applause, skins, chart_path })
}

#[cfg(test)]
const SELECT_MS: f64 = crate::gpu::songselect_draw::c::CONFIRM_MS as f64;
#[cfg(test)]
const RESULTS_MS: f64 = results_draw::c::SEGMENT_MS as f64;
const APPLAUSE_MS: f64 = results_draw::c::COVER_HOLD_UNTIL_MS as f64;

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

    /// Gameplay cues survive at both endpoints. Video uses only the landing.
    pub fn in_cut(&self, chart_ms: f64) -> bool {
        self.skip.is_some_and(|(click, land)| chart_ms > click && chart_ms < land)
    }

    /// Song position (chart ms) right after the jump, and the video ms it
    /// is reached at.
    pub fn jump(&self) -> Option<(f64, f64)> {
        self.skip.map(|(click, land)| (land, self.video_ms(click)))
    }

    pub fn frames(&self) -> usize {
        let duration_ms = self.video_ms(self.play_end_ms + self.results_ms);
        (duration_ms * f64::from(self.fps) / 1000.0).ceil() as usize
    }

    pub fn frame(&self, index: usize) -> SceneFrame {
        let elapsed = index as f64 * self.rate * 1000.0 / f64::from(self.fps);
        let played = self.play_start_ms + (elapsed - self.intro_ms);
        let chart = match self.skip {
            Some((click, land)) if played >= click => land + (played - click),
            _ => played,
        };
        SceneFrame::at(chart, self.play_start_ms, self.play_end_ms)
    }

    /// Video ms of a chart time; times inside the cut map to the click.
    pub fn video_ms(&self, chart_ms: f64) -> f64 {
        let played = Skip::played_ms(self.skip, chart_ms);
        (self.intro_ms + (played - self.play_start_ms)) / self.rate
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
    fn frame_clock_matches_direct_seeks_before_and_after_a_negative_click() {
        for rate in [0.6, 0.75, 1.0, 1.25, 1.5, f64::from(1.23_f32)] {
            let timeline = Timeline {
                intro_ms: SELECT_MS, play_start_ms: -1500.0, play_end_ms: 61_000.125,
                rate, fps: 60, skip: Some((-123.0, 6303.0)), lazer_select: false,
                results_ms: RESULTS_MS, lazer_results: false,
            };
            assert_eq!(timeline.jump(), Some((6303.0, 5577.0 / rate)));
            assert_eq!(timeline.video_ms(6303.0), timeline.video_ms(-123.0));
            assert_eq!(timeline.video_ms(0.0), timeline.video_ms(-123.0));
            assert_eq!(timeline.results_ms(), 60_274.125 / rate);
            for n in 0..timeline.frames() {
                let elapsed = n as f64 * 1000.0 / 60.0 * rate;
                let chart = if elapsed < 5577.0 { elapsed - 5700.0 } else { elapsed + 726.0 };
                let direct = SceneFrame::at(chart, -1500.0, 61_000.125);
                assert_eq!(timeline.frame(n), direct, "frame {n} at {rate}x");
            }
        }
    }

    #[test]
    fn scene_local_time_is_rounded_only_after_subtraction() {
        let at = |t| SceneFrame::at(t, -2.0, 39_693.078125);
        assert!(matches!(at(-2.00000001), SceneFrame::Select(ms) if ms < 0.0));
        assert_eq!(at(-2.0), SceneFrame::Play(-2.0));
        assert!(matches!(at(39_693.078124), SceneFrame::Play(_)));
        assert_eq!(at(39_693.078125), SceneFrame::Results(0.0));
        assert_eq!(at(40_431.333), SceneFrame::Results(738.254875));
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
