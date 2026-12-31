//! Offline mania video export.

use std::{
    path::PathBuf,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use osr_reply_loader::{
    export::{
        Progress, Source, VideoSettings,
        job::{self, ExportJob, PlaybackSettings},
    },
    gpu::score_meter::Mode,
    hub::ProgressBar,
    intro::SkipMode,
    session::settings::{HudSettings, RenderSettings, StageLayout},
    session::RenderMode,
    shell::osu_path,
    skin::{StableSkinSource, TextureMode},
};

const USAGE: &str = "usage: export-replay <replay.osr|map.osu> <skin_dirs> <out.mp4> \
    [--osu <directory>] [--chart <map.osu>] [--rate <0.5..2>] [--ffmpeg <path>] \
    [--render-mode stable|lazer] [--score-mode v1|v2|lazer] [--keep-music-edges] [--bg-brightness <0..1>] \
    [--master-volume <0..1>] [--music-volume <0..1>] [--effect-volume <0..1>] [--no-stable-beatmap-hitsounds] \
    [--score-meter error|colour|off] [--score-meter-size <0.5..5>] \
    [--progress-bar pie|topright|bottomright|bottom] [--no-scoreboard] \
    [--intro-actions <json file>] [--skip follow|off|<seconds after play starts>] \
    [--stage skin|center] [--stage-pan <osu_units>] [--texture-mode hd|sd|sd-strict] \
    [--stable-skin-source auto|builtin] [--resolution 2160p|1440p|1080p|720p|WIDTHxHEIGHT] [--fps <1..240>] [--bitrate <Mbps 1..200>] [--full-power] [--supersample] \
    [--font <family>] [--font-dir <imported fonts folder>]";

static CANCELLED: AtomicBool = AtomicBool::new(false);

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.len() == 1 && args.peek().is_some_and(|a| a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match run(args.by_ref()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(if CANCELLED.load(Ordering::Relaxed) { 130 } else { 1 })
        }
    }
}

fn run(args: &mut impl Iterator<Item = std::ffi::OsString>) -> Result<(), String> {
    // A chart instead of a replay exports its Auto play.
    let input = args.next().map(PathBuf::from).ok_or(USAGE)?;
    // Skin stack top-down, `;`-separated; empty = default layers only.
    let skins: Vec<PathBuf> = args.next().ok_or(USAGE)?.to_string_lossy()
        .split(';').filter(|dir| !dir.is_empty()).map(PathBuf::from).collect();
    let output = args.next().map(PathBuf::from).ok_or(USAGE)?;
    let mut osu = None;
    let mut chart = None;
    let mut rate = None;
    let mut ffmpeg = None;
    let mut render_mode = RenderMode::Stable;
    let mut texture_mode = TextureMode::default();
    let mut stable_skin_source = StableSkinSource::default();
    let mut score_mode = "v1".to_string();
    let mut score_meter = Mode::Error;
    let mut score_meter_size = 1.0;
    let mut progress_bar = ProgressBar::Pie;
    let mut scoreboard = true;
    let mut intro_actions = Vec::new();
    let mut include_music_edges = false;
    let mut playback = PlaybackSettings::default();
    let mut stage_centered = None;
    let mut stage_pan_x = 0.0_f32;
    let mut skip = SkipMode::Follow;
    let mut font = osr_reply_loader::fonts::Choice::default();
    let defaults = VideoSettings::default();
    let mut full_power = false;
    let mut supersample = false;
    let (mut size, mut fps, mut bitrate) = (defaults.size(), defaults.fps, defaults.bitrate_mbps);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--osu") => osu = Some(PathBuf::from(args.next().ok_or("--osu needs a directory")?)),
            Some("--chart") => chart = Some(PathBuf::from(args.next().ok_or("--chart needs a path")?)),
            Some("--rate") => {
                rate = Some(args.next().and_then(|a| a.to_str()?.parse::<f32>().ok())
                    .filter(|v| (0.5..=2.0).contains(v))
                    .ok_or("--rate needs a number between 0.5 and 2")?);
            }
            Some("--ffmpeg") => ffmpeg = Some(PathBuf::from(args.next().ok_or("--ffmpeg needs a path")?)),
            Some("--font") => font.family = Some(args.next().and_then(|a| a.into_string().ok()).ok_or("--font needs a family name")?),
            Some("--font-dir") => font.dir = Some(PathBuf::from(args.next().ok_or("--font-dir needs a directory")?)),
            Some("--render-mode") => {
                render_mode = RenderMode::parse(args.next().and_then(|a| a.into_string().ok())
                    .as_deref().ok_or("--render-mode needs stable|lazer")?)?;
            }
            Some("--stable-skin-source") => {
                stable_skin_source = args.next().and_then(|a| a.into_string().ok())
                    .ok_or("--stable-skin-source needs auto|builtin")?.parse()?;
            }
            Some("--texture-mode") => {
                texture_mode = args.next().and_then(|a| a.into_string().ok())
                    .ok_or("--texture-mode needs hd|sd|sd-strict")?.parse()?;
            }
            Some(flag @ ("--master-volume" | "--music-volume" | "--effect-volume")) => {
                let value = args.next().and_then(|a| a.to_str()?.parse::<f32>().ok())
                    .filter(|v| (0.0..=1.0).contains(v))
                    .ok_or_else(|| format!("{flag} needs a number between 0 and 1"))?;
                match flag {
                    "--master-volume" => playback.master_volume = Some(value),
                    "--music-volume" => playback.music_volume = Some(value),
                    _ => playback.effect_volume = Some(value),
                }
            }
            Some("--no-stable-beatmap-hitsounds") => playback.stable_beatmap_hitsounds = Some(false),
            Some("--score-mode") => {
                score_mode = args.next().and_then(|a| a.into_string().ok())
                    .ok_or("--score-mode needs v1|v2|lazer")?;
            }
            Some("--score-meter") => {
                score_meter = match args.next().and_then(|a| a.into_string().ok()).as_deref() {
                    Some("error") => Mode::Error,
                    Some("colour") => Mode::Colour,
                    Some("off") => Mode::Off,
                    _ => return Err("--score-meter needs error|colour|off".into()),
                };
            }
            Some("--score-meter-size") => {
                score_meter_size = args.next().and_then(|a| a.to_str()?.parse::<f32>().ok())
                    .filter(|v| (0.5..=5.0).contains(v))
                    .ok_or("--score-meter-size needs a number between 0.5 and 5")?;
            }
            Some("--progress-bar") => {
                progress_bar = args.next().and_then(|a| a.into_string().ok())
                    .and_then(|a| ProgressBar::parse(&a))
                    .ok_or("--progress-bar needs pie|topright|bottomright|bottom")?;
            }
            Some("--no-scoreboard") => scoreboard = false,
            Some("--intro-actions") => {
                let path = PathBuf::from(args.next().ok_or("--intro-actions needs a JSON file")?);
                let file = std::fs::read(path).map_err(|e| format!("read selection actions: {e}"))?;
                intro_actions = serde_json::from_slice(&file).map_err(|e| format!("parse selection actions: {e}"))?;
            }
            Some("--keep-music-edges") => include_music_edges = true,
            Some("--full-power") => full_power = true,
            Some("--supersample") => supersample = true,
            Some("--skip") => {
                let value = args.next().and_then(|a| a.into_string().ok())
                    .ok_or("--skip needs follow|off|<seconds>")?;
                skip = match value.as_str() {
                    "follow" | "off" => SkipMode::parse(&value, 0.0)?,
                    seconds => {
                        let s: f64 = seconds.parse().map_err(|_| "--skip needs follow|off|<seconds>")?;
                        SkipMode::parse("at", s * 1000.0)?
                    }
                };
            }
            Some("--bg-brightness") => {
                playback.bg_brightness = Some(args.next().and_then(|a| a.to_str()?.parse::<f64>().ok())
                    .ok_or("--bg-brightness needs a number")?);
            }
            // Same rule as render-frame: anything but "skin" centres the stage.
            Some("--stage") => {
                stage_centered = Some(args.next().ok_or("--stage needs skin|center")? != "skin");
            }
            Some("--stage-pan") => {
                stage_pan_x = args.next().and_then(|a| a.to_str()?.parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                    .ok_or("--stage-pan needs a finite number (osu units)")?;
            }
            Some("--resolution") => {
                let value = args.next().and_then(|a| a.into_string().ok()).ok_or(USAGE)?;
                size = match value.as_str() {
                    "2160p" => (3840, 2160),
                    "1440p" => (2560, 1440),
                    "1080p" => (1920, 1080),
                    "720p" => (1280, 720),
                    _ => value.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                        .ok_or("--resolution needs 2160p|1440p|1080p|720p or WIDTHxHEIGHT")?,
                };
            }
            Some("--fps") => {
                fps = args.next().and_then(|a| a.to_str()?.parse().ok())
                    .ok_or("--fps needs a whole number")?;
            }
            Some("--bitrate") => {
                bitrate = args.next().and_then(|a| a.to_str()?.parse().ok())
                    .ok_or("--bitrate needs a whole number of Mbps")?;
            }
            _ => return Err(format!("unknown argument: {}\n{USAGE}", arg.to_string_lossy())),
        }
    }
    // A pan without --stage implies the centred layout, as in render-frame.
    let stage = StageLayout {
        follow_skin: !stage_centered.unwrap_or(stage_pan_x != 0.0),
        pan_x: stage_pan_x,
    };
    let mut video = VideoSettings::from_size(size.0, size.1, fps, bitrate)?;
    video.full_power = full_power;
    video.supersample = supersample;
    let source = if input.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("osu")) {
        if chart.is_some() {
            return Err("--chart goes with a replay".into());
        }
        Source::Auto { chart: input, rate: rate.unwrap_or(1.0), date_text: None }
    } else {
        if rate.is_some() {
            return Err("--rate goes with a chart; a replay plays at its own rate".into());
        }
        Source::Replay { osr: input, chart }
    };
    configure_cancel()?;
    let clock = Instant::now();
    let export = ExportJob {
        source,
        skin_dirs: skins,
        texture_mode,
        stable_skin_source,
        output,
        osu_root: osu.or_else(|| osu_path::auto_detect().map(PathBuf::from)),
        ffmpeg,
        render: RenderSettings {
            render_mode,
            score_mode,
            stage,
            hud: HudSettings { score_meter, score_meter_size, progress_bar, scoreboard },
            skip,
        },
        playback,
        lazer_stack: None,
        lazer_store: None,
        intro_actions,
        lazer_intro_actions: None,
        lazer_clock_start: None,
        include_music_edges,
        video,
        replace_existing: false,
        profile: Default::default(),
        font,
    };
    let mut frames = 0;
    let finished = job::run(&export, &CANCELLED, &mut |progress| match progress {
        Progress::Rendering { done, total } => {
            frames = total;
            if done == 1 || (done > 0 && done % (video.fps as usize * 2) == 0) {
                eprint!("\rRendering {done}/{total} frames ({:.0}%)", done as f64 * 100.0 / total as f64);
            }
        }
        Progress::Finalizing => eprintln!("\rRendering {frames}/{frames} frames (100%), finalizing MP4"),
        Progress::Preparing | Progress::Mixing => {}
    })?;
    println!(
        "{} ({:.3} s wall clock, {:.3} s song)",
        export.output.display(), clock.elapsed().as_secs_f64(), finished.song_ms / 1000.0,
    );
    Ok(())
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
}

#[cfg(windows)]
fn configure_cancel() -> Result<(), String> {
    extern "system" fn control(kind: u32) -> i32 {
        if kind == 0 || kind == 1 {
            CANCELLED.store(true, Ordering::Relaxed);
            return 1;
        }
        0
    }
    // The handler only flips the cancellation flag.
    if unsafe { SetConsoleCtrlHandler(Some(control), 1) } == 0 {
        return Err(format!("install Ctrl+C handler: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(not(windows))]
fn configure_cancel() -> Result<(), String> {
    Err("export-replay is supported on Windows".into())
}
