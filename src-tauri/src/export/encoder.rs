use std::{
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use crate::{
    gpu::offscreen::OffscreenRenderer,
    gpu::pipeline::GpuFrame,
    session::RenderSession,
};

use super::{Progress, Timeline, VideoSettings};

/// FFmpeg is a console program. The GUI has no console, so Windows would
/// open a new console window for every child unless told not to.
pub(super) fn ffmpeg_command(ffmpeg: &Path) -> Command {
    let mut command = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub fn ffmpeg_path(override_path: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(path) = override_path {
        return path.canonicalize().map_err(|e| format!("FFmpeg path: {e}"));
    }
    let exe = std::env::current_exe().map_err(|e| format!("program path: {e}"))?;
    let path = exe.parent().ok_or("program directory missing")?.join("tools/ffmpeg/ffmpeg.exe");
    if !path.is_file() {
        return Err(format!("missing bundled FFmpeg: {} (or use --ffmpeg)", path.display()));
    }
    Ok(path)
}

struct Encoder {
    name: &'static str,
    args: &'static [&'static str],
}

const H264: &[Encoder] = &[
    Encoder { name: "h264_nvenc", args: &[] },
    Encoder { name: "h264_amf", args: &[] },
    Encoder { name: "h264_qsv", args: &[] },
    Encoder { name: "h264_mf", args: &["-hw_encoding", "0"] },
];

impl Encoder {
    fn use_in(&self, command: &mut Command, video: VideoSettings) {
        command.args(["-c:v", self.name, "-pix_fmt", "nv12", "-b:v"]);
        command.arg(format!("{}M", video.bitrate_mbps));
        command.args(self.args);
    }
}

fn select_encoder(ffmpeg: &Path, video: VideoSettings) -> Result<&'static Encoder, String> {
    let (width, height) = video.size();
    let mut failures = Vec::new();
    for encoder in H264 {
        // Listing encoders only confirms build support. A tiny encode also
        // checks the driver, runtime DLL and the requested pixel format.
        let mut probe = ffmpeg_command(ffmpeg);
        // Probe at the output size and rate: drivers cap both.
        probe.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-f", "lavfi", "-i"]);
        probe.arg(format!("color=c=black:s={width}x{height}:r={}", video.fps));
        probe.args(["-frames:v", "8"]);
        encoder.use_in(&mut probe, video);
        let output = probe.args(["-f", "null", "-"]).stdin(Stdio::null()).output()
            .map_err(|e| format!("run FFmpeg encoder probe: {e}"))?;
        if output.status.success() {
            return Ok(encoder);
        }
        failures.push(format!("{}: {}", encoder.name, String::from_utf8_lossy(&output.stderr).trim()));
    }
    Err(format!("no usable H.264 encoder\n{}", failures.join("\n")))
}

pub fn encode(
    ffmpeg: &Path,
    video: &mut RenderSession,
    timeline: &Timeline,
    audio_pcm: &Path,
    audio_sample_rate: u32,
    video_settings: VideoSettings,
    partial_output: &Path,
    cancelled: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), String> {
    let total = timeline.frames();
    progress(Progress::Rendering { done: 0, total });
    let encoder = select_encoder(ffmpeg, video_settings)?;
    eprintln!("H.264 encoder: {}", encoder.name);
    let mut gpu = OffscreenRenderer::for_export(
        video_settings.full_power, video_settings.render_scale(), video_settings.aspect,
    )?;
    eprintln!("Video pipe: {}", gpu.pixel_format());
    let mut command = ffmpeg_command(ffmpeg);
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n"]);
    command.args(["-f", "rawvideo", "-pixel_format", gpu.pixel_format(), "-video_size"]);
    let (width, height) = gpu.size();
    command.arg(format!("{width}x{height}"));
    command.args(["-framerate", &timeline.fps().to_string(), "-i", "pipe:0"]);
    command.args(["-f", "f32le", "-ar", &audio_sample_rate.to_string(), "-ac", "2", "-i"]);
    command.arg(audio_pcm);
    command.args(["-map", "0:v:0", "-map", "1:a:0"]);
    let (out_w, out_h) = video_settings.size();
    if (out_w, out_h) != (width, height) {
        // Only supersampled jobs have a larger offscreen target.
        command.args(["-vf", &format!("scale={out_w}:{out_h}:flags=lanczos")]);
    }
    encoder.use_in(&mut command, video_settings);
    command.args([
        "-c:a", "aac", "-profile:a", "aac_low", "-ar", "48000", "-ac", "2", "-b:a", "320k",
        "-movflags", "+faststart", "-f", "mp4",
    ]);
    let mut child = command.arg(partial_output)
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("start FFmpeg: {e}"))?;
    let stdin = child.stdin.take().expect("piped FFmpeg stdin");
    let mut stderr = child.stderr.take().expect("piped FFmpeg stderr");
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let log = scope.spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).trim().to_owned()
        });
        let monitor = scope.spawn(|| wait_for_encoder(&mut child, &stop, cancelled));
        let mut stdin = BufWriter::with_capacity(256 * 1024, stdin);
        let mut render_frames = |submit: &mut dyn FnMut(GpuFrame<'_>) -> Result<(), String>| {
            for i in 0..total {
                if cancelled.load(Ordering::Relaxed) {
                    return Err("export cancelled".into());
                }
                video.prepare_gpu(timeline.frame(i));
                submit(video.gpu_frame()?)?;
                progress(Progress::Rendering { done: i + 1, total });
            }
            Ok::<(), String>(())
        };
        let render = (|| {
            if video_settings.full_power {
                gpu.stream_parallel(&mut stdin, render_frames)?;
            } else {
                render_frames(&mut |frame| {
                    gpu.submit(frame)?;
                    if gpu.is_full() {
                        gpu.write_oldest(&mut stdin)?;
                    }
                    Ok(())
                })?;
                while gpu.write_oldest(&mut stdin)? {}
            }
            stdin.flush().map_err(|e| format!("flush video pipe: {e}"))?;
            Ok::<(), String>(())
        })();
        if render.is_err() {
            stop.store(true, Ordering::Relaxed);
        } else {
            progress(Progress::Finalizing);
        }
        drop(stdin);
        let exit = monitor.join().expect("FFmpeg monitor");
        let log = log.join().expect("FFmpeg stderr reader");
        if cancelled.load(Ordering::Relaxed) {
            return Err("export cancelled".into());
        }
        match (render, exit) {
            (Ok(()), Ok(status)) if status.success() => Ok(()),
            (render, exit) => {
                let cause = render.err().or_else(|| exit.err()).unwrap_or_else(|| "FFmpeg exited with an error".into());
                if log.is_empty() { Err(cause) } else { Err(format!("{cause}: {log}")) }
            }
        }
    })
}

fn wait_for_encoder(
    child: &mut Child, stop: &AtomicBool, cancelled: &AtomicBool,
) -> Result<std::process::ExitStatus, String> {
    let result = loop {
        if stop.load(Ordering::Relaxed) || cancelled.load(Ordering::Relaxed) {
            break Ok(());
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(e) => break Err(e),
        }
    };
    let _ = child.kill();
    let waited = child.wait();
    result.and(waited).map_err(|e| format!("wait for FFmpeg: {e}"))
}
