//! CPU equivalent of gpu/quad.rs QUAD_SHADER. Masking and circular progress:
//! osu-framework (MIT), osu.Framework/Resources/Shaders/sh_Masking.h,
//! sh_CircularProgressUtils.h and sh_CircularProgress.fs.

use super::{Rgba as Colour, premultiply};
use crate::gpu::quad::{Mask, Quad, Shape};
use std::f32::consts::{FRAC_PI_2, TAU};

type Point = [f32; 2];

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn shade(q: &Quad, local: Point, screen: Point, tint: Colour, sample: Colour) -> Colour {
    let colour = premultiply(tint);
    let texel = std::array::from_fn(|i| sample[i] * colour[i]);
    match q.shape {
        Shape::Textured => rounded(q, screen, texel, None),
        Shape::MaskBorder => rounded(q, screen, [0.0; 4], Some(tint)),
        Shape::InvertMask => {
            let alpha = rounded(q, screen, [1.0; 4], None)[3];
            texel.map(|c| c * (1.0 - alpha))
        }
        Shape::CircularProgress {
            progress,
            inner_radius,
            rounded_caps,
            texel_size,
        } => {
            let alpha = progress_alpha(
                local,
                progress.abs(),
                inner_radius.clamp(0.0, 1.0),
                rounded_caps,
                texel_size,
            );
            rounded(q, screen, texel, None).map(|c| c * alpha)
        }
        Shape::TriangleBorder {
            thickness,
            texel_size,
        } => {
            let [u, v, right, bottom] = q.uv;
            let uv = [u + (right - u) * local[0], v + (bottom - v) * local[1]];
            let alpha = triangle_alpha(uv, thickness, texel_size);
            rounded(q, screen, texel, None).map(|c| c * alpha)
        }
        Shape::Flashlight {
            centre,
            size,
            smoothness,
        } => {
            let axis = |i: usize| {
                let width = (size[i] * (smoothness - 1.0)).max(1e-6);
                smooth(((local[i] - centre[i]).abs() - size[i]) / width)
            };
            let alpha = (axis(0).powi(2) + axis(1).powi(2)).sqrt().min(1.0);
            colour.map(|c| c * alpha)
        }
        Shape::ArgonBar { .. } => ArgonPath::new(q).unwrap().shade(local, tint),
    }
}

fn rounded_distance(mask: &Mask, x: f32, y: f32, radius: f32) -> f32 {
    let [left, top, right, bottom] = mask.rect;
    let dx = (x - right).max(left - x) + radius;
    let dy = (y - bottom).max(top - y) + radius;
    if dx <= 0.0 || dy <= 0.0 {
        return dx.max(dy);
    }
    let exponent = mask.corner_exponent;
    if exponent == 2.0 {
        return (dx * dx + dy * dy).sqrt();
    }
    (dx.powf(exponent) + dy.powf(exponent)).powf(1.0 / exponent)
}

fn rounded(q: &Quad, [sx, sy]: Point, colour: Colour, border: Option<Colour>) -> Colour {
    let Some(mask) = &q.mask else { return colour };
    let (x, y) = mask.to_mask.apply(sx, sy);
    let radius = mask.corner_radius;
    let blend = mask.blend_range;
    let distance = rounded_distance(mask, x, y, radius);
    let mut alpha = 1.0;
    if let Some(inner) = mask.hollow_corner_radius {
        let [ox, oy] = mask.edge_offset;
        let inside = if inner == radius && ox == 0.0 && oy == 0.0 {
            distance
        } else {
            rounded_distance(mask, x + ox, y + oy, inner)
        };
        let fade = (inner - blend - inside) / mask.vertex_blend_range;
        if fade > 1.0 {
            return [0.0; 4];
        }
        alpha = (1.0 - fade).min(1.0).powf(1.0 / mask.alpha_exponent);
    }
    let correction = if radius <= 0.0 {
        blend
    } else {
        (blend - radius).max(0.0)
    };
    let start = (radius + correction) / blend;
    let dist = distance / blend;
    alpha *= (start - dist).min(1.0);
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    alpha = match mask.alpha_exponent {
        1.0 => alpha,
        2.0 => alpha * alpha,
        exponent => alpha.powf(exponent),
    };
    let weight = 1.0 + start - mask.border_thickness / blend - dist;
    if weight >= 1.0 {
        return colour.map(|c| c * alpha);
    }
    let border = premultiply(border.unwrap_or(mask.border_colour));
    if weight <= 0.0 {
        return border.map(|c| c * alpha);
    }
    let b = border.map(|c| c * (1.0 - weight));
    std::array::from_fn(|i| b[i] + colour[i] * alpha * (1.0 - b[3]))
}

fn distance(a: Point, b: Point) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn distance_to_line(a: Point, b: Point, p: Point) -> f32 {
    let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    let length_squared = dx * dx + dy * dy;
    if length_squared < 1e-6 {
        return distance(a, p);
    }
    let dot = (p[0] - a[0]) * dx + (p[1] - a[1]) * dy;
    let t = dot.clamp(0.0, length_squared) / length_squared;
    distance([a[0] + dx * t, a[1] + dy * t], p)
}

fn progress_alpha(p: Point, progress: f32, inner: f32, caps: bool, texel: f32) -> f32 {
    let sub_aa = (inner / (2.0 * texel)).clamp(0.1, 1.0);
    let radius = inner.max(2.0 * texel) * 0.25;
    let half = texel * 0.5;
    let mid = 0.5 - radius - half;
    let sweep = TAU * progress;
    let angle = (0.5 - p[1]).atan2(0.5 - p[0]) - FRAC_PI_2;
    let angle = if angle < 0.0 { angle + TAU } else { angle };
    let d = if progress >= 1.0 || angle < sweep {
        (distance(p, [0.5; 2]) - mid).abs() - radius + half
    } else {
        let (sin, cos) = (sweep - FRAC_PI_2).sin_cos();
        let end = |r: f32| [0.5 + cos * r, 0.5 + sin * r];
        if caps {
            distance(p, [0.5, radius + half]).min(distance(p, end(mid))) + half - radius
        } else {
            let idle = distance_to_line([0.5, texel], [0.5, 2.0 * radius], p);
            idle.min(distance_to_line(
                end(0.5 - texel),
                end(0.5 - 2.0 * radius),
                p,
            ))
        }
    };
    smooth((texel - d) / texel) * sub_aa
}

fn triangle_alpha([u, v]: Point, thickness: f32, texel: f32) -> f32 {
    const H: f32 = 0.866;
    // The two sloping sides have mirrored unit normals.
    let y = v * H;
    let side = (0.5 * y - H * (u - 0.5).abs()) / (H * H + 0.25).sqrt();
    let inside = side.min(H - y);
    (inside.min(thickness - inside) / texel + 0.5).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Default)]
struct Segment {
    origin: Point,
    direction: Point,
    start: f32,
    end: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArgonColumn {
    Empty,
    Straight,
    Detail,
}

// Clip the path by arc length once per quad, including both rounded ends.
pub(super) struct ArgonPath {
    segments: [Segment; 10],
    count: usize,
    straight_until: f32,
    reach: f32,
    extent: Point,
    padding: f32,
    inner: f32,
    antialias: f32,
    glow_width: f32,
    glow: Colour,
}

impl ArgonPath {
    pub(super) fn new(q: &Quad) -> Option<Self> {
        let Shape::ArgonBar {
            size,
            range,
            radius,
            padding,
            inner_radius,
            antialias,
            glow,
        } = q.shape
        else {
            return None;
        };
        let first = size.map(|v| (v * 0.5).min(10.0));
        let tip = size.map(|v| (v * 0.5).max(v - 10.0));
        let left = first[0].max(tip[0] - 70.0);
        let right = first[0].max(tip[0] - 40.0);
        let mut points = [first; 11];
        for (i, p) in points[1..10].iter_mut().enumerate() {
            let t = i as f32 / 8.0;
            *p = [
                left + (right - left) * t,
                first[1] + (tip[1] - first[1]) * smooth(t),
            ];
        }
        points[10] = tip;
        let lengths: [f32; 10] = std::array::from_fn(|i| distance(points[i], points[i + 1]));
        let total: f32 = lengths.iter().sum();
        let [a, b] = range.map(|v| v.clamp(0.0, 1.0) * total);
        let mut segments = [Segment::default(); 10];
        let mut count = 0;
        let mut offset = 0.0;
        for (i, length) in lengths.into_iter().enumerate() {
            if length > 1e-5 && b >= offset && a <= offset + length {
                segments[count] = Segment {
                    origin: points[i],
                    direction: std::array::from_fn(|j| (points[i + 1][j] - points[i][j]) / length),
                    start: (a - offset).clamp(0.0, length),
                    end: (b - offset).clamp(0.0, length),
                };
                count += 1;
            }
            offset += length;
        }
        let reach = radius.max(inner_radius + antialias.max(0.001));
        Some(Self {
            segments,
            count,
            straight_until: left - reach,
            reach,
            extent: size.map(|s| s + 2.0 * padding),
            padding,
            inner: inner_radius,
            antialias,
            glow_width: radius.max(inner_radius + 0.001) - inner_radius,
            glow: premultiply(glow),
        })
    }

    pub(super) fn column(&self, u: f32) -> ArgonColumn {
        let x = u * self.extent[0] - self.padding;
        // Left of the bend's glow, only the long horizontal stroke can contribute.
        if x < self.straight_until {
            let s = &self.segments[0];
            let dx = x - s.origin[0];
            if dx < s.start - self.reach || dx > s.end + self.reach {
                return ArgonColumn::Empty;
            }
            if dx >= s.start && dx <= s.end && s.direction == [1.0, 0.0] {
                return ArgonColumn::Straight;
            }
        }
        ArgonColumn::Detail
    }

    pub(super) fn shade(&self, local: Point, tint: Colour) -> Colour {
        let x = local[0] * self.extent[0] - self.padding;
        let y = local[1] * self.extent[1] - self.padding;
        match self.column(local[0]) {
            ArgonColumn::Empty => return [0.0; 4],
            ArgonColumn::Straight => {
                return self.colour((y - self.segments[0].origin[1]).abs(), tint);
            }
            ArgonColumn::Detail => {}
        }
        let mut nearest = 1e10_f32;
        for s in &self.segments[..self.count] {
            let [dx, dy] = [x - s.origin[0], y - s.origin[1]];
            let [u, v] = s.direction;
            let t = (dx * u + dy * v).max(s.start).min(s.end);
            nearest = nearest.min((dx - t * u).powi(2) + (dy - t * v).powi(2));
        }
        self.colour(nearest.sqrt(), tint)
    }

    fn colour(&self, d: f32, tint: Colour) -> Colour {
        let aa = self.antialias;
        let core = 1.0 - smooth((d - (self.inner - aa)) / (2.0 * aa));
        let glow = 1.0 - smooth((d - self.inner) / self.glow_width);
        let base = premultiply(tint);
        std::array::from_fn(|i| base[i] * core + self.glow[i] * glow * (1.0 - core))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::quad::{Affine, Container};

    fn alpha(q: &Quad, p: Point) -> f32 {
        shade(q, p, p, [1.0; 4], [1.0; 4])[3]
    }

    #[test]
    fn mask_uses_screen_space_and_handles_hollow_edges() {
        let mut q = Quad::new(0, Affine::IDENTITY);
        let tint = [1.0, 0.5, 0.25, 0.5];
        let sample = [0.5, 0.5, 0.0, 0.5];
        let mut rect = Container::new([0.0, 0.0, 20.0, 20.0], Affine::rect(30.0, 0.0, 1.0, 1.0));
        rect.corner_radius = 4.0;
        q.mask = Some(rect.mask());
        assert_eq!(
            shade(&q, [0.5; 2], [40.0, 10.0], tint, sample),
            [0.25, 0.125, 0.0, 0.25]
        );
        assert_eq!(alpha(&q, [30.0, 0.0]), 0.0);
        assert_eq!(alpha(&q, [30.25, 10.0]), 0.25);
        q.shape = Shape::InvertMask;
        assert_eq!(alpha(&q, [30.25, 10.0]), 0.75);
        q.shape = Shape::Textured;
        q.mask = Some(Mask {
            hollow_corner_radius: Some(4.0),
            vertex_blend_range: 1.0,
            edge_offset: [1.0, 0.0],
            alpha_exponent: 2.0,
            ..rect.mask()
        });
        assert_eq!(alpha(&q, [40.0, 10.0]), 0.0);
        assert!((alpha(&q, [30.5, 10.0]) - 0.125).abs() < 1e-6);
    }

    #[test]
    fn border_tint_replaces_the_mask_colour_only_for_border_quads() {
        let mut q = Quad::new(0, Affine::IDENTITY);
        let mut rect = Container::new([0.0, 0.0, 20.0, 20.0], Affine::IDENTITY);
        rect.border_colour = [1.0, 0.0, 0.0, 1.0];
        rect.border_thickness = 3.0;
        q.mask = Some(rect.mask());
        let edge = |q: &Quad| shade(q, [0.0; 2], [0.5, 10.0], [0.0, 1.0, 0.0, 0.5], [0.0; 4]);
        assert_eq!(edge(&q), rect.border_colour);
        q.shape = Shape::MaskBorder;
        assert_eq!(edge(&q), [0.0, 0.5, 0.0, 0.5]);
        assert_eq!(alpha(&q, [10.0; 2]), 0.0);
    }

    #[test]
    fn circular_progress_respects_sweep_width_and_caps() {
        let mut q = Quad::new(0, Affine::IDENTITY);
        let arc = |rounded_caps| Shape::CircularProgress {
            progress: -0.25,
            inner_radius: 0.4,
            rounded_caps,
            texel_size: 0.01,
        };
        q.shape = arc(false);
        assert_eq!(alpha(&q, [0.8, 0.2]), 1.0);
        assert_eq!(alpha(&q, [0.55, 0.45]), 0.0);
        assert_eq!(alpha(&q, [0.9, 0.55]), 0.0);
        q.shape = arc(true);
        assert_eq!(alpha(&q, [0.9, 0.55]), 1.0);
    }

    #[test]
    fn triangle_uses_uv_and_flashlight_uses_local_coordinates() {
        let mut q = Quad::new(0, Affine::IDENTITY);
        q.shape = Shape::TriangleBorder {
            thickness: 0.1,
            texel_size: 0.01,
        };
        assert_eq!(alpha(&q, [0.2, 0.95]), 1.0);
        q.uv = [0.0, 1.0, 1.0, 0.0];
        assert_eq!(alpha(&q, [0.2, 0.95]), 0.0);
        q.shape = Shape::Flashlight {
            centre: [0.5, 0.25],
            size: [0.125; 2],
            smoothness: 2.0,
        };
        assert_eq!(alpha(&q, [0.5, 0.25]), 0.0);
        assert_eq!(alpha(&q, [0.5, 0.4375]), 0.5);
        assert_eq!(alpha(&q, [1.0, 1.0]), 1.0);
    }

    #[test]
    fn argon_clips_the_stroke_and_blends_premultiplied_glow() {
        let mut q = Quad::new(0, Affine::IDENTITY);
        q.shape = Shape::ArgonBar {
            size: [200.0, 20.0],
            range: [0.0, 0.5],
            radius: 6.0,
            padding: 0.0,
            inner_radius: 2.0,
            antialias: 0.5,
            glow: [0.0, 1.0, 0.0, 0.5],
        };
        let path = ArgonPath::new(&q).unwrap();
        assert_eq!(path.shade([0.5, 0.5], [1.0; 4]), [1.0; 4]);
        assert_eq!(path.shade([0.75, 0.5], [1.0; 4]), [0.0; 4]);
        assert_eq!(path.shade([0.25, 0.7], [1.0; 4]), [0.0, 0.25, 0.0, 0.25]);
    }

    #[test]
    fn argon_straight_section_matches_full_segment_scan() {
        let mut q = Quad::new(0, Affine::IDENTITY);
        for range in [[0.0, 1.0], [0.2, 0.5], [0.4, 0.4], [0.96, 1.0]] {
            q.shape = Shape::ArgonBar {
                size: [300.0, 50.0],
                range,
                radius: 40.0,
                padding: 30.0,
                inner_radius: 4.0,
                antialias: 0.65,
                glow: [0.1, 0.3, 0.7, 0.5],
            };
            let path = ArgonPath::new(&q).unwrap();
            let mut reference = ArgonPath::new(&q).unwrap();
            reference.straight_until = f32::NEG_INFINITY;
            for y in 0..110 {
                for x in 0..360 {
                    let p = [(x as f32 + 0.5) / 360.0, (y as f32 + 0.5) / 110.0];
                    assert_eq!(
                        path.shade(p, [1.0; 4]),
                        reference.shade(p, [1.0; 4]),
                        "{range:?} {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn argon_spans_match_individual_fragments_with_clipping_and_flips() {
        use super::super::{Surface, Textures, blend, paint};
        use crate::gpu::{SLOT_WHITE, SpriteBlend};
        use tiny_skia::Pixmap;

        let mut q = Quad::new(SLOT_WHITE, Affine::IDENTITY).colour([0.15, 0.8, 0.6, 0.7]);
        for (range, padding) in [
            ([0.0, 1.0], 0.0),
            ([0.61, 0.74], 30.0),
            ([0.97, 0.97], 30.0),
        ] {
            q.shape = Shape::ArgonBar {
                size: [1200.0, 50.0],
                range,
                radius: 10.0 + padding,
                padding,
                inner_radius: 4.0,
                antialias: 0.72,
                glow: [0.1, 0.3, 0.7, 0.5],
            };
            q.blend = if padding == 0.0 {
                SpriteBlend::Normal
            } else {
                SpriteBlend::Additive
            };
            let mut reference = ArgonPath::new(&q).unwrap();
            reference.straight_until = f32::NEG_INFINITY;
            for flip in [false, true] {
                let (x, width) = if flip {
                    (1930.25, -1941.5)
                } else {
                    (-11.25, 1941.5)
                };
                q.xform = Affine::rect(x, -3.0, width, 1089.5);
                let mut frame = Pixmap::new(379, 61).unwrap();
                frame.fill(tiny_skia::Color::from_rgba8(99, 161, 201, 255));
                let mut expected = frame.clone();
                let mut dest = Surface::full(&mut frame);
                dest.clip = [3, 2, 374, 60];
                paint(&mut dest, &Textures::new(), &q);
                let scale = Affine::rect(0.0, 0.0, 379.0 / 1920.0, 61.0 / 1080.0);
                let inverse = scale.compose(&q.xform).inverse();
                let mut target = Surface::full(&mut expected);
                for y in 2..60 {
                    for (x, pixel) in (3..374).zip(target.row(y, 3, 374)) {
                        let (u, v) = inverse.apply(x as f32 + 0.5, y as f32 + 0.5);
                        blend(pixel, reference.shade([u, v], q.colours[0]), q.blend);
                    }
                }
                assert!(frame.data() == expected.data(), "{range:?} flip={flip}");
            }
        }
    }
}
