//! Only the gameplay stage is partitioned. Background and HUD stay on the
//! frame owner, before and after the disjoint strips respectively.

use super::{Affine, BLUR_SLOT, BlurLayer, GpuSkin, Pixmap, Quad, SLOT_WHITE, Shape, Surface};
use super::{bounds, intersects, packet, paint, textures};
use std::ops::Range;

type Tile = [usize; 4]; // left, top, width, height
const MAX_PARTS: usize = 4;
const MIN_WORK: i64 = 180_000;
// Leave roughly 400 KiB in a 2 MiB packet for commands and texture crops.
const TARGET_PIXELS: usize = 2 * 1024 * 1024 / 5;

pub(crate) struct Plan {
    stage: Range<usize>,
    parts: Vec<Tile>,
    workers: usize,
    drawn: u8,
}

impl Plan {
    pub(crate) fn new(
        canvas: [usize; 2],
        skin: &GpuSkin,
        quads: &[Quad],
        layers: &[BlurLayer],
        stage: Range<usize>,
        limit: usize,
    ) -> Option<Self> {
        if limit < 2 || stage.is_empty() || canvas.iter().any(|&v| v == 0 || v > 8192) {
            return None;
        }
        let commands = quads.get(stage.clone())?;
        // Temporary layer textures do not outlive the background pass.
        if !layers.is_empty()
            && !(layers.len() == 1
                && layers[0].slot == BLUR_SLOT
                && stage.start == 1
                && quads[0].tex == BLUR_SLOT)
        {
            return None;
        }
        let (parts, workers) = partition(canvas, commands, limit.min(MAX_PARTS))?;
        let images = textures(skin);
        // Avoid starting workers when a large legacy sprite makes every
        // candidate packet fail. Final aggregate limits belong to packet::pack.
        let mut blocked = [false; MAX_PARTS];
        for (index, q) in quads.iter().enumerate().skip(stage.start) {
            if q.tex == SLOT_WHITE {
                continue;
            }
            let image = images.get(&q.tex)?;
            if index < stage.end && packet::oversized(image, q) {
                for (i, &tile) in parts[..workers].iter().enumerate() {
                    blocked[i] |= intersects(q, canvas, tile);
                }
            }
        }
        if blocked[..workers].iter().all(|&v| v) {
            return None;
        }
        Some(Self {
            stage,
            parts,
            workers,
            drawn: 0,
        })
    }

    pub(crate) fn worker_rects(&self) -> Vec<u32> {
        self.parts[..self.workers]
            .iter()
            .flatten()
            .map(|&v| v as u32)
            .collect()
    }

    pub(crate) fn pack(&self, i: usize, frame: &Pixmap, skin: &GpuSkin, quads: &[Quad]) -> Vec<u8> {
        if i >= self.workers || self.drawn & (1 << i) != 0 {
            return Vec::new();
        }
        packet::pack(
            frame,
            &textures(skin),
            &quads[self.stage.clone()],
            self.parts[i],
        )
    }

    pub(crate) fn draw(&mut self, i: usize, frame: &mut Pixmap, skin: &GpuSkin, quads: &[Quad]) {
        if i > self.workers || self.drawn & (1 << i) != 0 {
            return;
        }
        self.drawn |= 1 << i;
        let mut dest = Surface::full(frame);
        let textures = textures(skin);
        let end = if i == self.workers {
            self.parts.len()
        } else {
            i + 1
        };
        for &[x, y, w, h] in &self.parts[i..end] {
            dest.clip = [x, y, x + w, y + h];
            for q in &quads[self.stage.clone()] {
                paint(&mut dest, &textures, q);
            }
        }
    }

    pub(crate) fn finish(self, frame: &mut Pixmap, skin: &GpuSkin, quads: &[Quad]) {
        let textures = textures(skin);
        let mut dest = Surface::full(frame);
        for q in &quads[self.stage.end..] {
            paint(&mut dest, &textures, q);
        }
    }
}

/// Accumulate cost by column with a difference array. Weight each quad by
/// visible height, discounting plain fills, then cut at equal cumulative cost.
fn partition([w, h]: [usize; 2], stage: &[Quad], limit: usize) -> Option<(Vec<Tile>, usize)> {
    let [sx, sy] = super::frame_scale([w, h]);
    let scale = Affine::rect(0.0, 0.0, sx, sy);
    let mut delta = vec![0i64; w + 1];
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    let mut total = 0i64;
    for q in stage {
        let Some([l, t, r, b]) = bounds(scale.compose(&q.xform), w, h) else {
            continue;
        };
        let mut cost = (b - t) as i64;
        if q.tex == SLOT_WHITE
            && q.mask.is_none()
            && q.shape == Shape::Textured
            && q.colours == [q.colours[0]; 4]
        {
            cost = (cost + 7) / 8;
        }
        total += cost * (r - l) as i64;
        delta[l] += cost;
        delta[r] -= cost;
        left = left.min(l);
        top = top.min(t);
        right = right.max(r);
        bottom = bottom.max(b);
    }
    let count = limit.min((total / MIN_WORK) as usize);
    if count < 2 || right - left < count {
        return None;
    }
    let cut = |first: i64| {
        let mut parts = Vec::with_capacity(count + 1);
        let (mut start, mut weight, mut sum) = (left, 0, 0);
        for (x, &change) in delta.iter().enumerate().take(right).skip(left) {
            weight += change;
            sum += weight;
            let target = total * (first + 2 * parts.len() as i64);
            if sum * 2 * count as i64 >= target || x + 1 == right {
                parts.push([start, top, x + 1 - start, bottom - top]);
                start = x + 1;
            }
        }
        parts
    };
    let mut parts = cut(2);
    if parts.len() != count {
        return None;
    }
    parts.sort_unstable_by_key(|p| p[2]);
    let workers = count - 1;
    // Wide glows leave two sparse outer strips. Shift the cuts by half a
    // share so the owner can draw both ends without transferring either.
    let width_limit = TARGET_PIXELS / (bottom - top);
    if parts[workers - 1][2] > width_limit {
        let mut shifted = cut(1);
        if shifted.len() == count + 1
            && shifted[1..count]
                .iter()
                .all(|p| p[2] < parts[workers - 1][2])
        {
            shifted.rotate_left(1);
            parts = shifted;
        }
    }
    parts[..workers]
        .iter()
        .any(|p| p[2] * p[3] < 512 * 1024)
        .then_some((parts, workers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_packets_do_not_start_workers() {
        let probe = |_: &str| None;
        let mut skin = GpuSkin::build(&crate::skin::load_with(&probe, 4), &probe);
        let mut quad = Quad::new(7, Affine::rect(600.0, 0.0, 720.0, 1080.0));
        let plan = |skin: &GpuSkin, q, layers: &[BlurLayer]| {
            Plan::new([1920, 1080], skin, &[q], layers, 0..1, 8)
        };
        assert!(plan(&skin, quad, &[]).is_none());
        let atlas = std::sync::Arc::new(Pixmap::new(1024, 1024).unwrap());
        skin.lazer.active.insert("atlas".into(), (7, atlas));
        assert!(plan(&skin, quad, &[]).is_none());
        quad.uv = [0.15, 0.6, 0.05, 0.55];
        assert_eq!(plan(&skin, quad, &[]).unwrap().worker_rects().len(), 12);
        let effect = BlurLayer {
            rect: [0.0, 0.0, 4.0, 4.0],
            scale: 1.0,
            sigma: [1.0; 2],
            rotation: 0.0,
            clear: [0.0; 4],
            quads: vec![quad],
            slot: 25,
        };
        assert!(plan(&skin, quad, &[effect]).is_none());
    }

    #[test]
    fn wide_glows_leave_both_edges_on_the_owner() {
        let outer = Quad::new(7, Affine::rect(285.0, 0.0, 1350.0, 1080.0));
        let middle = Quad::new(7, Affine::rect(790.0, 0.0, 340.0, 1080.0));
        let scene = [outer, middle, middle];
        for limit in [2, 4] {
            let (mut parts, workers) = partition([1920, 1080], &scene, limit).unwrap();
            assert_eq!(workers, limit - 1);
            assert_eq!(parts.len(), workers + 2);
            assert!(
                parts[..workers]
                    .iter()
                    .all(|p| p[2] * p[3] <= TARGET_PIXELS)
            );
            parts.sort_unstable_by_key(|p| p[0]);
            let mut x = 285;
            for part in parts {
                assert_eq!(part[0], x);
                x += part[2];
            }
            assert_eq!(x, 1635);
        }
    }

    #[test]
    fn strips_cover_only_the_stage_and_balance_hot_columns() {
        let quad = |x, width| Quad::new(7, Affine::rect(x, 40.0, width, 1000.0));
        let full = quad(400.0, 1000.0);
        let dense = quad(400.0, 200.0);
        let (parts, workers) = partition([1920, 1080], &[full, dense, dense, dense], 4).unwrap();
        assert_eq!(workers, 3);
        let mut sorted = parts.clone();
        sorted.sort_unstable_by_key(|p| p[0]);
        assert_eq!(
            sorted,
            [
                [400, 40, 100, 1000],
                [500, 40, 100, 1000],
                [600, 40, 400, 1000],
                [1000, 40, 400, 1000]
            ]
        );
        assert!(partition([1920, 1080], &[dense], 4).is_none());
        assert!(partition([1920, 1080], &[], 4).is_none());
    }
}
