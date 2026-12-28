//! Song-select badges are always drawn at their skin size in 768-high
//! coordinates. Their animations change position and alpha, never zoom.

use super::GpuSkin;

pub(super) fn last_level(skin: &GpuSkin, slot: u32, scale: f32) -> Option<u32> {
    use crate::skin::{ElementKind::{RankingGradeSmall, SelectExtra}, SelectExtra::{SilverS, SilverX}};
    let meta = (0..6).map(|grade| RankingGradeSmall { grade })
        .chain([SelectExtra(SilverX), SelectExtra(SilverS)])
        .filter_map(|kind| skin.meta(&kind))
        .find(|m| m.slot == slot)?;
    let pixels = if meta.is2x { 1536.0 } else { 768.0 };
    // Fitting oversized art to the device limit can only reduce this bound.
    let footprint = pixels / (1080.0 * scale);
    Some(footprint.max(1.0).log2().ceil() as u32)
}

pub(super) struct Crop {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub uv: [f32; 4],
}

// Preserve a full transparent texel of padding at the coarsest sampled
// level, so clamping outside the crop is equivalent to the original.
// An odd reduction uses absolute area weights. Leave that axis untouched.
fn bounds(len: u32, start: u32, end: u32, block: u32) -> (u32, u32) {
    if len % block != 0 {
        return (0, len);
    }
    let low = (start / block).saturating_sub(1) * block;
    let high = ((end.div_ceil(block) + 1) * block).min(len);
    (low, high)
}

pub(super) fn crop(w: u32, h: u32, rgba: &[u8], last: u32) -> Option<Crop> {
    let block = 1 << last;
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    let stride = w as usize * 4;
    for (y, row) in rgba.chunks_exact(stride).enumerate() {
        let alpha = row[3..].iter().step_by(4);
        let Some(x) = alpha.clone().position(|a| *a != 0) else { continue };
        left = left.min(x as u32);
        right = right.max(w - alpha.rev().position(|a| *a != 0).unwrap() as u32);
        top = top.min(y as u32);
        bottom = y as u32 + 1;
    }
    if bottom == 0 { return None; }
    let (x0, x1) = bounds(w, left, right, block);
    let (y0, y1) = bounds(h, top, bottom, block);
    let (width, height) = (x1 - x0, y1 - y0);
    if (width, height) == (w, h) { return None; }
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for row in rgba.chunks_exact(stride).skip(y0 as usize).take(height as usize) {
        pixels.extend_from_slice(&row[x0 as usize * 4..x1 as usize * 4]);
    }
    let u = |x: u32| (x as f32 - x0 as f32) / width as f32;
    let v = |y: u32| (y as f32 - y0 as f32) / height as f32;
    Some(Crop { width, height, pixels, uv: [u(0), v(0), u(w), v(h)] })
}

#[cfg(test)]
mod tests {
    use super::crop;
    use super::super::half_size_rgba;

    #[test]
    fn aligned_badge_mips_preserve_coverage_and_clamp_padding() {
        for height in [32, 31] {
            let (mut w, mut h) = (48usize, height);
            let mut src = vec![0; w * h * 4];
            for (x, y, a) in [(9, 9, 1), (18, 12, 255), (27, 19, 128)] {
                let i = (y * w + x) * 4;
                src[i..i + 4].copy_from_slice(&[a, a / 2, 0, a]);
            }
            let c = crop(w as u32, h as u32, &src, 2).unwrap();
            let (mut x, mut y) = (4, if h == 32 { 4 } else { 0 });
            let (mut cw, mut ch) = (c.width as usize, c.height as usize);
            assert_eq!((cw, ch), (28, if h == 32 { 20 } else { h }));
            assert_eq!(c.uv, [-4.0 / 28.0, -(y as f32) / ch as f32, 44.0 / 28.0, (h - y) as f32 / ch as f32]);
            let mut pixels = c.pixels;
            for level in 0..=2 {
                for row in 0..h {
                    for col in 0..w {
                        let i = (row * w + col) * 4;
                        let u = col.saturating_sub(x).min(cw - 1);
                        let v = row.saturating_sub(y).min(ch - 1);
                        let j = (v * cw + u) * 4;
                        assert_eq!(src[i..i + 4], pixels[j..j + 4], "level {level} at {col},{row}");
                    }
                }
                src = half_size_rgba(&src, w, h);
                pixels = half_size_rgba(&pixels, cw, ch);
                (w, h, cw, ch, x, y) = (w / 2, h / 2, cw / 2, ch / 2, x / 2, y / 2);
            }
        }
    }

    #[test]
    fn empty_or_edge_to_edge_badges_keep_the_original_geometry() {
        let mut rgba = [0; 16 * 16 * 4];
        assert!(crop(16, 16, &rgba, 1).is_none());
        rgba[3] = 1;
        let single = crop(16, 16, &rgba, 1).unwrap();
        assert_eq!((single.width, single.height, single.uv), (4, 4, [0.0, 0.0, 4.0, 4.0]));
        *rgba.last_mut().unwrap() = 1;
        assert!(crop(16, 16, &rgba, 1).is_none());
    }
}
