//! render-frame — single-frame renderer CLI.
//!
//! Renders one frame of mania gameplay (stage + notes + LN + receptors)
//! with the same code that drives preview and export (decision D3).
//!
//! Usage:
//!   render-frame <chart.osu> <skin_dirs> <keys> <now_ms> <out.png>
//!                [--replay <file.osr>] [--auto] [--rate <mult>]
//!                [--speed <units_per_ms>]
//!                [--scroll-from-replay] [--width 1280] [--height 720]
//!                [--stage skin] [--stage-pan <osu_units>] [--bench N]
//!                [--gpu] [--score-mode v1|v2|lazer] [--render-mode stable|lazer]
//!                [--bg-brightness <0..1>] [--lazer-skin <ids>]
//!                [--texture-mode hd|sd|sd-strict] [--stable-skin-source auto|builtin]
//!                [--font <family>] [--font-dir <imported fonts folder>]
//!                [--intro-actions <file.json>]
//!   <skin_dirs> = skin stack top-down, `;`-separated (built-in default below).
//!   --lazer-skin = the lazer-mode stack (`lazer:<guid>`, `;`-separated, top
//!   first; empty = none); without it lazer mode uses lazer's current skin.
//!
//! --replay             judge the replay first: hit notes disappear, held
//!                      LN bodies pin to the line.
//! --auto               synthetic autoplay stream (lazer ManiaAutoGenerator
//!                      port) instead of a replay; mutually exclusive with
//!                      --replay and --scroll-from-replay.
//! --rate               playback multiplier for --auto (replays take theirs
//!                      from the .osr mods).
//! --scroll-from-replay recover the scroll setting from the replay's
//!                      embedded marker (render/scroll.rs) instead of
//!                      --speed.

use std::collections::HashSet;
use std::path::Path;
use std::process::ExitCode;

use osr_reply_loader::judge::{
    auto_key_events, decode_osr_key_events, note_data, ManiaJudge, Processor, WindowMode,
};
use osr_reply_loader::export;
use osr_reply_loader::gpu::{offscreen::OffscreenRenderer, RenderScaleGuard};
use osr_reply_loader::osr::Replay;
use osr_reply_loader::osu::Beatmap;
use osr_reply_loader::render::{
    chart_scroll_speed_px_per_ms, normalize_bg_brightness, scroll, FrameParams, StageRenderer,
    DEFAULT_BG_BRIGHTNESS,
};
use osr_reply_loader::skin;
use osr_reply_loader::session::SceneFrame;

/// Last key-mask snapshot at or before `now_rel` (chart-relative ms).
fn pressed_at(key_events: &[(i64, u16)], first_note: i64, now_rel: f32) -> u16 {
    let mut pressed = 0u16;
    for &(t, mask) in key_events {
        if t - first_note <= now_rel as i64 {
            pressed = mask;
        } else {
            break;
        }
    }
    pressed
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 5 {
        eprintln!(
            "usage: render-frame <chart.osu> <skin_dirs> <keys> <now_ms> <out.png> \
             [--replay <osr>] [--scroll-from-replay] [--speed <u/ms>] \
             [--width W] [--height H] [--stage skin] [--stage-pan <u>] [--bg-brightness <0..1>] \
             [--texture-mode hd|sd|sd-strict] [--stable-skin-source auto|builtin]"
        );
        return ExitCode::from(2);
    }
    let chart_path = &args[0];
    // Skin stack top-down, `;`-separated; empty = the built-in default only.
    let skin_dirs: Vec<std::path::PathBuf> = args[1]
        .split(';')
        .filter(|dir| !dir.is_empty())
        .map(std::path::PathBuf::from)
        .collect();
    let keys: usize = match args[2].parse() {
        Ok(k) if k > 0 => k,
        _ => {
            eprintln!("keys must be a positive integer");
            return ExitCode::from(2);
        }
    };
    let now_ms: f32 = match args[3].parse() {
        Ok(v) if f32::is_finite(v) => v,
        _ => {
            eprintln!("now_ms must be a finite number");
            return ExitCode::from(2);
        }
    };
    let out_path = &args[4];

    let mut replay_path: Option<String> = None;
    let mut speed: Option<f32> = None;
    let mut scroll_from_replay = false;
    let mut auto_play = false;
    let mut rate_override: Option<f32> = None;
    let mut width = 1920u32;
    let mut height = 1080u32;
    let mut stage_centered = true;
    let mut stage_override = None;
    let mut stage_pan_x: f32 = 0.0;
    let mut bg_brightness = None;
    let mut bench_frames: Option<u32> = None;
    let mut gpu = false;
    let mut score_mode = "v1";
    let mut render_mode = osr_reply_loader::session::RenderMode::Stable;
    let mut state_path = None;
    let mut lazer_stack: Option<Vec<String>> = None;
    let mut texture_mode = skin::TextureMode::default();
    let mut stable_skin_source = skin::StableSkinSource::default();
    let mut intro_actions_path = None;
    let mut font = osr_reply_loader::fonts::Choice::default();
    let mut i = 5;
    while i < args.len() {
        match args[i].as_str() {
            "--replay" if i + 1 < args.len() => {
                replay_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--intro-actions" if i + 1 < args.len() => {
                gpu = true;
                intro_actions_path = Some(&args[i + 1]);
                i += 2;
            }
            "--auto" => {
                auto_play = true;
                i += 1;
            }
            "--rate" if i + 1 < args.len() => {
                rate_override = args[i + 1].parse().ok();
                i += 2;
            }
            "--speed" if i + 1 < args.len() => {
                speed = args[i + 1].parse().ok();
                i += 2;
            }
            "--scroll-from-replay" => {
                scroll_from_replay = true;
                i += 1;
            }
            "--width" if i + 1 < args.len() => {
                width = args[i + 1].parse().unwrap_or(1920);
                i += 2;
            }
            "--height" if i + 1 < args.len() => {
                height = args[i + 1].parse().unwrap_or(1080);
                i += 2;
            }
            "--stage" if i + 1 < args.len() => {
                stage_centered = args[i + 1] != "skin";
                stage_override = Some(stage_centered);
                i += 2;
            }
            "--stage-pan" if i + 1 < args.len() => {
                match args[i + 1].parse::<f32>() {
                    Ok(v) if v.is_finite() => {
                        stage_pan_x = v.clamp(
                            -osr_reply_loader::render::STAGE_PAN_LIMIT,
                            osr_reply_loader::render::STAGE_PAN_LIMIT,
                        );
                        i += 2;
                    }
                    _ => {
                        eprintln!("--stage-pan needs a finite number (osu units)");
                        return ExitCode::from(2);
                    }
                }
            }
            "--bg-brightness" if i + 1 < args.len() => {
                match args[i + 1].parse::<f64>() {
                    Ok(value) => bg_brightness = Some(value),
                    Err(_) => {
                        eprintln!("--bg-brightness needs a number");
                        return ExitCode::from(2);
                    }
                }
                i += 2;
            }
            "--bench" if i + 1 < args.len() => {
                bench_frames = args[i + 1].parse().ok().filter(|n| *n >= 2);
                if bench_frames.is_none() {
                    eprintln!("--bench needs an integer >= 2");
                    return ExitCode::from(2);
                }
                i += 2;
            }
            "--gpu" => {
                gpu = true;
                i += 1;
            }
            "--score-mode" if i + 1 < args.len() => {
                gpu = true;
                score_mode = &args[i + 1];
                i += 2;
            }
            "--render-mode" if i + 1 < args.len() => {
                gpu = true;
                match osr_reply_loader::session::RenderMode::parse(&args[i + 1]) {
                    Ok(mode) => render_mode = mode,
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(2);
                    }
                }
                i += 2;
            }
            "--stable-skin-source" if i + 1 < args.len() => {
                match args[i + 1].parse() {
                    Ok(source) => stable_skin_source = source,
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(2);
                    }
                }
                i += 2;
            }
            "--texture-mode" if i + 1 < args.len() => {
                match args[i + 1].parse() {
                    Ok(mode) => texture_mode = mode,
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(2);
                    }
                }
                i += 2;
            }
            "--lazer-skin" if i + 1 < args.len() => {
                lazer_stack = Some(args[i + 1].split(';').filter(|s| !s.is_empty()).map(str::to_string).collect());
                i += 2;
            }
            "--font" if i + 1 < args.len() => {
                font.family = Some(args[i + 1].clone());
                i += 2;
            }
            "--font-dir" if i + 1 < args.len() => {
                font.dir = Some(std::path::PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--state-json" if i + 1 < args.len() => {
                gpu = true;
                state_path = Some(&args[i + 1]);
                i += 2;
            }
            other => {
                eprintln!("unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    if gpu {
        let Some(path) = replay_path.as_deref() else {
            eprintln!("--gpu, --score-mode and --render-mode require --replay");
            return ExitCode::from(2);
        };
        if bench_frames.is_some() || auto_play || width == 0 || height == 0 {
            eprintln!("GPU capture requires positive dimensions and one replay frame");
            return ExitCode::from(2);
        }
        // Keep arbitrary diagnostic sizes bounded, as before.
        let aspect = osr_reply_loader::render::AspectRatio::from_size(width, height).unwrap_or_default();
        let scale = export::VideoSettings::from_size(width, height, 60, 12)
            .map_or(1.0, |settings| settings.render_scale());
        let result = (|| {
            let _scale = RenderScaleGuard::set(scale);
            let osu_root = osr_reply_loader::shell::osu_path::auto_detect();
            let source = export::Source::Replay { osr: path.into(), chart: Some(chart_path.into()) };
            let mut replay = export::load(
                &source, osu_root.as_deref().map(Path::new), &skin_dirs, texture_mode,
                stable_skin_source, &Default::default(), &font,
            )?;
            let session = &mut replay.session;
            session.set_score_mode(score_mode)?;
            session.set_aspect_ratio(aspect);
            // Song-select beat pulse: the audition starts at PreviewTime (the
            // song-length fallback needs decoded audio, which this tool skips).
            if replay.resources.preview_time_ms >= 0 {
                session.set_audition_ms(f64::from(replay.resources.preview_time_ms));
            }
            if let Some(brightness) = bg_brightness {
                session.set_bg_brightness(brightness);
            }
            session.set_render_mode(render_mode);
            if render_mode == osr_reply_loader::session::RenderMode::Lazer {
                let spec = osr_reply_loader::lazer::play::scene_spec_with_profile(
                    &replay.chart_path, lazer_stack.as_deref(), None, Some(Path::new(path)), 1.0, &Default::default(), texture_mode,
                )?;
                session.set_lazer_scene(spec)?;
                if osr_reply_loader::render::AspectRatio::from_size(width, height).is_none() {
                    session.set_lazer_hud_canvas(width, height);
                }
            }
            if let Some(path) = intro_actions_path {
                let bytes = std::fs::read(path).map_err(|e| format!("read selection actions: {e}"))?;
                let actions = serde_json::from_slice(&bytes).map_err(|e| format!("parse selection actions: {e}"))?;
                session.set_intro_actions(actions)?;
            }
            if session.key_count() != keys {
                return Err(format!("matched beatmap has {} keys, got {keys}", session.key_count()));
            }
            if !scroll_from_replay {
                if let Some(speed) = speed {
                    session.set_scroll_speed(speed)?;
                }
            }
            if let Some(centered) = stage_override.or((stage_pan_x != 0.0).then_some(true)) {
                session.set_stage_layout(!centered, stage_pan_x);
            }
            let scene = if now_ms < session.play_start_ms() {
                SceneFrame::Select(now_ms - session.play_start_ms())
            } else if now_ms >= session.duration_ms() {
                SceneFrame::Results(now_ms - session.duration_ms())
            } else {
                SceneFrame::Play(now_ms)
            };
            session.prepare_gpu(scene);
            let mut gpu = OffscreenRenderer::with_aspect(aspect, scale)?;
            let mut pixels = Vec::new();
            gpu.submit(session.gpu_frame()?)?;
            gpu.write_oldest(&mut pixels)?;
            let (frame_w, frame_h) = gpu.size();
            let image = image::RgbaImage::from_raw(frame_w, frame_h, pixels).ok_or("GPU frame size mismatch")?;
            let image = if (width, height) == (frame_w, frame_h) {
                image
            } else {
                image::imageops::resize(&image, width, height, image::imageops::FilterType::Triangle)
            };
            image.save_with_format(out_path, image::ImageFormat::Png)
                .map_err(|e| format!("png encode failed: {e}"))?;
            if let Some(path) = state_path {
                std::fs::write(path, session.render_state().to_string())
                    .map_err(|e| format!("write render state: {e}"))?;
            }
            Ok::<(), String>(())
        })();
        return match result {
            Ok(()) => {
                println!("wrote {out_path} ({width}×{height})");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(1)
            }
        };
    }

    // Load chart.
    let text = match std::fs::read_to_string(chart_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read chart: {e}");
            return ExitCode::from(1);
        }
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let chart = match Beatmap::parse(text) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("chart parse failed: {e}");
            return ExitCode::from(1);
        }
    };

    // Load skin.
    let mut skin_stack = skin::SkinStack::new(&skin_dirs).with_texture_mode(texture_mode);
    if let Some(root) = osr_reply_loader::shell::osu_path::auto_detect() {
        skin_stack = skin_stack.with_default_source(Path::new(&root), stable_skin_source);
    }
    let loaded_skin = skin_stack.load(keys);
    println!(
        "skin: {} found / {} missing elements",
        loaded_skin.found.len(),
        loaded_skin.missing.len()
    );

    // Optional replay judging.
    let mut hidden = HashSet::new();
    let mut held = HashSet::new();
    let mut reheld = HashSet::new();
    let mut dropped = HashSet::new();
    let mut missed = HashSet::new();
    let mut pressed: u16 = 0;
    let mut rate = 1.0f32;
    let mut replay: Option<Replay> = None;
    // Hoisted so --bench can advance the judge per frame (the preview
    // pipeline re-judges every frame; freezing it would understate cost).
    let mut processor_opt: Option<Processor> = None;
    if let Some(rp) = &replay_path {
        let bytes = match std::fs::read(rp) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("cannot read replay: {e}");
                return ExitCode::from(1);
            }
        };
        let r = match Replay::parse(&bytes) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("replay parse failed: {e}");
                return ExitCode::from(1);
            }
        };
        let mods = osr_reply_loader::mods::ReplayMods(r.mods);
        rate = r.rate();
        let judge = match ManiaJudge::create(chart.overall_difficulty, mods.window_mode()) {
            Ok(j) => j,
            Err(e) => {
                eprintln!("judge create failed: {e}");
                return ExitCode::from(1);
            }
        };
        let mut notes = match note_data(&chart) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("note data failed: {e}");
                return ExitCode::from(1);
            }
        };
        match r.column_order(notes.keys) {
            Ok(order) => notes.reorder_columns(&order),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(1);
            }
        }
        let key_events = decode_osr_key_events(&r);
        // update() takes chart-RELATIVE time (0 = first note); now_ms is
        // absolute. key_events are on the SONG axis — the pressed walk must
        // subtract the first-note offset on the same axis (Processor::new
        // does it internally).
        let now_rel = now_ms - notes.rows[0].time;
        let first_note = notes.rows[0].time as i64;
        let mut processor = Processor::new_with_frames(
            judge, notes, rate, &key_events, &osr_reply_loader::judge::decode_stable_frames(&r),
        );
        processor.update(now_rel);
        // State sets are collected AFTER the renderer exists (they need its
        // horizon) -- see the render section below.
        processor_opt = Some(processor);
        pressed = pressed_at(&key_events, first_note, now_rel);
        replay = Some(r);
    } else if auto_play {
        let judge = match ManiaJudge::create(chart.overall_difficulty, WindowMode::NoMod) {
            Ok(j) => j,
            Err(e) => {
                eprintln!("judge create failed: {e}");
                return ExitCode::from(1);
            }
        };
        let notes = match note_data(&chart) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("note data failed: {e}");
                return ExitCode::from(1);
            }
        };
        let key_events = auto_key_events(&notes);
        rate = rate_override.unwrap_or(1.0);
        // auto_key_events emits absolute chart ms — the same axis
        // decode_osr_key_events produces, so Processor::new is drop-in.
        let now_rel = now_ms - notes.rows[0].time;
        let first_note = notes.rows[0].time as i64;
        let mut processor = Processor::new(judge, notes, rate, &key_events);
        processor.update(now_rel);
        processor_opt = Some(processor);
        pressed = pressed_at(&key_events, first_note, now_rel);
    }

    // Scroll speed.
    let scroll_px_per_ms = if scroll_from_replay {
        let Some(r) = &replay else {
            eprintln!("--scroll-from-replay needs --replay");
            return ExitCode::from(2);
        };
        let marker = scroll::y_marker(r).unwrap_or_else(|| {
            eprintln!("warning: no y marker found in replay");
            0.0
        });
        let bpm = chart
            .timing_points
            .iter()
            .find_map(|tp| match tp {
                osr_reply_loader::osu::TimingPoint::Uninherited { beat_length, .. } => {
                    Some(60_000.0 / beat_length)
                }
                _ => None,
            })
            .unwrap_or(120.0);
        match scroll::scroll_setting(marker, bpm as f32, rate) {
            Some(s) => {
                println!(
                    "scroll: marker={marker} bpm={bpm:.1} rate={rate} → setting {s:.1}"
                );
                chart_scroll_speed_px_per_ms(s, rate)
            }
            None => {
                println!("scroll: marker out of range, using default");
                chart_scroll_speed_px_per_ms(28.0, rate)
            }
        }
    } else {
        speed.unwrap_or(28.0)
    };

    // Render.
    let chart_dir = Path::new(chart_path).parent().unwrap_or(Path::new("."));
    let resources = osr_reply_loader::beatmap_resources::collect(
        text,
        &osr_reply_loader::beatmap_resources::SetFiles::Folder(chart_dir.to_path_buf()),
    );
    let probe = |name: &str| {
        if name == "__bg__.png" {
            if let Some(bytes) = resources.background.as_ref()
                .and_then(|bg| std::fs::read(&bg.path).ok())
                .filter(|bytes| bytes.len() <= 24 * 1024 * 1024)
            {
                return Some(bytes);
            }
        }
        skin_stack.read(name)
    };
    let mut renderer = StageRenderer::with_probe(&loaded_skin, &probe);
    let bg_brightness = bg_brightness.map_or(DEFAULT_BG_BRIGHTNESS, normalize_bg_brightness);
    let mut notes = match note_data(&chart) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("note data failed: {e}");
            return ExitCode::from(1);
        }
    };
    // 画面与判定同一份谱面：Mirror / Random 回放在这里同样换列。
    if let Some(order) = replay.as_ref().and_then(|r| r.column_order(notes.keys).ok()) {
        notes.reorder_columns(&order);
    }
    // State sets need the renderer's horizon, so they are collected here
    // (the replay branch above only built the judge processor).
    if let Some(proc) = processor_opt.as_mut() {
        let now_rel = now_ms - notes.rows[0].time;
        proc.update(now_rel);
        let start = notes.first_visible_row(now_ms, scroll_px_per_ms, renderer.hit_position());
        let end = notes.visible_end_row(now_ms, scroll_px_per_ms, renderer.horizon_units());
        proc.render_sets(now_rel, start, end, &mut hidden, &mut held, &mut reheld, &mut dropped, &mut missed);
    }
    let hit_elapsed_ms = processor_opt
        .as_ref()
        .map(|proc| {
            proc.hit_elapsed(now_ms - notes.rows[0].time)
                .into_iter()
                .map(|e| e.unwrap_or(f32::MAX))
                .collect()
        })
        .unwrap_or_default();
    let light_fx = processor_opt
        .as_ref()
        .map(|proc| {
            let (a, b, c) = proc.light_fx_elapsed(now_ms - notes.rows[0].time);
            osr_reply_loader::render::LightFx {
                since_hold_start_ms: a,
                since_hold_release_ms: b,
                since_key_release_ms: c,
            }
        })
        .unwrap_or_default();
    // The standalone CPU benchmark has no HUD, but HD/FI still follow
    // the same judgement prefix as the session's cover clock.
    let mods = replay.as_ref().map(|r| osr_reply_loader::mods::ReplayMods(r.mods)).unwrap_or_default();
    let mut cover = osr_reply_loader::session::visual_cover::CoverClock::new(text, mods, rate);
    let mut score = osr_reply_loader::score::ScoreProcessor::default();
    let mut consumed = 0;
    let mut masks_at = |processor: Option<&Processor>, time| {
        use osr_reply_loader::mods::bits;
        if let Some(proc) = processor.filter(|_| mods.has(bits::HIDDEN | bits::FADE_IN)) {
            for event in &proc.events[consumed..] {
                score.process(proc.judge(), std::slice::from_ref(event));
                cover.record(event.time + notes.rows[0].time, score.current_combo);
            }
            consumed = proc.events.len();
        }
        cover.at(time)
    };
    let params = FrameParams {
        masks: masks_at(processor_opt.as_ref(), now_ms),
        now_ms,
        scroll_px_per_ms,
        canvas_w: width,
        canvas_h: height,
        stage_centered,
        stage_pan_x,
        pressed,
        hit_elapsed_ms,
        light_fx,
        hub: None,
        bg_brightness,
    };
    // Time the CPU preview path in 16.6 ms steps, drawing into the
    // reusable canvas without PNG encoding. Warm up for two frames.
    if let Some(n) = bench_frames {
        // Mirror the preview pipeline per frame: re-judge (state sets are
        // rebuilt every frame there), then render_into. Timed separately
        // so collect-vs-render is visible.
        let hit_units = renderer.hit_position();
        let horizon = renderer.horizon_units();
        let mut collect_ms = 0.0f64;
        let mut render_ms = 0.0f64;
        let mut times: Vec<f64> = Vec::with_capacity(n as usize);
        for f in 0..n {
            let frame_now = now_ms + f as f32 * 16.6;
            let frame_elapsed = processor_opt.as_ref().map(|proc| {
                proc.hit_elapsed(frame_now - notes.rows[0].time)
                    .into_iter()
                    .map(|e| e.unwrap_or(f32::MAX))
                    .collect()
            });
            let frame_fx = processor_opt.as_ref().map(|proc| {
                let (a, b, c) = proc.light_fx_elapsed(frame_now - notes.rows[0].time);
                osr_reply_loader::render::LightFx {
                    since_hold_start_ms: a,
                    since_hold_release_ms: b,
                    since_key_release_ms: c,
                }
            });
            let mut frame_params = FrameParams {
                masks: Default::default(),
                now_ms: frame_now,
                scroll_px_per_ms,
                canvas_w: width,
                canvas_h: height,
                stage_centered,
                stage_pan_x,
                pressed,
                hit_elapsed_ms: frame_elapsed.unwrap_or_default(),
                light_fx: frame_fx.unwrap_or_default(),
                hub: None,
                bg_brightness,
            };
            let t0 = std::time::Instant::now();
            if let Some(proc) = processor_opt.as_mut() {
                let now_rel = frame_now - notes.rows[0].time;
                proc.update(now_rel);
                let start = notes.first_visible_row(frame_now, scroll_px_per_ms, hit_units);
                let end = notes.visible_end_row(frame_now, scroll_px_per_ms, horizon);
                proc.render_sets(now_rel, start, end, &mut hidden, &mut held, &mut reheld, &mut dropped, &mut missed);
            }
            frame_params.masks = masks_at(processor_opt.as_ref(), frame_now);
            let t1 = std::time::Instant::now();
            renderer.render_into(
                &notes,
                &hidden,
                &held,
                &reheld,
                &dropped,
                &missed,
                &frame_params,
            );
            let t2 = std::time::Instant::now();
            let dt = (t2 - t0).as_secs_f64() * 1000.0;
            collect_ms += (t1 - t0).as_secs_f64() * 1000.0;
            render_ms += (t2 - t1).as_secs_f64() * 1000.0;
            if f >= 2 {
                times.push(dt);
            }
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let avg = times.iter().sum::<f64>() / times.len() as f64;
        let worst = times.last().copied().unwrap_or(0.0);
        let p95 = times[(times.len() as f64 * 0.95).min(times.len() as f64 - 1.0) as usize];
        println!(
            "bench: {} frames (2 warmup excluded) avg {:.2} ms (collect {:.2} + render {:.2}) | p95 {:.2} ms | worst {:.2} ms",
            times.len(),
            avg,
            collect_ms / times.len() as f64,
            render_ms / times.len() as f64,
            p95,
            worst
        );
        return ExitCode::SUCCESS;
    }
    let frame = renderer.render(&notes, &hidden, &held, &reheld, &dropped, &missed, &params);
    match frame.save_png(out_path) {
        Ok(()) => {
            println!("wrote {out_path} ({}×{})", params.canvas_w, params.canvas_h);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("png encode failed: {e:?}");
            ExitCode::from(1)
        }
    }
}
