//! The track mixer's biquad filters (lazer `AudioFilter`: BASS_FX
//! `BQFParameters` with `fQ = 0.7` and no bandwidth, the RBJ cookbook
//! low-pass and high-pass), with the cutoff moving over time.
//!
//! Lazer source: osu.Game/Audio/Effects/AudioFilter.cs.

/// `AudioFilter.MAX_LOWPASS_CUTOFF`: at or above it the low-pass is
/// detached; the high-pass detaches at 1 Hz or below.
pub const MAX_LOWPASS_CUTOFF: f64 = 22049.0;
const Q: f64 = 0.7;

#[derive(Clone, Copy, Debug, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    /// Per channel: x[n-1], x[n-2], y[n-1], y[n-2].
    state: [[f64; 4]; 2],
}

impl Biquad {
    fn set(&mut self, high: bool, cutoff: f64, sample_rate: f64) {
        let w0 = std::f64::consts::TAU * cutoff / sample_rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * Q);
        let a0 = 1.0 + alpha;
        let (b0, b1) = if high { ((1.0 + cos) / 2.0, -(1.0 + cos)) } else { ((1.0 - cos) / 2.0, 1.0 - cos) };
        self.b = [b0 / a0, b1 / a0, b0 / a0];
        self.a = [-2.0 * cos / a0, (1.0 - alpha) / a0];
    }

    fn process(&mut self, channel: usize, x: f64) -> f64 {
        let [x1, x2, y1, y2] = self.state[channel];
        let y = self.b[0] * x + self.b[1] * x1 + self.b[2] * x2 - self.a[0] * y1 - self.a[1] * y2;
        self.state[channel] = [x, x1, y, y1];
        y
    }
}

/// A low-pass and a high-pass in series, each attached while its cutoff
/// (rounded to whole hertz, as `AudioFilter.Cutoff` is an int) is in range.
pub struct TrackFilters {
    sample_rate: f64,
    low: Option<(i64, Biquad)>,
    high: Option<(i64, Biquad)>,
}

impl TrackFilters {
    pub fn new(sample_rate: u32) -> Self {
        Self { sample_rate: f64::from(sample_rate), low: None, high: None }
    }

    /// Sets the cutoffs (`None`: detached, its state dropped).
    pub fn set(&mut self, low: Option<f64>, high: Option<f64>) {
        let update = |slot: &mut Option<(i64, Biquad)>, cutoff: Option<f64>, is_high: bool, rate: f64| {
            let cutoff = cutoff.map(|c| c.round() as i64).filter(|&c| if is_high { c > 1 } else { (c as f64) < MAX_LOWPASS_CUTOFF });
            match (cutoff, slot.as_mut()) {
                (None, _) => *slot = None,
                (Some(c), Some((current, filter))) => {
                    if *current != c {
                        *current = c;
                        filter.set(is_high, c as f64, rate);
                    }
                }
                (Some(c), None) => {
                    let mut filter = Biquad::default();
                    filter.set(is_high, c as f64, rate);
                    *slot = Some((c, filter));
                }
            }
        };
        update(&mut self.low, low, false, self.sample_rate);
        update(&mut self.high, high, true, self.sample_rate);
    }

    pub fn process(&mut self, sample: [f32; 2]) -> [f32; 2] {
        let mut out = sample;
        for (channel, value) in out.iter_mut().enumerate() {
            let mut x = f64::from(*value);
            if let Some((_, filter)) = &mut self.low {
                x = filter.process(channel, x);
            }
            if let Some((_, filter)) = &mut self.high {
                x = filter.process(channel, x);
            }
            *value = x as f32;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_pass_keeps_dc_and_cuts_nyquist() {
        let mut filters = TrackFilters::new(44100);
        filters.set(Some(1000.0), None);
        let mut last = [0.0; 2];
        for _ in 0..2000 {
            last = filters.process([1.0, 1.0]);
        }
        assert!((last[0] - 1.0).abs() < 1e-3);
        let mut peak = 0.0f32;
        for i in 0..2000 {
            let v = if i % 2 == 0 { 1.0 } else { -1.0 };
            let y = filters.process([v, v])[0];
            if i > 1000 {
                peak = peak.max(y.abs());
            }
        }
        assert!(peak < 0.01);
    }
}
