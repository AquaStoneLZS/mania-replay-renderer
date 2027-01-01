//! Short game samples only. Decode uncompressed WAV at its original rate
//! before interpolation, so the host decoder cannot filter the attack first.

use std::f64::consts::PI;
use std::sync::OnceLock;

// A symmetric Blackman-windowed sinc keeps the passband close to the
// source Nyquist limit. Cache fractional delays across files and rates.
const TAPS: usize = 192;
const PHASES: usize = 1024;

fn kernels() -> &'static [[f32; TAPS]] {
    static TABLE: OnceLock<Vec<[f32; TAPS]>> = OnceLock::new();
    TABLE.get_or_init(|| (0..=PHASES).map(|phase| {
        let mut kernel = std::array::from_fn(|i| {
            let x = i as f64 - (TAPS / 2 - 1) as f64 - phase as f64 / PHASES as f64;
            if x == 0.0 { return 1.0; }
            let angle = PI * x / (TAPS / 2) as f64;
            let window = 0.42 + 0.5 * angle.cos() + 0.08 * (2.0 * angle).cos();
            (window * (PI * x).sin() / (PI * x)) as f32
        });
        let sum: f32 = kernel.iter().sum();
        for tap in &mut kernel { *tap /= sum; }
        kernel
    }).collect())
}

fn interpolate(input: &[f32], rate: u32, target: u32) -> Vec<f32> {
    let table = kernels();
    // Centre the kernel at frame zero. Padding adds no latency or tail.
    let mut padded = vec![0.0; input.len() + TAPS];
    padded[TAPS / 2 - 1..][..input.len()].copy_from_slice(input);
    let target = u64::from(target);
    let length = (input.len() as u64 * target).div_ceil(u64::from(rate));
    (0..length).map(|frame| {
        let pos = frame * u64::from(rate);
        let i = (pos / target) as usize;
        let phase = ((pos % target) * PHASES as u64 + target / 2) / target;
        if phase == 0 { return input[i]; }
        let weights = &table[phase as usize];
        let samples = &padded[i..i + TAPS];
        // Independent accumulators shorten the dependency chain in WASM.
        let mut sums = [0.0; 4];
        for (s, w) in samples.chunks_exact(4).zip(weights.chunks_exact(4)) {
            for k in 0..4 { sums[k] += s[k] * w[k]; }
        }
        sums.iter().sum()
    }).collect()
}

fn chunks(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    if !bytes.starts_with(b"RIFF") || bytes.get(8..12)? != b"WAVE" { return None; }
    let size = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
    let mut rest = bytes.get(8..)?.get(..size)?.get(4..)?;
    let mut fmt = None;
    while rest.len() >= 8 {
        let size = u32::from_le_bytes(rest[4..8].try_into().ok()?) as usize;
        let body = &rest[8..];
        let chunk = body.get(..size)?;
        match &rest[..4] {
            b"fmt " => fmt = Some(chunk),
            b"data" => return Some((fmt?, chunk)),
            _ => {}
        }
        rest = body.get(size + (size & 1)..)?;
    }
    None
}

/// Planar PCM, with mono still mono. Other formats, downsampling and
/// long sounds use the existing host decoders.
pub(crate) fn upsample(bytes: &[u8], target: u32) -> Option<Vec<Vec<f32>>> {
    let (fmt, data) = chunks(bytes)?;
    let fmt: &[u8; 16] = fmt.get(..16)?.try_into().ok()?;
    let format = u16::from_le_bytes([fmt[0], fmt[1]]);
    let channels = u16::from_le_bytes([fmt[2], fmt[3]]) as usize;
    let rate = u32::from_le_bytes(fmt[4..8].try_into().ok()?);
    let stride = u16::from_le_bytes([fmt[12], fmt[13]]) as usize;
    let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
    if !(1..=2).contains(&channels) || !(4000..target).contains(&rate) || target > 192000
        || !matches!((format, bits), (1, 8 | 16 | 24 | 32) | (3, 32))
        || stride != channels * usize::from(bits / 8) || data.is_empty()
        || data.len() % stride != 0 || data.len() / stride > rate as usize * 10
    {
        return None;
    }

    let mut planes = Vec::with_capacity(channels);
    for c in 0..channels {
        let mut input = Vec::with_capacity(data.len() / stride);
        for frame in data.chunks_exact(stride) {
            let s = &frame[c * (stride / channels)..];
            let sample = match (format, bits) {
                (1, 8) => (f32::from(s[0]) - 128.0) / 128.0,
                (1, 16) => f32::from(i16::from_le_bytes([s[0], s[1]])) / 32768.0,
                (1, 24) => i32::from_le_bytes([0, s[0], s[1], s[2]]) as f32 / 2147483648.0,
                (1, 32) => i32::from_le_bytes(s[..4].try_into().ok()?) as f32 / 2147483648.0,
                (3, 32) => f32::from_le_bytes(s[..4].try_into().ok()?),
                _ => return None,
            };
            if !sample.is_finite() { return None; }
            input.push(sample);
        }
        planes.push(interpolate(&input, rate, target));
    }
    Some(planes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(format: u16, channels: u16, bits: u16, data: &[u8]) -> Vec<u8> {
        let stride = channels * (bits / 8);
        let mut bytes = b"RIFF\0\0\0\0WAVEJUNK\x01\0\0\0x\0fmt \x10\0\0\0".to_vec();
        bytes.extend(format.to_le_bytes());
        bytes.extend(channels.to_le_bytes());
        bytes.extend(22050u32.to_le_bytes());
        bytes.extend((22050 * u32::from(stride)).to_le_bytes());
        bytes.extend(stride.to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
        let size = bytes.len() as u32 - 8;
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn integer_and_float_levels_survive_rate_conversion_without_clipping() {
        for (bits, input) in [
            (8, &[0, 192][..]),
            (16, &[0, 128, 0, 64]),
            (24, &[0, 0, 128, 0, 0, 64]),
            (32, &[0, 0, 0, 128, 0, 0, 0, 64]),
        ] {
            let mono = upsample(&wav(1, 1, bits, input), 44100).unwrap();
            assert_eq!(mono.len(), 1);
            assert_eq!(mono[0].len(), 4);
            assert_eq!([mono[0][0], mono[0][2]], [-1.0, 0.5]);
        }
        let samples = [1.125f32, 0.0, -0.25, 0.0].map(f32::to_le_bytes);
        let stereo = upsample(&wav(3, 2, 32, samples.as_flattened()), 44100).unwrap();
        assert_eq!([stereo[0][0], stereo[0][2]], [1.125, -0.25]);
        assert_eq!(stereo[1], [0.0; 4]);
    }

    #[test]
    fn near_nyquist_transient_detail_is_preserved_without_a_time_shift() {
        // A 10.7 kHz probe exercises the part of 22.05 kHz samples that
        // browser rate conversion attenuates most. Check phase as well as level.
        let tone = |i: usize, hz: f64| (2.0 * PI * 10700.0 * i as f64 / hz).sin() as f32;
        let input: Vec<_> = (0..2205).map(|i| tone(i, 22050.0)).collect();
        for rate in [44100, 48000] {
            let pcm = interpolate(&input, 22050, rate);
            assert_eq!(pcm.len(), rate as usize / 10);
            let mut error = 0.0_f32;
            for i in 256..pcm.len() - 256 {
                error = error.max((pcm[i] - tone(i, f64::from(rate))).abs());
            }
            assert!(error < 0.003, "maximum error {error} at {rate} Hz");
        }
    }

    #[test]
    fn unsupported_or_incomplete_files_go_to_the_host_decoder() {
        let bytes = wav(1, 2, 16, &[0; 16]);
        for n in 0..bytes.len() {
            assert!(upsample(&bytes[..n], 48000).is_none());
        }
        for rate in [0, 11025, 22050, u32::MAX] {
            assert!(upsample(&bytes, rate).is_none());
        }
        assert!(upsample(&wav(3, 1, 32, &f32::NAN.to_le_bytes()), 48000).is_none());
        assert!(upsample(&wav(1, 3, 16, &[0; 6]), 48000).is_none());
        assert!(upsample(&wav(6, 1, 8, &[0; 2]), 48000).is_none());
        assert!(upsample(&wav(1, 1, 8, &vec![128; 220501]), 48000).is_none());
        assert!(upsample(&wav(1, 2, 16, &[0; 3]), 48000).is_none());
        let mut corrupt = bytes;
        corrupt[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(upsample(&corrupt, 48000).is_none());
    }
}
