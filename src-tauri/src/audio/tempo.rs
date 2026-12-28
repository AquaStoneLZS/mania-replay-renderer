//! Waveform-similarity overlap-add on decoded samples. Both hosts use the
//! same source clock, window search and channel-paired mix.
//!
//! A frequency adjustment (lazer's `AdjustableProperty.Frequency`: speed
//! and pitch together) reads the song through a resampler first; the
//! stretch then runs on that resampled song. With no frequency change the
//! song is read sample for sample.

use super::Pcm;

pub struct Tempo {
    /// Positions below are in frames of the (resampled) song.
    start: usize,
    /// The time-stretch factor.
    rate: f64,
    frequency: f64,
    frames: usize,
    produced: usize,
    length: usize,
    hop: usize,
    overlap: usize,
    search: usize,
    match_samples: Vec<[f32; 2]>,
    previous: usize,
    grain: usize,
}

impl Tempo {
    pub fn new<A: Pcm + ?Sized>(audio: &A, start: usize, rate: f64) -> Self {
        Self::adjusted(audio, start, rate, 1.0)
    }

    /// Plays from source frame `start` at `speed`, of which `frequency` is
    /// played by resampling (pitch follows) and the rest by stretching.
    pub fn adjusted<A: Pcm + ?Sized>(audio: &A, start: usize, speed: f64, frequency: f64) -> Self {
        let start = start.min(audio.frames());
        let (frames, start) = if frequency == 1.0 {
            (audio.frames(), start)
        } else {
            let frames = (audio.frames() as f64 / frequency).floor() as usize;
            (frames, ((start as f64 / frequency).round() as usize).min(frames))
        };
        let rate = speed / frequency;
        // osu.Framework/Audio/Track/TrackBass.cs sets a 30 ms source sequence
        // with 4 ms of overlap. Convert those source times to resampled frames.
        let frames_per_ms = f64::from(audio.sample_rate()) / (frequency * 1000.0);
        let sequence = (30.0 * frames_per_ms).round().max(2.0) as usize;
        let min_overlap = (4.0 * frames_per_ms).round().max(1.0) as usize;
        // After silence the next grain starts at its nominal target. Keep
        // that step within the sequence so it cannot skip an entire attack.
        let max_hop = (sequence as f64 / rate).floor() as usize;
        let hop = (sequence - min_overlap).min(max_hop).max(1);
        let overlap = sequence - hop;
        let search = (14.0 * frames_per_ms).round() as usize;
        Self {
            start,
            rate,
            frequency,
            frames,
            length: ((frames - start) as f64 / rate).round() as usize,
            produced: 0,
            hop,
            overlap,
            search,
            match_samples: Vec::new(),
            previous: start,
            grain: start,
        }
    }

    /// Frame `frame` of the (resampled) song.
    fn read<A: Pcm + ?Sized>(&self, audio: &A, frame: usize) -> [f32; 2] {
        if self.frequency == 1.0 {
            audio.stereo_at(frame)
        } else {
            resample(audio, frame as f64 * self.frequency, (1.0 / self.frequency).min(1.0))
        }
    }

    pub fn len(&self) -> usize { self.length }

    pub fn sample<A: Pcm + ?Sized>(&mut self, audio: &A) -> Option<[f32; 2]> {
        let index = self.produced;
        if index >= self.length {
            return None;
        }
        self.produced += 1;
        if self.rate == 1.0 || index < self.hop {
            return Some(self.read(audio, self.start + index));
        }
        let phase = index % self.hop;
        if phase == 0 {
            self.previous = self.grain;
            // Anchor every grain to elapsed transport time. Search offsets
            // improve the splice locally and never accumulate as clock drift.
            let target = self.start + (index as f64 * self.rate).round() as usize;
            self.grain = self.match_grain(audio, target);
        }
        let b = self.read(audio, self.grain + phase);
        if phase >= self.overlap {
            return Some(b);
        }
        let a = self.read(audio, self.previous + self.hop + phase);
        let blend = (phase + 1) as f32 / (self.overlap + 1) as f32;
        Some(std::array::from_fn(|c| a[c] + (b[c] - a[c]) * blend))
    }

    fn match_grain<A: Pcm + ?Sized>(&mut self, audio: &A, target: usize) -> usize {
        let low = target.saturating_sub(self.search).max(self.start);
        let high = (target + self.search).min(self.frames.saturating_sub(1));
        if low > high {
            return target;
        }
        let tail = self.previous + self.hop;
        let window_start = low.min(tail);
        let window_end = high.max(tail) + self.overlap;
        // Neighbouring candidates share almost all their frames. Read them
        // once so a wider search stays cheap when pitch also needs resampling.
        self.match_samples.clear();
        for frame in window_start..window_end {
            let sample = self.read(audio, frame);
            self.match_samples.push(sample);
        }
        let tail = tail - window_start;
        let reference = &self.match_samples[tail..tail + self.overlap];
        let old_power: f64 = reference.iter().step_by(3)
            .map(|&[l, r]| f64::from(l).powi(2) + f64::from(r).powi(2))
            .sum();
        if old_power < 1e-9 {
            return target;
        }
        let compare = |candidate: usize, best: &mut usize, best_score: &mut f64| {
            let start = candidate - window_start;
            let samples = &self.match_samples[start..start + self.overlap];
            let (mut dot, mut power) = (0.0, 0.0);
            for (a, b) in reference.iter().zip(samples).step_by(3) {
                for c in 0..2 {
                    let x = f64::from(a[c]);
                    let y = f64::from(b[c]);
                    dot += x * y;
                    power += y * y;
                }
            }
            let score = dot / (old_power * power).max(1e-18).sqrt();
            if score > *best_score || (score == *best_score && candidate.abs_diff(target) < best.abs_diff(target)) {
                *best = candidate;
                *best_score = score;
            }
        };
        // A coarse sweep and one small refinement keep real-time cost bounded.
        let mut best = target.min(high);
        let mut best_score = -2.0;
        compare(best, &mut best, &mut best_score);
        for candidate in (low..=high).step_by(6) {
            compare(candidate, &mut best, &mut best_score);
        }
        let midpoint = best;
        for candidate in midpoint.saturating_sub(5).max(low)..=(midpoint + 5).min(high) {
            compare(candidate, &mut best, &mut best_score);
        }
        best
    }
}

/// Half the taps of the resampler (BASS's default sample rate conversion
/// is an 8-point sinc; its exact window is not public, Hann is ours).
const TAPS: i64 = 4;

/// The song at fractional frame `position`: a windowed sinc with its
/// cutoff (relative to the source Nyquist) lowered when reading faster.
fn resample<A: Pcm + ?Sized>(audio: &A, position: f64, cutoff: f64) -> [f32; 2] {
    let base = position.floor();
    let fraction = position - base;
    let base = base as i64;
    let (mut left, mut right, mut total) = (0.0, 0.0, 0.0);
    for k in (1 - TAPS)..=TAPS {
        let x = k as f64 - fraction;
        let window = 0.5 * (1.0 + (std::f64::consts::PI * x / TAPS as f64).cos());
        let weight = if x == 0.0 { 1.0 } else {
            let t = std::f64::consts::PI * cutoff * x;
            t.sin() / t
        } * window;
        total += weight;
        let frame = base + k;
        if frame >= 0 {
            let [l, r] = audio.stereo_at(frame as usize);
            left += weight * f64::from(l);
            right += weight * f64::from(r);
        }
    }
    [(left / total) as f32, (right / total) as f32]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::DecodedAudio;

    fn tone(frames: usize, sample_rate: u32, hz: f64) -> DecodedAudio {
        let samples = (0..frames).flat_map(|i| {
            let v = (2.0 * std::f64::consts::PI * hz * i as f64 / f64::from(sample_rate)).sin() as f32;
            [v, v]
        }).collect();
        DecodedAudio { sample_rate, channels: 2, frames, samples }
    }

    /// Zero crossings per second of the left channel.
    fn frequency_of(samples: &[[f32; 2]], sample_rate: u32) -> f64 {
        let crossings = samples.windows(2).filter(|w| (w[0][0] < 0.0) != (w[1][0] < 0.0)).count();
        crossings as f64 / 2.0 / (samples.len() as f64 / f64::from(sample_rate))
    }

    fn play(mut tempo: Tempo, audio: &DecodedAudio) -> Vec<[f32; 2]> {
        std::iter::from_fn(|| tempo.sample(audio)).collect()
    }

    #[test]
    fn unadjusted_frequency_reads_the_song_sample_for_sample() {
        let audio = tone(4800, 48_000, 440.0);
        let plain = play(Tempo::new(&audio, 100, 1.0), &audio);
        assert_eq!(plain, (100..4800).map(|i| audio.stereo_at(i)).collect::<Vec<_>>());
        assert_eq!(resample(&audio, 1234.0, 1.0), audio.stereo_at(1234));
    }

    #[test]
    fn frequency_shifts_pitch_and_stretch_keeps_it() {
        let rate = 48_000;
        let audio = tone(rate as usize * 2, rate, 440.0);
        // DT 1.2 with "adjust pitch": all of it by frequency.
        let pitched = play(Tempo::adjusted(&audio, 0, 1.2, 1.2), &audio);
        assert_eq!(pitched.len(), (2.0 * f64::from(rate) / 1.2).round() as usize);
        assert!((frequency_of(&pitched, rate) - 528.0).abs() < 3.0);
        // Without it: stretched, same pitch.
        let stretched = play(Tempo::adjusted(&audio, 0, 1.2, 1.0), &audio);
        assert_eq!(stretched.len(), pitched.len());
        assert!((frequency_of(&stretched, rate) - 440.0).abs() < 3.0);
        // Nightcore at 1.3: pitched by 1.5, then slowed to 1.3 overall.
        let nightcore = play(Tempo::adjusted(&audio, 0, 1.3, 1.5), &audio);
        assert_eq!(nightcore.len(), ((2.0 * f64::from(rate) / 1.5).floor() / (1.3 / 1.5)).round() as usize);
        assert!((frequency_of(&nightcore, rate) - 660.0).abs() < 4.0);
    }

    #[test]
    fn double_time_keeps_short_attacks_after_silence() {
        for sr in [44_100, 48_000] {
            let start = sr as usize / 2;
            let width = sr as usize * 6 / 1000;
            let mut audio = DecodedAudio {
                sample_rate: sr, channels: 1, frames: sr as usize, samples: vec![0.0; sr as usize],
            };
            for (i, sample) in audio.samples[start..start + width].iter_mut().enumerate() {
                let phase = std::f64::consts::PI * i as f64;
                *sample = ((2000.0 * phase / f64::from(sr)).sin() * (phase / width as f64).sin().powi(2)) as f32;
            }
            let output = play(Tempo::new(&audio, 0, 1.5), &audio);
            assert_eq!(output.len(), (f64::from(sr) / 1.5).round() as usize);
            let peak = output.iter().map(|s| s[0].abs()).fold(0.0, f32::max);
            assert!(peak > 0.25, "{sr} Hz: attack peak {peak}");
        }
    }

    #[test]
    fn custom_daycore_concentrates_energy_at_the_shifted_tones() {
        let sample_rate = 48_000;
        let frequencies = [160.0, 440.0, 2204.0, 4604.0];
        let mut audio = tone(sample_rate as usize * 2, sample_rate, frequencies[0]);
        for hz in &frequencies[1..] {
            let component = tone(audio.frames, sample_rate, *hz);
            for (sample, value) in audio.samples.iter_mut().zip(component.samples) {
                *sample += value;
            }
        }
        for sample in &mut audio.samples {
            *sample *= 0.25;
        }
        let output = play(Tempo::adjusted(&audio, 0, 0.7, 0.75), &audio);
        assert_eq!(output.len(), (audio.frames as f64 / 0.7).round() as usize);
        // One interior second puts all the expected tones on distinct Fourier bins.
        let span = &output[24_000..72_000];
        let total: f64 = span.iter().map(|sample| f64::from(sample[0]).powi(2)).sum();
        let on_tones: f64 = frequencies.iter().map(|&hz| {
            let [mut sin, mut cos] = [0.0, 0.0];
            for (i, sample) in span.iter().enumerate() {
                let phase = std::f64::consts::TAU * hz * 0.75 * i as f64 / f64::from(sample_rate);
                let (s, c) = phase.sin_cos();
                sin += f64::from(sample[0]) * s;
                cos += f64::from(sample[0]) * c;
            }
            2.0 * (sin * sin + cos * cos) / span.len() as f64
        }).sum();
        let unwanted = 1.0 - on_tones / total;
        assert!(unwanted < 0.25, "0.7× Daycore: {:.1}% of energy outside the expected tones", unwanted * 100.0);
    }
}
