//! CPU equivalent of gpu/quad.rs BLUR_SHADER, from osu-framework (MIT)
//! osu.Framework/Resources/Shaders/sh_Blur.fs.

use super::{Pixel, sample};
use crate::gpu::quad::BlurLayer;
use tiny_skia::{IntSize, Pixmap};

pub(super) fn apply(pm: &mut Pixmap, layer: &BlurLayer) -> bool {
    let mut line = Vec::new();
    for (radius, sigma, [dx, dy]) in layer.passes() {
        // Each sample at i - 0.5 contributes equally to texels i - 1 and i.
        // The shader checks the cut-off only after sampling the entire pair.
        let gauss = |x: f32| 0.39894 * (-0.5 * x * x / (sigma * sigma)).exp() / sigma;
        let centre = gauss(0.0);
        let mut total = centre;
        let mut pairs = [0.0; 100];
        let weights = &mut pairs[..radius.div_ceil(2) as usize];
        for (i, weight) in weights.iter_mut().enumerate() {
            *weight = gauss(2.0 * i as f32 + 1.5);
            total += 4.0 * *weight;
        }
        for weight in weights.iter_mut() {
            *weight /= total;
        }
        let ok = if dx.abs() < 1e-6 || dy.abs() < 1e-6 {
            axis_pass(pm, dx.abs() < 1e-6, centre / total, weights, &mut line)
        } else {
            rotated_pass(pm, [dx, dy], centre / total, weights)
        };
        if !ok {
            return false;
        }
    }
    true
}

fn axis_pass(
    pm: &mut Pixmap,
    vertical: bool,
    centre: f32,
    weights: &[f32],
    line: &mut Vec<Pixel>,
) -> bool {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let (len, step, lines, stride) = if vertical { (h, w, w, 1) } else { (w, 1, h, w) };
    let pad = weights.len() * 2;
    let size = len + 2 * pad;
    if len == 1 {
        return true;
    }
    if line
        .try_reserve_exact(size.saturating_sub(line.len()))
        .is_err()
    {
        return false;
    }
    line.resize(size, [0; 4]);
    let pixels = pm.data_mut().as_chunks_mut::<4>().0;
    for row in 0..lines {
        let start = row * stride;
        // Snapshot just one scanline, including ClampToEdge padding.
        line[..pad].fill(pixels[start]);
        line[pad + len..].fill(pixels[start + (len - 1) * step]);
        for (i, p) in line[pad..pad + len].iter_mut().enumerate() {
            *p = pixels[start + i * step];
        }
        for (i, window) in line.windows(2 * pad + 1).enumerate() {
            let mut sum = window[pad].map(|v| v as f32 * centre);
            for (j, &weight) in weights.iter().enumerate() {
                let l = pad - (2 * j + 2);
                let r = pad + (2 * j + 2);
                for (k, channel) in sum.iter_mut().enumerate() {
                    let pair = window[l][k] as u16
                        + window[l + 1][k] as u16
                        + window[r - 1][k] as u16
                        + window[r][k] as u16;
                    *channel += pair as f32 * weight;
                }
            }
            pixels[start + i * step] = sum.map(|v| (v + 0.5) as u8);
        }
    }
    true
}

fn rotated_pass(pm: &mut Pixmap, direction: [f32; 2], centre: f32, weights: &[f32]) -> bool {
    // Oblique taps cross scanlines, so keep the source intact for this pass.
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(pm.data().len()).is_err() {
        return false;
    }
    bytes.extend_from_slice(pm.data());
    let size = IntSize::from_wh(pm.width(), pm.height()).unwrap();
    let src = Pixmap::from_vec(bytes, size).unwrap();
    let pixels = pm.data_mut().as_chunks_mut::<4>().0;
    for (y, row) in pixels.chunks_exact_mut(src.width() as usize).enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            let (x, y) = (x as f32, y as f32);
            let mut sum = pixel.map(|v| v as f32 * centre);
            for (i, &weight) in weights.iter().enumerate() {
                let [dx, dy] = direction.map(|d| d * (2.0 * i as f32 + 1.5));
                let left = sample(&src, x - dx, y - dy);
                let right = sample(&src, x + dx, y + dy);
                for k in 0..4 {
                    sum[k] += (left[k] + right[k]) * (510.0 * weight);
                }
            }
            *pixel = sum.map(|v| (v + 0.5) as u8);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(sigma: [f32; 2], rotation: f32) -> BlurLayer {
        BlurLayer {
            rect: [0.0, 0.0, 9.0, 9.0],
            scale: 1.0,
            sigma,
            rotation,
            clear: [0.0; 4],
            quads: Vec::new(),
            slot: 0,
        }
    }

    fn impulse(x: usize, y: usize) -> Pixmap {
        let mut pm = Pixmap::new(9, 9).unwrap();
        pm.data_mut().as_chunks_mut::<4>().0[y * 9 + x] = [255; 4];
        pm
    }

    #[test]
    fn zero_sigma_is_identity_and_constant_colour_survives_both_passes() {
        let mut pm = impulse(4, 4);
        assert!(apply(&mut pm, &layer([0.0; 2], 0.0)));
        assert_eq!(pm.data(), impulse(4, 4).data());
        pm.data_mut().as_chunks_mut::<4>().0.fill([10, 20, 30, 40]);
        let before = pm.clone();
        assert!(apply(&mut pm, &layer([5.0, 2.0], 0.0)));
        assert_eq!(pm.data(), before.data());
    }

    #[test]
    fn odd_radius_includes_the_last_half_texel_pair() {
        let mut pm = impulse(4, 4);
        assert!(apply(&mut pm, &layer([1.5, 0.0], 0.0)));
        let pixels = pm.data().as_chunks::<4>().0;
        assert_eq!(
            pixels[36..45],
            [5, 5, 42, 42, 69, 42, 42, 5, 5].map(|v| [v; 4])
        );
        assert_eq!(pixels[31], [0; 4]);
    }

    #[test]
    fn vertical_sampling_clamps_at_the_edge() {
        let mut pm = impulse(4, 0);
        assert!(apply(&mut pm, &layer([0.0, 1.0], 0.0)));
        let pixels = pm.data().as_chunks::<4>().0;
        assert_eq!(pixels[4], [183; 4]);
        assert_eq!(pixels[13], [72; 4]);
        assert_eq!(pixels[22], [36; 4]);
        assert_eq!(pixels[5], [0; 4]);
    }

    #[test]
    fn oblique_sampling_is_symmetric_and_bilinear() {
        let mut pm = impulse(4, 4);
        assert!(apply(&mut pm, &layer([1.0, 0.0], 45.0)));
        let pixels = pm.data().as_chunks::<4>().0;
        assert_eq!(pixels[30], pixels[50]);
        assert_eq!(pixels[30], [64; 4]);
        assert_eq!(pixels[29], [4; 4]);
        assert_eq!(pixels[32], [0; 4]);
    }
}
