//! lazer's `TrianglesV2` background (skip button, song-select panels,
//! leaderboard rows), ported from `osu.Game/Graphics/Backgrounds/
//! TrianglesV2.cs` (ppy/osu, MIT): equilateral triangle outlines rising
//! through the drawable, respawning at the bottom.
//!
//! lazer seeds these from an unseeded RNG, so no renderer reproduces its
//! exact triangles; this keeps its distributions and motion, seeded and in
//! closed form so any frame can be rendered directly (seeking, export).
//! The outline itself is drawn by our own `TriangleBorder` quad shape —
//! lazer's border shader ships in osu-resources (CC-BY-NC) and is not
//! ported.
//!
//! The older filled `Triangles` (`osu.Game/Graphics/Backgrounds/
//! Triangles.cs`, used by `DrawableRank`) is [`Triangles`] below.

use super::quad::{Affine, Quad, Shape};

const TRIANGLE_SIZE: f32 = 100.0;
const BASE_VELOCITY: f32 = 50.0;
const EQUILATERAL_RATIO: f32 = 0.866;
/// `ushort.MaxValue / (VERTICES_PER_QUAD + 2)`.
const MAX_TRIANGLES: f32 = 65535.0 / 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrianglesV2 {
    /// Outline thickness relative to the triangle's side (default 0.02).
    pub thickness: f32,
    pub scale_adjust: f32,
    pub spawn_ratio: f32,
    pub velocity: f32,
    /// `ClampAxes` (default both): triangles are cut at the drawable's edges.
    pub clamp_x: bool,
    pub clamp_y: bool,
    pub seed: u64,
}

impl Default for TrianglesV2 {
    fn default() -> Self {
        Self { thickness: 0.02, scale_adjust: 1.0, spawn_ratio: 1.0, velocity: 1.0, clamp_x: true, clamp_y: true, seed: 0 }
    }
}

/// splitmix64: one stream per (seed, slot, generation).
struct Rng(u64);

impl Rng {
    fn new(seed: u64, slot: u64, generation: u64) -> Self {
        Self(seed ^ slot.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ generation.wrapping_mul(0xD1B5_4A32_D192_ED03))
    }

    /// Uniform in [0, 1).
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}

impl TrianglesV2 {
    /// Particle count for a drawable `width` wide (`AimCount`).
    pub fn count(&self, width: f32) -> usize {
        (width * 0.02 * self.spawn_ratio).clamp(1.0, MAX_TRIANGLES) as usize
    }

    /// Triangle height relative to the drawable height.
    fn height_ratio(&self, height: f32) -> f32 {
        TRIANGLE_SIZE * self.scale_adjust * EQUILATERAL_RATIO / height
    }

    /// Top-centre positions (relative to the drawable) `time_ms` after it
    /// appeared. Slot `k` cycles through generations: the first starts at
    /// a random height, later ones at the bottom (`y = 1`); each rises until
    /// its bottom passes the top.
    pub fn positions(&self, size: [f32; 2], time_ms: f64) -> Vec<[f32; 2]> {
        let height_ratio = self.height_ratio(size[1]);
        let elapsed = (time_ms / 1000.0).max(0.0) as f32;
        (0..self.count(size[0]) as u64)
            .map(|slot| {
                let mut start = 0.0f32;
                for generation in 0.. {
                    let mut rng = Rng::new(self.seed, slot, generation);
                    // `CreateTriangle`: speed ~ max(0.5 + 0.16·N(0, 1), 0.1).
                    let (u1, u2) = (1.0 - rng.next(), 1.0 - rng.next());
                    let normal = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).sin();
                    let speed = (0.5 + 0.16 * normal).max(0.1);
                    let y0 = if generation == 0 { -height_ratio + rng.next() * (1.0 + height_ratio) } else { 1.0 };
                    let x = rng.next();
                    // Movement takes `max(0.5, speed)`; positions are relative.
                    let per_second = speed.max(0.5) * self.velocity * BASE_VELOCITY / size[1];
                    let life = (y0 + height_ratio) / per_second;
                    if elapsed < start + life || per_second <= 0.0 {
                        return [x, y0 - per_second * (elapsed - start)];
                    }
                    start += life;
                }
                unreachable!()
            })
            .collect()
    }

    /// The outlines as quads: `size` is the drawable's size, `to_screen`
    /// its local → screen transform, `colours` its corner colours (TL, BL,
    /// TR, BR), interpolated across each triangle as `ColourInfo.Interpolate`.
    pub fn quads(&self, white: u32, size: [f32; 2], to_screen: Affine, colours: [[f32; 4]; 4], time_ms: f64) -> Vec<Quad> {
        if self.thickness == 0.0 {
            return Vec::new();
        }
        let triangle = [TRIANGLE_SIZE * self.scale_adjust, TRIANGLE_SIZE * self.scale_adjust * EQUILATERAL_RATIO];
        let relative = [triangle[0] / size[0], triangle[1] / size[1]];
        // `texelSize = 1.5 / screen height of one triangle`, in side units.
        let (_, screen_y) = to_screen.scale();
        let texel = 1.5 / (triangle[1] * screen_y) * EQUILATERAL_RATIO;
        let bilinear = |x: f32, y: f32| -> [f32; 4] {
            let [tl, bl, tr, br] = colours;
            std::array::from_fn(|i| (1.0 - y) * ((1.0 - x) * tl[i] + x * tr[i]) + y * ((1.0 - x) * bl[i] + x * br[i]))
        };
        self.positions(size, time_ms)
            .into_iter()
            .map(|[px, py]| {
                let (left, top) = (px - relative[0] * 0.5, py);
                let clamp = |on: bool, start: f32, len: f32| {
                    if on { let s = start.clamp(0.0, 1.0); (s, (start + len).clamp(0.0, 1.0) - s) } else { (start, len) }
                };
                let (x, w) = clamp(self.clamp_x, left, relative[0]);
                let (y, h) = clamp(self.clamp_y, top, relative[1]);
                let u0 = (x - left) / relative[0];
                let v0 = (y - top) / relative[1];
                let local = Affine::rect(x * size[0], y * size[1], w * size[0], h * size[1]);
                Quad {
                    uv: [u0, v0, u0 + w / relative[0], v0 + h / relative[1]],
                    colours: [bilinear(x, y), bilinear(x, y + h), bilinear(x + w, y), bilinear(x + w, y + h)],
                    shape: Shape::TriangleBorder { thickness: self.thickness, texel_size: texel },
                    ..Quad::new(white, to_screen.compose(&local))
                }
            })
            .collect()
    }
}

/// lazer's older `Triangles` background (`DrawableRank`'s badge), ported
/// from `osu.Game/Graphics/Backgrounds/Triangles.cs` (ppy/osu, MIT):
/// filled triangles of random size and shade rising through the drawable.
///
/// Like [`TrianglesV2`], lazer draws from an unseeded RNG (`RNG.NextSingle`)
/// and steps positions per update; this keeps the same distributions and
/// motion, seeded and in closed form so any frame can be rendered directly.
/// The fill is our `TriangleBorder` shape at full thickness (lazer draws
/// its osu-resources `TriangleBorder` shader with `Thickness = 1`,
/// `TexelSize = 0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangles {
    pub colour_dark: [f32; 4],
    pub colour_light: [f32; 4],
    pub triangle_scale: f32,
    pub spawn_ratio: f32,
    pub velocity: f32,
    /// `ClampAxes` (default both).
    pub clamp_x: bool,
    pub clamp_y: bool,
    /// `HideAlphaDiscrepancies` (default on): each triangle's alpha is the
    /// cube of the drawable's draw alpha, on top of that alpha itself.
    pub hide_alpha_discrepancies: bool,
    pub seed: u64,
}

impl Default for Triangles {
    fn default() -> Self {
        Self {
            colour_dark: [0.0, 0.0, 0.0, 1.0],
            colour_light: [1.0; 4],
            triangle_scale: 1.0,
            spawn_ratio: 1.0,
            velocity: 1.0,
            clamp_x: true,
            clamp_y: true,
            hide_alpha_discrepancies: true,
            seed: 0,
        }
    }
}

/// A `TriangleParticle` at a time: top vertex position (relative), scale
/// and colour shade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub position: [f32; 2],
    pub scale: f32,
    pub shade: f32,
}

impl Triangles {
    /// `AimCount` (`Reset`), truncated as lazer's `(int)` cast.
    pub fn count(&self, size: [f32; 2]) -> usize {
        let s = self.triangle_scale;
        (size[0] * size[1] * 0.002 / (s * s) * self.spawn_ratio).min(MAX_TRIANGLES).max(0.0) as usize
    }

    /// The particles `time_ms` after `LoadComplete` (`Reset`), largest
    /// first (`TriangleParticle.CompareTo` sorts by descending scale).
    /// A respawned particle keeps its scale and shade (`Update` only resets
    /// the position: `getRandomPosition(false, particle.Scale)`).
    pub fn particles(&self, size: [f32; 2], time_ms: f64) -> Vec<Particle> {
        let elapsed = (time_ms / 1000.0).max(0.0) as f32;
        let mut out: Vec<Particle> = (0..self.count(size) as u64)
            .map(|slot| {
                let mut rng = Rng::new(self.seed, slot, 0);
                // `CreateTriangle`: scale ~ max(TriangleScale · N(0.5, 0.16²), 0.1).
                let (u1, u2) = (1.0 - rng.next(), 1.0 - rng.next());
                let normal = (-2.0 * f64::from(u1).ln()).sqrt() * (2.0 * std::f64::consts::PI * f64::from(u2)).sin();
                let scale = (self.triangle_scale * (0.5 + 0.16 * normal as f32)).max(0.1);
                let height_ratio = TRIANGLE_SIZE * scale * EQUILATERAL_RATIO / size[1];
                // `getRandomPosition(true, …)`: y first, then x; then the shade.
                let y_first = -height_ratio + rng.next() * (1.0 + height_ratio);
                let x_first = rng.next();
                let shade = rng.next();
                // `Update`: moved = −Δs · Velocity · base / (DrawHeight · TriangleScale),
                // scaled by max(0.5, Scale); respawn once the bottom passes 0.
                let per_second = scale.max(0.5) * self.velocity * BASE_VELOCITY / (size[1] * self.triangle_scale);
                let mut start = 0.0f32;
                let (mut x, mut y0) = (x_first, y_first);
                for generation in 1.. {
                    let life = (y0 + height_ratio) / per_second;
                    if per_second <= 0.0 || elapsed < start + life {
                        break;
                    }
                    start += life;
                    let mut rng = Rng::new(self.seed, slot, generation);
                    (x, y0) = (rng.next(), 1.0);
                }
                Particle { position: [x, y0 - per_second * (elapsed - start)], scale, shade }
            })
            .collect();
        out.sort_by(|a, b| b.scale.total_cmp(&a.scale));
        out
    }

    /// The triangles as quads: `size` is the drawable's size, `to_screen`
    /// its local → screen transform, `draw_alpha` its draw alpha (for
    /// `HideAlphaDiscrepancies`; the caller still applies the alpha itself).
    pub fn quads(&self, white: u32, size: [f32; 2], to_screen: Affine, draw_alpha: f32, time_ms: f64) -> Vec<Quad> {
        let alpha = if self.hide_alpha_discrepancies { draw_alpha.powi(3) } else { 1.0 };
        self.particles(size, time_ms)
            .into_iter()
            .map(|p| {
                let relative = [TRIANGLE_SIZE * p.scale / size[0], TRIANGLE_SIZE * EQUILATERAL_RATIO * p.scale / size[1]];
                let (left, top) = (p.position[0] - relative[0] * 0.5, p.position[1]);
                let clamp = |on: bool, start: f32, len: f32| {
                    if on { let s = start.clamp(0.0, 1.0); (s, (start + len).clamp(0.0, 1.0) - s) } else { (start, len) }
                };
                let (x, w) = clamp(self.clamp_x, left, relative[0]);
                let (y, h) = clamp(self.clamp_y, top, relative[1]);
                let u0 = (x - left) / relative[0];
                let v0 = (y - top) / relative[1];
                // `CreateTriangleShade`: a gamma-correct mix; `Update` then
                // overwrites the alpha.
                let mut colour = crate::framework::transforms::mix(self.colour_dark, self.colour_light, p.shade);
                colour[3] = alpha;
                let local = Affine::rect(x * size[0], y * size[1], w * size[0], h * size[1]);
                Quad {
                    uv: [u0, v0, u0 + w / relative[0], v0 + h / relative[1]],
                    // Filled: full thickness; `TexelSize = 0` (a hard edge).
                    shape: Shape::TriangleBorder { thickness: 1.0, texel_size: 1e-6 },
                    ..Quad::new(white, to_screen.compose(&local)).colour(colour)
                }
            })
            .filter(|q| q.uv[2] > q.uv[0] && q.uv[3] > q.uv[1])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_triangles_follow_lazer() {
        // `DrawableRank`: 64 × 32 → (int)(64 · 32 · 0.002) = 4 triangles.
        let t = Triangles { velocity: 0.25, ..Default::default() };
        assert_eq!(t.count([64.0, 32.0]), 4);
        let start = t.particles([64.0, 32.0], 0.0);
        assert_eq!(start.len(), 4);
        assert!(start.windows(2).all(|w| w[0].scale >= w[1].scale));
        assert_eq!(start, t.particles([64.0, 32.0], 0.0));
        // Scale and shade survive respawns; positions stay in range.
        for ms in [100.0, 5_000.0, 60_000.0] {
            let later = t.particles([64.0, 32.0], ms);
            for (a, b) in start.iter().zip(&later) {
                assert_eq!((a.scale, a.shade), (b.scale, b.shade));
                let h = TRIANGLE_SIZE * b.scale * EQUILATERAL_RATIO / 32.0;
                assert!(b.position[1] >= -h - 1e-4 && b.position[1] <= 1.0 + 1e-6, "{b:?}");
            }
        }
        // 100 ms rises max(0.5, s) · 0.25 · 50 / 32 · 0.1 of the height.
        let later = t.particles([64.0, 32.0], 100.0);
        for (a, b) in start.iter().zip(&later) {
            let rise = a.scale.max(0.5) * 0.25 * 50.0 / 32.0 * 0.1;
            assert!((a.position[1] - b.position[1] - rise).abs() < 1e-4 || b.position[1] > a.position[1]);
        }
        // HideAlphaDiscrepancies cubes the draw alpha.
        let q = t.quads(0, [64.0, 32.0], Affine::IDENTITY, 0.5, 0.0);
        assert!(!q.is_empty());
        assert!(q.iter().all(|q| (q.colours[0][3] - 0.125).abs() < 1e-6));
    }

    #[test]
    fn counts_and_motion_follow_lazer() {
        let t = TrianglesV2::default();
        assert_eq!(t.count(500.0), 10);
        assert_eq!(t.count(10.0), 1);
        let size = [500.0, 200.0];
        let start = t.positions(size, 0.0);
        assert_eq!(start.len(), 10);
        // Deterministic for a seed.
        assert_eq!(start, t.positions(size, 0.0));
        // 100 ms later every triangle has risen at least 0.0125 of the height
        // (50 px/s · max(0.5, speed) / 200 px), or respawned at the bottom.
        for (a, b) in start.iter().zip(t.positions(size, 100.0)) {
            assert!(a[1] - b[1] >= 0.0125 - 1e-6 || b[1] > a[1], "{a:?} → {b:?}");
        }
        // Over a minute the slots cycle and respawns enter from the bottom.
        let later = t.positions(size, 60_000.0);
        let h = t.height_ratio(size[1]);
        assert!(later.iter().all(|p| p[1] >= -h && p[1] <= 1.0));
    }

    #[test]
    fn clipped_triangles_keep_their_shape_coordinates() {
        let t = TrianglesV2 { seed: 7, ..Default::default() };
        let quads = t.quads(0, [400.0, 100.0], Affine::IDENTITY, [[1.0; 4]; 4], 0.0);
        for q in &quads {
            let (x0, y0) = q.xform.apply(0.0, 0.0);
            let (x1, y1) = q.xform.apply(1.0, 1.0);
            assert!(x0 >= -1e-3 && y0 >= -1e-3 && x1 <= 400.001 && y1 <= 100.001);
            assert!(q.uv[0] >= -1e-6 && q.uv[2] <= 1.0 + 1e-6 && q.uv[0] <= q.uv[2]);
        }
    }
}
