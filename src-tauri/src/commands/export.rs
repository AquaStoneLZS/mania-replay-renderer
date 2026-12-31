//! Freeze a preview and its output settings when the job enters the queue.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::{settings::font_choice, skins::{Folders, lazer_skin_store, stable_root}};
use crate::{export, session::settings::RenderSettings, shell, wrap_err, wrap_ok};

pub(crate) struct QueuedExport {
    job: export::job::ExportJob,
    // Keep the extracted snapshot alive even after the preview changes.
    _pack: Option<std::sync::Arc<super::temporary::Pack>>,
    on_event: tauri::ipc::Channel<Value>,
}

pub(crate) type ExportQueue = export::queue::Queue<QueuedExport>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VideoOptions {
    aspect_ratio: crate::render::AspectRatio,
    height: u32,
    fps: u32,
    bitrate_mbps: u32,
    #[serde(default)]
    full_power: bool,
    #[serde(default)]
    supersample: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportRequest {
    source: export::Source,
    temp_id: Option<String>,
    skin_names: Vec<String>,
    #[serde(default)]
    texture_mode: crate::skin::TextureMode,
    #[serde(default)]
    stable_skin_source: crate::skin::StableSkinSource,
    out_path: PathBuf,
    render: RenderSettings,
    playback: export::job::PlaybackSettings,
    video: VideoOptions,
    lazer_stack: Option<Vec<String>>,
    intro_actions: Vec<crate::intro::Action>,
    lazer_intro_actions: Option<Vec<crate::intro::Action>>,
    lazer_clock_start: Option<u32>,
}

impl ExportRequest {
    fn video_settings(&self) -> Result<export::VideoSettings, String> {
        let options = &self.video;
        let mut video = export::VideoSettings::for_aspect(
            options.aspect_ratio, options.height, options.fps, options.bitrate_mbps,
        )?;
        video.full_power = options.full_power;
        video.supersample = options.supersample;
        Ok(video)
    }

    fn into_job(self, app: &AppHandle) -> Result<export::job::ExportJob, String> {
        let video = self.video_settings()?;
        let config = shell::config_store::load(app);
        let osu_path = config.osu_path.clone().or_else(shell::osu_path::auto_detect);
        let osu_root = osu_path.as_deref().and_then(stable_root);
        let skin_dirs = Folders::new(app, osu_root).stack(&self.skin_names)?;
        Ok(export::job::ExportJob {
            source: self.source,
            skin_dirs,
            texture_mode: self.texture_mode,
            stable_skin_source: self.stable_skin_source,
            output: self.out_path,
            osu_root: osu_root.map(PathBuf::from),
            ffmpeg: None,
            render: self.render,
            playback: self.playback,
            video,
            lazer_stack: self.lazer_stack,
            lazer_store: lazer_skin_store(app).ok(),
            intro_actions: self.intro_actions,
            lazer_intro_actions: self.lazer_intro_actions,
            lazer_clock_start: self.lazer_clock_start,
            include_music_edges: false,
            // The system save dialog confirmed overwrite. Only the completed
            // MP4 replaces the existing file.
            replace_existing: true,
            profile: config.profile(),
            font: font_choice(app, &config),
        })
    }
}

#[tauri::command]
pub(crate) fn export_start(
    app: AppHandle,
    queue: tauri::State<'_, ExportQueue>,
    job_id: u32,
    request: ExportRequest,
    on_event: tauri::ipc::Channel<Value>,
) -> Value {
    let pack = match &request.source {
        export::Source::Replay { chart: Some(path), .. } | export::Source::Auto { chart: path, .. } => {
            match super::temporary::hold(&app, request.temp_id.as_deref(), path) {
                Ok(pack) => pack,
                Err(e) => return wrap_err(&e),
            }
        }
        _ if request.temp_id.is_some() => return wrap_err("temporary chart path missing"),
        _ => None,
    };
    let export = match request.into_job(&app) {
        Ok(job) => job,
        Err(e) => return wrap_err(&e),
    };
    let item = export::queue::Item { id: job_id, output: export.output.clone(), job: QueuedExport { job: export, on_event, _pack: pack } };
    match queue.push(item) {
        Ok(true) => {
            let handle = app.clone();
            let worker = std::thread::Builder::new().spawn(move || export_worker(&handle));
            if let Err(e) = worker {
                let (jobs, closing) = queue.abandon();
                for item in jobs {
                    let message = format!("start the export thread: {e}");
                    let _ = item.job.on_event.send(json!({ "kind": "error", "message": message, "cancelled": false }));
                }
                if closing {
                    close_main_window(&app);
                }
            }
        }
        Ok(false) => {}
        Err(e) => return wrap_err(&e),
    }
    wrap_ok(json!({}))
}

/// Runs the queued exports one after another; ends with the queue. A window
/// close waits for this, so the cancelled job can clean up its files.
fn export_worker(app: &AppHandle) {
    use export::queue::Next;

    let queue = app.state::<ExportQueue>();
    loop {
        match queue.next() {
            Next::Job(item, cancel) => run_export(&item.job, &cancel),
            Next::End { closing: true } => return close_main_window(app),
            Next::End { closing: false } => return,
        }
    }
}

fn close_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.destroy();
    }
}

fn run_export(export: &QueuedExport, cancel: &std::sync::atomic::AtomicBool) {
    use export::Progress;

    let QueuedExport { job, on_event, .. } = export;
    shell::log::export_started(job);
    let clock = std::time::Instant::now();
    let mut last_sent: Option<std::time::Instant> = None;
    let mut progress = |progress| {
        let event = match progress {
            Progress::Preparing => json!({ "kind": "preparing" }),
            Progress::Mixing => json!({ "kind": "mixing" }),
            Progress::Rendering { done, total } => {
                // ~10 updates a second is plenty for a progress bar.
                if done != 0 && done != total
                    && last_sent.is_some_and(|t| t.elapsed().as_millis() < 100)
                {
                    return;
                }
                last_sent = Some(std::time::Instant::now());
                json!({ "kind": "rendering", "done": done, "total": total })
            }
            Progress::Finalizing => json!({ "kind": "finalizing" }),
        };
        let _ = on_event.send(event);
    };
    // A panic fails this job only: the rest of the queue still runs, and a
    // closing window is not left waiting.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        export::job::run(job, cancel, &mut progress)
    }))
    .unwrap_or_else(|_| Err("export stopped by an internal error".into()));
    shell::log::export_ended(&result, cancel.load(std::sync::atomic::Ordering::Relaxed), clock.elapsed());
    let _ = on_event.send(match result {
        Ok(finished) => json!({
            "kind": "done",
            "path": job.output.to_string_lossy(),
            "wall_s": clock.elapsed().as_secs_f64(),
            "song_s": finished.song_ms / 1000.0,
        }),
        Err(e) => json!({
            "kind": "error",
            "message": e,
            "cancelled": cancel.load(std::sync::atomic::Ordering::Relaxed),
        }),
    });
}

#[tauri::command]
pub(crate) fn export_cancel(queue: tauri::State<'_, ExportQueue>, job_id: u32) -> Value {
    // A waiting job has no worker to report its end.
    if let Some(item) = queue.cancel(job_id) {
        let _ = item.job.on_event.send(json!({ "kind": "error", "message": "export cancelled", "cancelled": true }));
    }
    wrap_ok(json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Also checked against the frontend's actual request builder in Node.
    const REQUEST: &str = include_str!("../../../tools/tests/fixtures/export-request.json");

    #[test]
    fn export_uses_the_preview_aspect_and_timing() {
        let request: ExportRequest = serde_json::from_str(REQUEST).unwrap();
        assert_eq!(request.video_settings().unwrap().size(), (1600, 1200));
        assert_eq!(request.texture_mode, crate::skin::TextureMode::Hd);
        assert_eq!(request.render.skip, crate::intro::SkipMode::At(1250.0));
        assert_eq!(request.render.render_mode, crate::session::RenderMode::Lazer);
        assert_eq!(request.render.stage.pan_x, -17.0);
        assert!(!request.render.hud.scoreboard);
        assert_eq!(request.playback.global_offset_ms, -10);
        assert_eq!(request.playback.master_volume, Some(0.5));
        assert_eq!(request.playback.music_volume, Some(1.0));
        assert_eq!(request.playback.effect_volume, Some(0.25));
        assert_eq!(request.playback.stable_beatmap_hitsounds, Some(true));
        assert_eq!(request.playback.scroll_setting, Some(19.2));
        assert!(matches!(request.source, export::Source::Replay { chart: Some(_), .. }));
    }

    #[test]
    fn export_preserves_the_loaded_default_skin_source_and_accepts_older_requests() {
        use crate::skin::StableSkinSource::{Auto, Builtin};
        let mut json: Value = serde_json::from_str(REQUEST).unwrap();
        let source = |value| serde_json::from_value::<ExportRequest>(value).unwrap().stable_skin_source;
        assert_eq!(source(json.clone()), Auto);
        json["stableSkinSource"] = json!("builtin");
        assert_eq!(source(json.clone()), Builtin);
        json.as_object_mut().unwrap().remove("stableSkinSource");
        assert_eq!(source(json), Auto);
    }

    #[test]
    fn export_freezes_the_resolved_texture_preference_independently_of_video_size() {
        use crate::skin::TextureMode::{Hd, Sd, SdStrict};
        let mut json: Value = serde_json::from_str(REQUEST).unwrap();
        json["video"]["height"] = json!(768);
        for (label, mode) in [("hd", Hd), ("sd", Sd), ("sd-strict", SdStrict)] {
            assert_eq!(label.parse::<crate::skin::TextureMode>(), Ok(mode));
            json["textureMode"] = json!(label);
            let request: ExportRequest = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(request.texture_mode, mode);
            assert_eq!(request.video_settings().unwrap().size(), (1024, 768));
        }
        json["textureMode"] = json!("auto");
        assert!(serde_json::from_value::<ExportRequest>(json).is_err());
    }

    #[test]
    fn supersampling_is_opt_in_and_does_not_change_the_encoded_size() {
        let mut json: Value = serde_json::from_str(REQUEST).unwrap();
        json["video"] = json!({"aspectRatio": "16:9", "height": 720, "fps": 60, "bitrateMbps": 8});
        let read = |value| serde_json::from_value::<ExportRequest>(value).unwrap().video_settings().unwrap();
        let native = read(json.clone());
        assert_eq!(native.render_scale(), 2.0 / 3.0);
        json["video"]["supersample"] = json!(true);
        let sampled = read(json);
        assert_eq!(sampled.render_scale(), 1.0);
        assert_eq!(sampled.size(), native.size());
    }

    #[test]
    fn auto_preserves_the_preview_date_and_rejects_invalid_video_sizes() {
        let mut json: Value = serde_json::from_str(REQUEST).unwrap();
        json["source"] = json!({"kind": "auto", "chart": "auto.osu", "rate": 1.5, "dateText": "Auto"});
        json["video"]["aspectRatio"] = json!("16:10");
        let mut request: ExportRequest = serde_json::from_value(json).unwrap();
        assert_eq!(request.video_settings().unwrap().size(), (1920, 1200));
        assert!(matches!(&request.source, export::Source::Auto { date_text: Some(s), .. } if s == "Auto"));
        request.video.height = 768;
        assert!(request.video_settings().is_err());
    }
}
