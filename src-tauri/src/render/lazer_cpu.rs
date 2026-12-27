//! CPU preview of the lazer quad stream from gpu/quad.rs and gpu/pipeline.rs.

mod blur;
mod packet;
#[cfg(test)]
pub(crate) use packet::render_lazer_tile;
mod shader;
mod simd;
pub(crate) mod tiles;

use crate::gpu::{
    GpuSkin, SLOT_WHITE, SpriteBlend,
    quad::{Affine, BlurLayer, Mask, Quad, Shape},
};
use crate::lazer_play::background::BLUR_SLOT;
use std::{borrow::Cow, collections::HashMap};
use tiny_skia::{Color, IntSize, Pixmap};

type Textures<'a> = HashMap<u32, Cow<'a, Pixmap>>;

pub(super) struct BackgroundKey {
    revision: u64,
    quad: Quad,
    layer: Option<BlurLayer>,
}

/// Only the leading, screen-filling beatmap image can replace the black
/// clear. Its blur pass must have no other consumers.
fn background<'a>(
    textures: &Textures<'_>,
    quads: &'a [Quad],
    layers: &'a [BlurLayer],
    width: f32,
) -> Option<(&'a Quad, Option<&'a BlurLayer>)> {
    let (q, rest) = quads.split_first()?;
    let t = q.xform;
    if q.shape != Shape::Textured
        || q.mask.is_some()
        || q.blend != SpriteBlend::Normal
        || q.colours != [q.colours[0]; 4]
        || q.colours[0][3] != 1.0
        || t.b != 0.0
        || t.c != 0.0
        || !(t.a * t.d).is_finite()
        || !(t.tx <= 0.0 && t.ty <= 0.0 && t.tx + t.a >= width && t.ty + t.d >= 1080.0)
        || rest.iter().any(|other| other.tex == q.tex)
    {
        return None;
    }
    let (layer, image, others) = if q.tex == BLUR_SLOT {
        let (first, others) = layers.split_first()?;
        let [child] = first.quads.as_slice() else {
            return None;
        };
        if first.slot != BLUR_SLOT || child.tex == BLUR_SLOT {
            return None;
        }
        (Some(first), child.tex, others)
    } else {
        (None, q.tex, layers)
    };
    if !textures.contains_key(&image)
        || others
            .iter()
            .any(|l| l.slot == q.tex || l.quads.iter().any(|child| child.tex == q.tex))
    {
        return None;
    }
    Some((q, layer))
}

fn textures(skin: &GpuSkin) -> Textures<'_> {
    skin.lazer
        .active
        .values()
        .map(|(slot, pm)| (*slot, Cow::Borrowed(pm.as_ref())))
        .collect()
}

pub(super) fn draw(
    frame: &mut Pixmap,
    skin: &GpuSkin,
    quads: &[Quad],
    layers: &[BlurLayer],
    cached: &mut Option<Pixmap>,
    key: &mut Option<BackgroundKey>,
) {
    let mut textures = textures(skin);

    let revision = skin.lazer.revision;
    let width = super::AspectRatio::from_size(frame.width(), frame.height()).unwrap_or_default().width();
    let bg = background(&textures, quads, layers, width as f32);
    let hit = match (&*cached, &*key, bg) {
        (Some(pm), Some(old), Some((quad, layer)))
            if pm.width() == frame.width()
                && pm.height() == frame.height()
                && old.revision == revision
                && old.quad == *quad
                && old.layer.as_ref() == layer =>
        {
            frame.data_mut().copy_from_slice(pm.data());
            true
        }
        _ => {
            frame.fill(Color::BLACK);
            false
        }
    };

    // A later layer may reference an earlier one. Bound all live targets
    // together, including malformed dimensions supplied by a skin.
    let mut remaining = 64 * 1024 * 1024;
    let mut complete = true;
    for layer in layers {
        if hit && matches!(bg, Some((_, Some(_)))) && layer.slot == BLUR_SLOT {
            let (w, h) = layer.size();
            remaining -= w as usize * h as usize * 4;
            continue;
        }
        let Some(mut target) = layer_target(layer, &mut remaining) else {
            complete = false;
            continue;
        };
        let map = layer.projection();
        // BlurLayer::projection uses a fixed intermediate viewport.
        let mut surface = Surface::full(&mut target);
        surface.scale = [surface.canvas[0] as f32 / 1920.0, surface.canvas[1] as f32 / 1080.0];
        for q in &layer.quads {
            paint(&mut surface, &textures, &q.reproject(map));
        }
        complete &= blur::apply(&mut target, layer);
        textures.insert(layer.slot, Cow::Owned(target));
    }

    let mut skip = hit;
    if !hit {
        if let Some((quad, layer)) = bg.filter(|_| complete) {
            paint(&mut Surface::full(frame), &textures, quad);
            skip = true;
            if cached
                .as_ref()
                .is_none_or(|pm| pm.width() != frame.width() || pm.height() != frame.height())
            {
                *cached = None;
                *cached = blank(frame.width(), frame.height(), frame.data().len());
            }
            *key = cached.as_mut().map(|pm| {
                pm.data_mut().copy_from_slice(frame.data());
                BackgroundKey {
                    revision,
                    quad: *quad,
                    layer: layer.cloned(),
                }
            });
        } else if key.take().is_some() {
            *cached = None;
        }
    }
    for q in &quads[usize::from(skip)..] {
        paint(&mut Surface::full(frame), &textures, q);
    }
}

fn blank(width: u32, height: u32, len: usize) -> Option<Pixmap> {
    let mut data = Vec::new();
    data.try_reserve_exact(len).ok()?;
    data.resize(len, 0);
    Pixmap::from_vec(data, IntSize::from_wh(width, height)?)
}

fn layer_target(layer: &BlurLayer, remaining: &mut usize) -> Option<Pixmap> {
    let [_, _, w, h] = layer.rect;
    if !layer.rect.iter().all(|n| n.is_finite())
        || !layer.rotation.is_finite()
        || layer.sigma.iter().any(|&n| !n.is_finite() || n < 0.0)
        || w <= 0.0
        || h <= 0.0
        || !layer.scale.is_finite()
        || layer.scale <= 0.0
    {
        return None;
    }
    let (width, height) = layer.size();
    if width > 8192 || height > 8192 {
        return None;
    }
    let len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    let left = remaining.checked_sub(len)?;
    let mut pm = blank(width, height, len)?;
    let [r, g, b, a] = layer.clear;
    if a > 0.0 {
        pm.fill(Color::from_rgba(r, g, b, a)?);
    }
    *remaining = left;
    Some(pm)
}

type Rgba = [f32; 4];
type Pixel = [u8; 4];
type Tap = (usize, usize, f32);

fn axis(x: f32, size: usize) -> Tap {
    let pos = x.clamp(0.0, (size - 1) as f32);
    let lo = pos as usize;
    (lo, (lo + 1).min(size - 1), pos - lo as f32)
}

#[inline]
fn bilinear(top: &[Pixel], bottom: &[Pixel], (l, r, dx): Tap, dy: f32) -> Rgba {
    let (a, b, c, d) = (top[l], top[r], bottom[l], bottom[r]);
    std::array::from_fn(|i| {
        let upper = a[i] as f32 * (1.0 - dx) + b[i] as f32 * dx;
        let lower = c[i] as f32 * (1.0 - dx) + d[i] as f32 * dx;
        (upper * (1.0 - dy) + lower * dy) * (1.0 / 255.0)
    })
}

/// Texel centres are integers. Sample the original premultiplied pixels
/// directly, without allocating a second mip chain for CPU preview.
fn sample(pm: &Pixmap, x: f32, y: f32) -> Rgba {
    sample_crop(pm, x, y, [pm.width() as usize, pm.height() as usize, 0, 0])
}

// Apply the crop after computing the weights in the original texel space.
fn crop_axis(pos: f32, full: usize, offset: usize, size: usize) -> Tap {
    let (lo, hi, fraction) = axis(pos, full);
    let local = |i: usize| i.saturating_sub(offset).min(size - 1);
    (local(lo), local(hi), fraction)
}

fn sample_crop(pm: &Pixmap, x: f32, y: f32, [tw, th, ox, oy]: [usize; 4]) -> Rgba {
    let w = pm.width() as usize;
    let pixels = pm.data().as_chunks::<4>().0;
    let (t, b, dy) = crop_axis(y, th, oy, pm.height() as usize);
    bilinear(
        &pixels[t * w..],
        &pixels[b * w..],
        crop_axis(x, tw, ox, w),
        dy,
    )
}

fn premultiply([r, g, b, a]: Rgba) -> Rgba {
    [r * a, g * a, b * a, a]
}

#[inline]
fn blend(dst: &mut Pixel, src: Rgba, mode: SpriteBlend) {
    // Both colour and alpha add on the glow pipeline. A transparent
    // intermediate layer needs its actual alpha, unlike the opaque frame.
    let keep = match mode {
        SpriteBlend::Normal => 1.0 - src[3],
        SpriteBlend::Additive => 1.0,
        SpriteBlend::Multiplicative => return, // Unsupported for GPU quads.
    };
    for i in 0..4 {
        dst[i] = (src[i] * 255.0 + dst[i] as f32 * keep + 0.5) as u8;
    }
}

/// gpu/quad.rs vs_quad splits along the BL–TR diagonal. The interpolated
/// colour is straight RGBA until it reaches the fragment shader.
fn gradient([tl, bl, tr, br]: &[Rgba; 4], u: f32, v: f32) -> Rgba {
    if u + v <= 1.0 {
        std::array::from_fn(|i| tl[i] + u * (tr[i] - tl[i]) + v * (bl[i] - tl[i]))
    } else {
        std::array::from_fn(|i| br[i] + (1.0 - u) * (bl[i] - br[i]) + (1.0 - v) * (tr[i] - br[i]))
    }
}

/// Half-open pixel bounds using pixel centres and the top-left fill rule.
fn bounds(t: Affine, width: usize, height: usize) -> Option<[usize; 4]> {
    let det = t.a * t.d - t.b * t.c;
    if !det.is_finite() || det == 0.0 || !t.tx.is_finite() || !t.ty.is_finite() {
        return None;
    }
    let start = |x: f32| (x - 0.5).ceil() as usize;
    let left = start(t.tx + t.a.min(0.0) + t.c.min(0.0));
    let top = start(t.ty + t.b.min(0.0) + t.d.min(0.0));
    let right = start(t.tx + t.a.max(0.0) + t.c.max(0.0)).min(width);
    let bottom = start(t.ty + t.b.max(0.0) + t.d.max(0.0)).min(height);
    (left < right && top < bottom).then_some([left, top, right, bottom])
}

/// The frame and compact worker buffers share global sample positions.
/// Only row addressing changes when the destination is a tile.
struct Surface<'a> {
    pixels: &'a mut [Pixel],
    canvas: [usize; 2],
    scale: [f32; 2],
    clip: [usize; 4],
    stride: usize,
    offset: usize,
    // Original texture dimensions and the crop's top-left texel.
    crop: Option<[usize; 4]>,
}

impl<'a> Surface<'a> {
    fn full(pm: &'a mut Pixmap) -> Self {
        let (w, h) = (pm.width() as usize, pm.height() as usize);
        Self::tile(pm.data_mut(), [w, h], [0, 0, w, h])
    }

    fn tile(data: &'a mut [u8], canvas: [usize; 2], [x, y, w, h]: [usize; 4]) -> Self {
        Self {
            pixels: data.as_chunks_mut::<4>().0,
            canvas,
            scale: frame_scale(canvas),
            clip: [x, y, x + w, y + h],
            stride: w,
            offset: y * w + x,
            crop: None,
        }
    }

    fn row(&mut self, y: usize, left: usize, right: usize) -> &mut [Pixel] {
        let start = y * self.stride + left - self.offset;
        &mut self.pixels[start..start + (right - left)]
    }
}

fn frame_scale([w, h]: [usize; 2]) -> [f32; 2] {
    let aspect = super::AspectRatio::from_size(w as u32, h as u32).unwrap_or_default();
    [w as f32 / aspect.width() as f32, h as f32 / 1080.0]
}

fn intersects(q: &Quad, [w, h]: [usize; 2], [x, y, tw, th]: [usize; 4]) -> bool {
    let [sx, sy] = frame_scale([w, h]);
    let t = Affine::rect(0.0, 0.0, sx, sy).compose(&q.xform);
    bounds(t, w, h).is_some_and(|[l, t, r, b]| l < x + tw && r > x && t < y + th && b > y)
}

fn paint(pm: &mut Surface<'_>, textures: &Textures<'_>, q: &Quad) {
    let [w, h] = pm.canvas;
    let [sx, sy] = pm.scale;
    let t = Affine::rect(0.0, 0.0, sx, sy).compose(&q.xform);
    let Some([x0, y0, x1, y1]) = bounds(t, w, h) else {
        return;
    };
    let [l, t0, r, b] = pm.clip;
    let rect = [x0.max(l), y0.max(t0), x1.min(r), y1.min(b)];
    let [left, top, right, bottom] = rect;
    if left >= right || top >= bottom {
        return;
    }
    let texture = if q.tex == SLOT_WHITE {
        None
    } else if let Some(image) = textures.get(&q.tex) {
        Some(image.as_ref())
    } else {
        return;
    };
    let aligned = t.b == 0.0 && t.c == 0.0;
    let uniform = q.colours == [q.colours[0]; 4];
    if aligned && uniform && q.shape == Shape::Textured {
        let colour = premultiply(q.colours[0]);
        match (texture, &q.mask) {
            (_, None) if colour[3] <= 0.0 => return,
            (None, None) => return fill(pm, rect, colour, q.blend),
            (Some(src), None) => return sprite(pm, rect, src, t, q, colour),
            (None, Some(mask)) if simple_mask(mask) => {
                return masked_fill(pm, rect, [sx, sy], mask, colour, q.blend);
            }
            _ => {}
        }
    }

    let crop = pm.crop;
    let path = shader::ArgonPath::new(q);
    let inverse = t.inverse();
    if aligned
        && uniform
        && let Some(path) = &path
    {
        return argon_bar(pm, rect, inverse, path, q);
    }
    let [u0, v0, u1, v1] = q.uv;
    for y in top..bottom {
        let py = y as f32 + 0.5;
        let row = pm.row(y, left, right);
        for (x, pixel) in (left..right).zip(row) {
            let px = x as f32 + 0.5;
            let (u, v) = inverse.apply(px, py);
            if !aligned && (!(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v)) {
                continue;
            }
            let tint = if uniform {
                q.colours[0]
            } else {
                gradient(&q.colours, u, v)
            };
            let src = if let Some(path) = &path {
                path.shade([u, v], tint)
            } else {
                let texel = texture.map_or([1.0; 4], |src| {
                    let [sw, sh, ox, oy] =
                        crop.unwrap_or([src.width() as usize, src.height() as usize, 0, 0]);
                    let tx = (u0 + u * (u1 - u0)) * sw as f32 - 0.5;
                    let ty = (v0 + v * (v1 - v0)) * sh as f32 - 0.5;
                    sample_crop(src, tx, ty, [sw, sh, ox, oy])
                });
                shader::shade(q, [u, v], [px / sx, py / sy], tint, texel)
            };
            blend(pixel, src, q.blend);
        }
    }
}

fn argon_bar(
    pm: &mut Surface<'_>,
    [left, top, right, bottom]: [usize; 4],
    inverse: Affine,
    path: &shader::ArgonPath,
    q: &Quad,
) {
    use shader::ArgonColumn;
    // Use the same pixel centres as the general shader, even for flipped bars.
    let u = |x: usize| inverse.a * (x as f32 + 0.5) + inverse.tx;
    let mut start = left;
    while start < right {
        let kind = path.column(u(start));
        let mut end = start + 1;
        while end < right && path.column(u(end)) == kind {
            end += 1;
        }
        if kind == ArgonColumn::Empty {
            start = end;
            continue;
        }
        for y in top..bottom {
            let v = inverse.d * (y as f32 + 0.5) + inverse.ty;
            let row = pm.row(y, start, end);
            if kind == ArgonColumn::Straight {
                let src = path.shade([u(start), v], q.colours[0]);
                if src != [0.0; 4] {
                    fill_span(row, src, q.blend);
                }
            } else {
                for (x, pixel) in (start..end).zip(row) {
                    blend(pixel, path.shade([u(x), v], q.colours[0]), q.blend);
                }
            }
        }
        start = end;
    }
}

fn fill(pm: &mut Surface<'_>, [l, t, r, b]: [usize; 4], colour: Rgba, mode: SpriteBlend) {
    for y in t..b {
        fill_span(pm.row(y, l, r), colour, mode);
    }
}

fn fill_span(row: &mut [Pixel], colour: Rgba, mode: SpriteBlend) {
    if mode == SpriteBlend::Normal && colour[3] == 1.0 {
        row.fill(colour.map(|v| (v * 255.0 + 0.5) as u8));
    } else {
        simd::fill_span(row, colour, mode);
    }
}

fn simple_mask(m: &Mask) -> bool {
    m.to_mask.b == 0.0
        && m.to_mask.c == 0.0
        && m.corner_exponent == 2.0
        && m.corner_radius >= 0.0
        && matches!(m.alpha_exponent, 1.0 | 2.0)
        && m.hollow_corner_radius.is_none()
        && m.border_thickness == 0.0
        && m.blend_range > 0.0
}

/// In shader::rounded the centre strip has constant coverage across a
/// scanline. Only the corner regions need a two-dimensional distance.
fn masked_fill(
    pm: &mut Surface<'_>,
    [left, top, right, bottom]: [usize; 4],
    [sx, sy]: [f32; 2],
    mask: &Mask,
    colour: Rgba,
    mode: SpriteBlend,
) {
    let [l, t, r, b] = mask.rect;
    let map = mask.to_mask;
    let radius = mask.corner_radius;
    let range = mask.blend_range;
    let start = (radius + (range - radius).max(0.0)) / range;
    let coverage = |dist: f32| {
        let a = (start - dist / range).min(1.0);
        if a <= 0.0 {
            0.0
        } else if mask.alpha_exponent == 2.0 {
            a * a
        } else {
            a
        }
    };
    let mut offsets = [0.0; 64];
    for x0 in (left..right).step_by(offsets.len()) {
        let x1 = (x0 + offsets.len()).min(right);
        let dx = &mut offsets[..x1 - x0];
        let mut max_dx = f32::NEG_INFINITY;
        for (x, d) in (x0..x1).zip(dx.iter_mut()) {
            let mx = map.a * ((x as f32 + 0.5) / sx) + map.tx;
            *d = (mx - r).max(l - mx) + radius;
            max_dx = max_dx.max(*d);
        }
        let centre = max_dx <= 0.0 && coverage(max_dx) == 1.0;
        for y in top..bottom {
            let my = map.d * ((y as f32 + 0.5) / sy) + map.ty;
            let dy = (my - b).max(t - my) + radius;
            let row = pm.row(y, x0, x1);
            if centre {
                let alpha = coverage(dy);
                if alpha > 0.0 {
                    fill_span(row, colour.map(|c| c * alpha), mode);
                }
                continue;
            }
            for (pixel, &dx) in row.iter_mut().zip(dx.iter()) {
                let dist = if dx > 0.0 && dy > 0.0 {
                    (dx * dx + dy * dy).sqrt()
                } else {
                    dx.max(dy)
                };
                let alpha = coverage(dist);
                if alpha > 0.0 {
                    blend(pixel, colour.map(|c| c * alpha), mode);
                }
            }
        }
    }
}

/// Unmasked sprites and backgrounds reuse horizontal taps across rows.
fn sprite(pm: &mut Surface<'_>, rect: [usize; 4], src: &Pixmap, t: Affine, q: &Quad, tint: Rgba) {
    let [left, top, right, bottom] = rect;
    let [u0, v0, u1, v1] = q.uv;
    let source = src.data().as_chunks::<4>().0;
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let [tw, th, ox, oy] = pm.crop.unwrap_or([sw, sh, 0, 0]);
    let mut taps = [(0, 0, 0.0); 128];
    for start in (left..right).step_by(taps.len()) {
        let end = (start + taps.len()).min(right);
        let block = &mut taps[..end - start];
        for (x, tap) in (start..end).zip(block.iter_mut()) {
            let u = (x as f32 + 0.5 - t.tx) / t.a;
            *tap = crop_axis((u0 + u * (u1 - u0)) * tw as f32 - 0.5, tw, ox, sw);
        }
        for y in top..bottom {
            let v = (y as f32 + 0.5 - t.ty) / t.d;
            let (a, b, dy) = crop_axis((v0 + v * (v1 - v0)) * th as f32 - 0.5, th, oy, sh);
            let row = pm.row(y, start, end);
            for (pixel, &tap) in row.iter_mut().zip(block.iter()) {
                let texel = bilinear(&source[a * sw..], &source[b * sw..], tap, dy);
                blend(pixel, std::array::from_fn(|i| texel[i] * tint[i]), q.blend);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn skin() -> GpuSkin {
        let probe = |_: &str| None;
        GpuSkin::build(&crate::skin::load_with(&probe, 4), &probe)
    }

    #[test]
    fn borrowed_texture_flips_filters_and_blends_in_order() {
        let mut skin = skin();
        let mut image = Pixmap::new(2, 1).unwrap();
        image
            .data_mut()
            .copy_from_slice(&[255, 0, 0, 255, 0, 0, 255, 255]);
        skin.lazer
            .active
            .insert("sprite".into(), (7, Arc::new(image)));
        let mut sprite = Quad::new(7, Affine::rect(0.0, 0.0, 1920.0, 1080.0));
        sprite.uv = [1.0, 0.0, 0.0, 1.0];
        let corner = Affine::rect(0.0, 0.0, 480.0, 540.0);
        let red = Quad::new(SLOT_WHITE, corner).colour([1.0, 0.0, 0.0, 0.5]);
        let mut glow = red.colour([0.0, 1.0, 1.0, 0.75]);
        glow.blend = SpriteBlend::Additive;
        let mut frame = Pixmap::new(4, 2).unwrap();
        let (mut cache, mut key) = (None, None);
        draw(
            &mut frame,
            &skin,
            &[sprite, red, glow],
            &[],
            &mut cache,
            &mut key,
        );
        assert!(key.is_some());
        let pixels = frame.data().as_chunks::<4>().0;
        assert_eq!(pixels[0], [128, 191, 255, 255]);
        assert_eq!(pixels[4], [0, 0, 255, 255]);
        assert_eq!(pixels[5], [64, 0, 191, 255]);
        assert_eq!(pixels[6], [191, 0, 64, 255]);
        assert_eq!(pixels[7], [255, 0, 0, 255]);
        draw(&mut frame, &skin, &[sprite], &[], &mut cache, &mut key);
        assert_eq!(&frame.data()[..4], &[0, 0, 255, 255]);
        draw(&mut frame, &skin, &[], &[], &mut cache, &mut key);
        assert!(key.is_none() && cache.is_none());
        assert!(frame.data().chunks_exact(4).all(|p| p == [0, 0, 0, 255]));
    }

    #[test]
    fn rotated_gradient_uses_the_gpu_diagonal() {
        let mut frame = Pixmap::new(2, 2).unwrap();
        let rot = Affine {
            a: 0.0,
            b: 1080.0,
            c: -1920.0,
            d: 0.0,
            tx: 1920.0,
            ty: 0.0,
        };
        let mut quad = Quad::new(SLOT_WHITE, rot).colour([0.0, 0.0, 0.0, 1.0]);
        quad.colours[3] = [1.0; 4];
        paint(&mut Surface::full(&mut frame), &Textures::new(), &quad);
        let pixels = frame.data().as_chunks::<4>().0;
        assert_eq!(pixels[2], [128, 128, 128, 255]);
        for i in [0, 1, 3] {
            assert_eq!(pixels[i], [0, 0, 0, 255]);
        }
    }

    #[test]
    fn solid_masks_match_the_general_shader_pixel_for_pixel() {
        use crate::gpu::quad::Container;
        let mut white = Pixmap::new(1, 1).unwrap();
        white.fill(Color::WHITE);
        let textures = Textures::from([(7, Cow::Borrowed(&white))]);
        let screen = Affine::rect(-3.0, 0.0, 1924.0, 1080.0);
        let mut mask = Container::new([71.5, 44.0, 1750.0, 930.5], Affine::IDENTITY).mask();
        mask.to_mask = Affine::rect(1910.0, -15.5, -1.03, 0.99);
        for (radius, range, exponent) in [(0.0, 1.0, 1.0), (185.0, 185.0, 2.0), (92.5, 20.0, 1.0)] {
            mask.corner_radius = radius;
            mask.blend_range = range;
            mask.alpha_exponent = exponent;
            for mode in [SpriteBlend::Normal, SpriteBlend::Additive] {
                for tint in [[0.0, 0.0, 0.0, 1.0], [0.7, 0.17, 0.88, 0.59]] {
                    let mut quad = Quad::new(SLOT_WHITE, screen).masked(mask).colour(tint);
                    quad.blend = mode;
                    let mut got = Pixmap::new(395, 151).unwrap();
                    got.fill(Color::from_rgba8(220, 127, 42, 181));
                    let mut expected = got.clone();
                    paint(&mut Surface::full(&mut got), &textures, &quad);
                    quad.tex = 7; // A real white texture takes the general shader path.
                    paint(&mut Surface::full(&mut expected), &textures, &quad);
                    assert!(
                        got.data() == expected.data(),
                        "{radius}, {mode:?}, {tint:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn layer_keeps_its_projection_and_premultiplied_clear() {
        let mut frame = Pixmap::new(4, 2).unwrap();
        let layer = BlurLayer {
            rect: [480.0, 0.0, 960.0, 480.0],
            scale: 1.0 / 480.0,
            sigma: [0.0; 2],
            rotation: 0.0,
            clear: [1.0, 0.0, 0.0, 0.5],
            quads: vec![Quad::new(
                SLOT_WHITE,
                Affine::rect(960.0, 0.0, 480.0, 480.0),
            )],
            slot: u32::MAX,
        };
        let blit = Quad::new(layer.slot, Affine::rect(480.0, 0.0, 960.0, 540.0));
        draw(
            &mut frame,
            &skin(),
            &[blit],
            std::slice::from_ref(&layer),
            &mut None,
            &mut None,
        );
        let pixels = frame.data().as_chunks::<4>().0;
        assert_eq!(pixels[0], [0, 0, 0, 255]);
        assert_eq!(pixels[1], [128, 0, 0, 255]);
        assert_eq!(pixels[2], [255; 4]);
        assert_eq!(pixels[3], [0, 0, 0, 255]);

        let mut budget = 7;
        assert!(layer_target(&layer, &mut budget).is_none());
        let oversized = BlurLayer {
            scale: f32::MAX,
            ..layer
        };
        assert!(layer_target(&oversized, &mut budget).is_none());
        assert_eq!(budget, 7);
    }

    #[test]
    fn blurred_background_invalidates_on_animation_revision_and_shared_slots() {
        let mut skin = skin();
        let mut image = Pixmap::new(1, 1).unwrap();
        image.fill(Color::WHITE);
        skin.lazer.active.insert("bg".into(), (9, Arc::new(image)));
        let screen = Affine::rect(0.0, 0.0, 1920.0, 1080.0);
        let mut layers = [BlurLayer {
            rect: [0.0, 0.0, 1920.0, 1080.0],
            scale: 0.01,
            sigma: [2.0; 2],
            rotation: 0.0,
            clear: [0.0; 4],
            quads: vec![Quad::new(9, screen)],
            slot: BLUR_SLOT,
        }];
        let bg = Quad::new(BLUR_SLOT, screen);
        let mut frame = Pixmap::new(8, 4).unwrap();
        let (mut cache, mut key) = (None, None);
        draw(&mut frame, &skin, &[bg], &layers, &mut cache, &mut key);
        assert!(key.is_some());
        frame.fill(Color::BLACK);
        draw(&mut frame, &skin, &[bg], &layers, &mut cache, &mut key);
        assert_eq!(&frame.data()[..4], &[255; 4]);
        layers[0].quads[0].colours = [[1.0, 0.0, 0.0, 1.0]; 4];
        draw(&mut frame, &skin, &[bg], &layers, &mut cache, &mut key);
        assert_eq!(&frame.data()[..4], &[255, 0, 0, 255]);
        skin.lazer.revision += 1;
        skin.lazer.active.get_mut("bg").unwrap().1 = Arc::new(Pixmap::new(1, 1).unwrap());
        draw(&mut frame, &skin, &[bg], &layers, &mut cache, &mut key);
        assert_eq!(&frame.data()[..4], &[0, 0, 0, 255]);
        draw(&mut frame, &skin, &[bg, bg], &layers, &mut cache, &mut key);
        assert!(cache.is_none() && key.is_none());
    }
}
