use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::audio::{DecodedAudio, Pcm, tempo::Tempo};

use super::{APPLAUSE_MS, Timeline, encoder::ffmpeg_command};

fn wav_sample(bytes: &[u8], sample_rate: u32) -> Option<DecodedAudio> {
    let channels = crate::audio::wav::upsample(bytes, sample_rate)?;
    let frames = channels[0].len();
    let mut samples = Vec::with_capacity(frames * 2);
    if let Some(right) = channels.get(1) {
        for (&l, &r) in channels[0].iter().zip(right) {
            samples.extend([l, r]);
        }
    } else {
        // Preserve FFmpeg's mono-to-stereo gain used by existing exports.
        for x in &channels[0] {
            samples.extend([x * std::f32::consts::FRAC_1_SQRT_2; 2]);
        }
    }
    Some(DecodedAudio { sample_rate, channels: 2, frames, samples })
}

pub fn decode_skin_sound(ffmpeg: &Path, source: &Path, sample_rate: u32) -> Result<DecodedAudio, String> {
    if source.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
        && source.metadata().is_ok_and(|m| m.len() <= 16 * 1024 * 1024)
        && let Ok(bytes) = std::fs::read(source)
        && let Some(audio) = wav_sample(&bytes, sample_rate)
    {
        return Ok(audio);
    }
    let result = ffmpeg_command(ffmpeg).args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(source)
        .args(["-t", "10", "-vn", "-ac", "2", "-ar", &sample_rate.to_string(), "-f", "f32le", "-"])
        .stdin(Stdio::null()).output().map_err(|e| format!("decode skin sound: {e}"))?;
    sound_pcm(result, sample_rate)
}

/// The same for a sound held in memory (lazer's resource samples), fed
/// to ffmpeg on stdin.
pub fn decode_sound_bytes(ffmpeg: &Path, bytes: Vec<u8>, sample_rate: u32) -> Result<DecodedAudio, String> {
    if let Some(audio) = wav_sample(&bytes, sample_rate) {
        return Ok(audio);
    }
    let mut child = ffmpeg_command(ffmpeg).args(["-hide_banner", "-loglevel", "error", "-i", "pipe:0"])
        .args(["-t", "10", "-vn", "-ac", "2", "-ar", &sample_rate.to_string(), "-f", "f32le", "-"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("decode skin sound: {e}"))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    // Written from another thread so a full stdout pipe cannot stall it.
    let writer = std::thread::spawn(move || stdin.write_all(&bytes));
    let result = child.wait_with_output().map_err(|e| format!("decode skin sound: {e}"))?;
    let _ = writer.join();
    sound_pcm(result, sample_rate)
}

fn sound_pcm(result: std::process::Output, sample_rate: u32) -> Result<DecodedAudio, String> {
    if !result.status.success() {
        return Err(format!("decode skin sound: {}", String::from_utf8_lossy(&result.stderr).trim()));
    }
    let samples: Vec<_> = result.stdout.chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().expect("four PCM bytes"))).collect();
    Ok(DecodedAudio { sample_rate, channels: 2, frames: samples.len() / 2, samples })
}

/// Match core/preview-audio.js. Duck the song over 300 chart ms and
/// hold it at 70% until the video or song ends. Applause plays independently.
const RESULTS_MUSIC_GAIN: f32 = 0.7;
const RESULTS_DUCK_MS: f64 = 300.0;

/// A one-shot sound at a video ms with left and right gain.
/// (video ms, sound, left/right gain, playback frequency).
pub type Cue<'a> = (f64, &'a DecodedAudio, [f32; 2], f64);

/// A sound played at `rate` (`SampleChannel.Frequency`), `offset` output
/// frames in, by linear interpolation; `None` past its end.
fn cue_at(audio: &DecodedAudio, offset: usize, rate: f64) -> Option<[f32; 2]> {
    if rate == 1.0 {
        return (offset < audio.frames).then(|| audio.stereo_at(offset));
    }
    let position = offset as f64 * rate;
    let index = position.floor() as usize;
    if index >= audio.frames {
        return None;
    }
    let t = (position - index as f64) as f32;
    let [a0, a1] = audio.stereo_at(index);
    let [b0, b1] = audio.stereo_at(index + 1);
    Some([a0 + (b0 - a0) * t, a1 + (b1 - a1) * t])
}

/// Output frames a cue plays for.
fn cue_frames(audio: &DecodedAudio, rate: f64) -> usize {
    (audio.frames as f64 / rate).ceil() as usize
}

/// Use one clock for video frames and audio samples, with event positions
/// rounded once, never by accumulating the rounded duration of each frame.
/// `frequency`: the part of the timeline's rate played by resampling.
/// `gameplay`: hit samples, Nightcore and scene sounds in either mode, any order.
pub fn write_pcm(
    timeline: &Timeline,
    song: &impl Pcm,
    frequency: f64,
    music_start_ms: f64,
    preview_time_ms: i32,
    applause: Option<&DecodedAudio>,
    opening: &[Cue<'_>],
    gameplay: &[Cue<'_>],
    volumes: crate::shell::volumes::Volumes,
    path: &Path,
    cancelled: &AtomicBool,
) -> Result<(), String> {
    let sample_rate = f64::from(song.sample_rate());
    let to_sample = |ms: f64| (ms * sample_rate / 1000.0).round() as usize;
    let confirm = timeline.confirm_ms();
    let results_start = timeline.results_ms();
    let song_ms = song.frames() as f64 * 1000.0 / sample_rate;
    let audition = if timeline.lazer_select() {
        crate::intro::Audition::lazer(preview_time_ms, song_ms, confirm, timeline.rate())
    } else {
        crate::intro::Audition::new(preview_time_ms, song_ms, confirm)
    };
    let audition_start = to_sample(audition.source_ms);
    let mut audition_tempo = audition.lazer.then(|| Tempo::adjusted(song, audition_start, audition.rate, frequency));
    let mut loader_filters = crate::audio::filter::TrackFilters::new(song.sample_rate());
    let first_sample_video_ms = timeline.video_ms(music_start_ms);
    let first_sample = to_sample((confirm - first_sample_video_ms).max(0.0) * timeline.rate());
    let mut tempo = Tempo::adjusted(song, first_sample, timeline.rate(), frequency);
    let duck_end = to_sample(results_start + RESULTS_DUCK_MS / timeline.rate());
    // When the offset moves the music before confirmation, seek into it on
    // entry to gameplay, leaving the song-select audition intact.
    let song_start = to_sample(first_sample_video_ms.max(confirm));
    let confirm = to_sample(confirm);
    let applause_start = to_sample(results_start + APPLAUSE_MS / timeline.rate());
    let results_start = to_sample(results_start);
    let opening: Vec<_> = opening.iter().map(|&(ms, audio, gain, rate)| (to_sample(ms), audio, gain, rate)).collect();
    let mut gameplay: Vec<_> = gameplay.iter().map(|&(ms, audio, gain, rate)| (to_sample(ms), audio, gain, rate)).collect();
    gameplay.sort_by_key(|&(start, ..)| start);
    let mut next_cue = 0;
    let mut playing: Vec<(usize, &DecodedAudio, [f32; 2], f64)> = Vec::new();
    // Intro skip: at the click the song restarts from the landing point.
    let jump = timeline.jump()
        .map(|(land_ms, click_video_ms)| (to_sample(click_video_ms), to_sample(land_ms - music_start_ms)));
    // lazer's results screen leaves the track alone.
    let song_gain = |frame: usize| {
        if frame <= results_start || timeline.lazer_results() {
            1.0
        } else if frame >= duck_end {
            RESULTS_MUSIC_GAIN
        } else {
            let into = (frame - results_start) as f32 / (duck_end - results_start) as f32;
            1.0 - (1.0 - RESULTS_MUSIC_GAIN) * into
        }
    };
    let total = (timeline.frames() as f64 * sample_rate / f64::from(timeline.fps())).round() as usize;
    let mut out = BufWriter::new(File::create_new(path).map_err(|e| format!("create PCM: {e}"))?);
    let mut bytes = [0_u8; 4096 * 8];
    for begin in (0..total).step_by(4096) {
        if cancelled.load(Ordering::Relaxed) {
            return Err("export cancelled".into());
        }
        let end = (begin + 4096).min(total);
        for (i, sample) in bytes.chunks_exact_mut(8).take(end - begin).enumerate() {
            let frame = begin + i;
            let mut music = [0.0_f32; 2];
            if let Some((_, source)) = jump.filter(|&(at, _)| at == frame) {
                tempo = Tempo::adjusted(song, source, timeline.rate(), frequency);
            }
            if frame >= song_start {
                if let Some(v) = tempo.sample(song) {
                    let g = song_gain(frame);
                    music = v.map(|x| x * g);
                }
            } else if frame < confirm {
                let elapsed = frame as f64 * 1000.0 / sample_rate;
                let gain = audition.gain(elapsed);
                let value = if let Some(track) = &mut audition_tempo {
                    track.sample(song).or_else(|| {
                        *track = Tempo::adjusted(song, audition_start, audition.rate, frequency);
                        track.sample(song)
                    }).unwrap_or_default()
                } else {
                    song.stereo_at(audition_start + frame)
                };
                // The PlayerLoader's filters on the track mixer, updated
                // every 32 samples.
                let value = match audition.loader_ms.map(|at| elapsed - at).filter(|&l| l >= 0.0) {
                    Some(l) => {
                        if frame % 32 == 0 {
                            let (low, high) = crate::lazer_play::select::loader::filter_cutoffs(l);
                            loader_filters.set(low, high);
                        }
                        loader_filters.process(value)
                    }
                    None => value,
                };
                music = value.map(|sample| sample * gain);
            }
            let mut effects = [0.0_f32; 2];
            for &(start, cue, [gl, gr], rate) in &opening {
                if let Some([left, right]) = frame.checked_sub(start).and_then(|offset| cue_at(cue, offset, rate)) {
                    effects[0] += left * gl;
                    effects[1] += right * gr;
                }
            }
            while next_cue < gameplay.len() && gameplay[next_cue].0 <= frame {
                playing.push(gameplay[next_cue]);
                next_cue += 1;
            }
            for &(start, cue, [gl, gr], rate) in &playing {
                if let Some([left, right]) = cue_at(cue, frame - start, rate) {
                    effects[0] += left * gl;
                    effects[1] += right * gr;
                }
            }
            if let Some(applause) = applause.filter(|_| frame >= applause_start) {
                let a = applause.stereo_at(frame - applause_start);
                effects = [effects[0] + a[0] * 0.5, effects[1] + a[1] * 0.5];
            }
            let mix = |i: usize| (music[i] * volumes.music + effects[i] * volumes.effect) * volumes.master;
            let [left, right] = [mix(0), mix(1)];
            sample[..4].copy_from_slice(&left.to_le_bytes());
            sample[4..].copy_from_slice(&right.to_le_bytes());
        }
        playing.retain(|&(start, cue, _, rate)| start + cue_frames(cue, rate) > end);
        out.write_all(&bytes[..(end - begin) * 8]).map_err(|e| format!("write PCM: {e}"))?;
    }
    out.flush().map_err(|e| format!("flush PCM: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faster_cues_interpolate_and_end_sooner() {
        let audio = DecodedAudio { sample_rate: 48_000, channels: 1, frames: 4, samples: vec![0.0, 1.0, 2.0, 3.0] };
        assert_eq!(cue_at(&audio, 1, 1.0), Some([1.0, 1.0]));
        assert_eq!(cue_at(&audio, 1, 1.5), Some([1.5, 1.5]));
        assert_eq!(cue_at(&audio, 3, 1.5), None);
        assert_eq!(cue_frames(&audio, 2.0), 2);
        assert_eq!(cue_frames(&audio, 0.5), 8);
    }
}
