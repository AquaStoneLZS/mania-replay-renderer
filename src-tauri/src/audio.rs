//! Audio decoding to PCM (preview self-decode). The webview's
//! `<audio>` element seeks MP3s via Chromium's fast-seek (byte-estimate),
//! and its clock never re-anchors to the actually decoded content — the
//! song position it reports drifts up to ≈±duration/512 from what is
//! audible. Decoding to the app's OWN PCM (symphonia, pure Rust,
//! dual-target)
//! makes a seek an exact index into the samples, and gives export
//! mixing the same decoder as the preview. Songs decode on demand
//! (`song`), so their length is not bounded by memory.

pub mod filter;
pub mod song;
pub mod tempo;
pub(crate) mod wav;

pub const GLOBAL_OFFSET_LIMIT_MS: i16 = 300;
pub const LOCAL_OFFSET_LIMIT_MS: i16 = 1000;

/// Chart time at which the first music sample plays. Global offset is in
/// real milliseconds, while local offset is in chart milliseconds. Positive
/// global offset delays music, positive local offset advances it (osu 官方 wiki).
pub fn music_start_ms(global: i16, local: i16, rate: f64) -> f64 {
    (f64::from(global.clamp(-GLOBAL_OFFSET_LIMIT_MS, GLOBAL_OFFSET_LIMIT_MS)) * rate
        - f64::from(local.clamp(-LOCAL_OFFSET_LIMIT_MS, LOCAL_OFFSET_LIMIT_MS)))
        .trunc()
}

#[cfg(test)]
mod offset_tests {
    #[test]
    fn global_offset_scales_with_rate_and_local_offset_keeps_chart_units() {
        use super::music_start_ms;
        assert_eq!(music_start_ms(0, 0, 1.0), 0.0);
        assert_eq!(music_start_ms(100, 0, 1.5), 150.0);
        assert_eq!(music_start_ms(0, 100, 1.5), -100.0);
        assert_eq!(music_start_ms(-130, 15, 0.75), -112.0);
        assert_eq!(music_start_ms(130, -15, 0.75), 112.0);
    }
}

/// Stereo PCM read a frame at a time: a sound held whole, or a song
/// decoded on demand.
pub trait Pcm {
    fn sample_rate(&self) -> u32;
    fn frames(&self) -> usize;
    /// Left and right (mono doubled); silence past the end.
    fn stereo_at(&self, frame: usize) -> [f32; 2];
}

/// Decoded, interleaved f32 PCM.
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub channels: usize,
    pub frames: usize,
    pub samples: Vec<f32>,
}

impl Pcm for DecodedAudio {
    fn sample_rate(&self) -> u32 { self.sample_rate }
    fn frames(&self) -> usize { self.frames }
    fn stereo_at(&self, frame: usize) -> [f32; 2] { DecodedAudio::stereo_at(self, frame) }
}

impl DecodedAudio {
    pub fn stereo_at(&self, frame: usize) -> [f32; 2] {
        if frame >= self.frames {
            return [0.0; 2];
        }
        let first = frame * self.channels;
        [self.samples[first], self.samples[first + usize::from(self.channels > 1)]]
    }
}
