//! One independent tile: RGBA, atlas crops, packed quads, fixed-size footer.
//! Pixels come first so the worker paints into the incoming allocation.

use super::{Surface, Textures, intersects, paint};
use crate::gpu::{
    SLOT_WHITE, SpriteBlend,
    quad::{self, Affine, Mask, Quad, Shape},
};
use std::{borrow::Cow, collections::HashMap};
use tiny_skia::{IntSize, Pixmap};

const MAGIC: u32 = u32::from_le_bytes(*b"LZT1");
const MAX_PACKET: usize = 2 * 1024 * 1024;
const MAX_TEXTURES: usize = 256 * 1024;
const MAX_CROPS: usize = 512;
const MAX_QUADS: usize = 2048;
const MAX_SIDE: usize = 16384;
const FOOTER: usize = 9 * 4;
const CROP_HEADER: usize = 6 * 4;
const QUAD_BYTES: usize = (2 + quad::QUAD_FLOATS) * 4;

type Rect = [usize; 4];

fn pixel_bytes([w, h]: [usize; 2], [x, y, width, height]: Rect) -> Option<usize> {
    if w > MAX_SIDE
        || h > MAX_SIDE
        || width == 0
        || height == 0
        || x.checked_add(width)? > w
        || y.checked_add(height)? > h
    {
        return None;
    }
    Some(width * height * 4)
}

fn crop(src: &Pixmap, [u, v, right, bottom]: [f32; 4]) -> Rect {
    // Keep neighbours for bilinear taps, including reversed UVs. The worker
    // computes the fractional coordinates in the original atlas space.
    let span = |a: f32, b: f32, size: u32| {
        let lo = (a.min(b).clamp(0.0, 1.0) * size as f32) as usize;
        let hi = (a.max(b).clamp(0.0, 1.0) * size as f32).ceil() as usize;
        (lo.saturating_sub(2), (hi + 2).min(size as usize))
    };
    let (l, r) = span(u, right, src.width());
    let (t, b) = span(v, bottom, src.height());
    [l, t, r - l, b - t]
}

pub(super) fn oversized(image: &Pixmap, q: &Quad) -> bool {
    let size = [image.width() as usize, image.height() as usize];
    pixel_bytes(size, crop(image, q.uv)).is_none_or(|bytes| bytes > MAX_TEXTURES)
}

fn copy_rect(out: &mut Vec<u8>, pm: &Pixmap, [x, y, width, height]: Rect) {
    let stride = pm.width() as usize * 4;
    for row in y..y + height {
        let start = row * stride + x * 4;
        out.extend_from_slice(&pm.data()[start..start + width * 4]);
    }
}

fn words(out: &mut Vec<u8>, fields: &[usize]) {
    for &v in fields {
        out.extend_from_slice(&(v as u32).to_le_bytes());
    }
}

pub(super) fn pack(frame: &Pixmap, textures: &Textures<'_>, quads: &[Quad], tile: Rect) -> Vec<u8> {
    try_pack(frame, textures, quads, tile).unwrap_or_default()
}

fn try_pack(
    frame: &Pixmap,
    textures: &Textures<'_>,
    quads: &[Quad],
    tile: Rect,
) -> Option<Vec<u8>> {
    let canvas = [frame.width() as usize, frame.height() as usize];
    let mut bytes = FOOTER + pixel_bytes(canvas, tile)?;
    if bytes > MAX_PACKET || tile[2..] == canvas {
        return None;
    }
    let mut slots = HashMap::new();
    let mut crops = Vec::new();
    let mut commands = Vec::new();
    let mut remaining = MAX_TEXTURES;
    for q in quads.iter().filter(|q| intersects(q, canvas, tile)) {
        if commands.len() >= MAX_QUADS || q.blend == SpriteBlend::Multiplicative {
            return None;
        }
        let slot = if q.tex == SLOT_WHITE {
            SLOT_WHITE
        } else {
            let image = textures.get(&q.tex)?.as_ref();
            let rect = crop(image, q.uv);
            let key = (q.tex, rect);
            if let Some(&id) = slots.get(&key) {
                id
            } else {
                if crops.len() >= MAX_CROPS {
                    return None;
                }
                let size = [image.width() as usize, image.height() as usize];
                let len = pixel_bytes(size, rect)?;
                remaining = remaining.checked_sub(len)?;
                bytes += CROP_HEADER + len;
                crops.push((image, rect));
                let id = crops.len() as u32;
                slots.insert(key, id);
                id
            }
        };
        bytes += QUAD_BYTES;
        if bytes > MAX_PACKET {
            return None;
        }
        commands.push((q, slot));
    }
    let mut out = Vec::new();
    out.try_reserve_exact(bytes).ok()?;
    copy_rect(&mut out, frame, tile);
    for (image, [x, y, w, h]) in &crops {
        words(
            &mut out,
            &[
                image.width() as usize,
                image.height() as usize,
                *x,
                *y,
                *w,
                *h,
            ],
        );
        copy_rect(&mut out, image, [*x, *y, *w, *h]);
    }
    for &(q, slot) in &commands {
        encode_quad(&mut out, q, slot)?;
    }
    words(
        &mut out,
        &[
            MAGIC as usize,
            canvas[0],
            canvas[1],
            tile[0],
            tile[1],
            tile[2],
            tile[3],
            crops.len(),
            commands.len(),
        ],
    );
    debug_assert_eq!(out.len(), bytes);
    Some(out)
}

fn encode_quad(out: &mut Vec<u8>, q: &Quad, slot: u32) -> Option<()> {
    let mut f = quad::pack(q);
    // Keep the CPU's unscaled thickness and progress parameters. The GPU
    // packs these after normalisation and reuses mask fields for HUD shapes.
    if let Some(mask) = q.mask {
        if matches!(q.shape, Shape::ArgonBar { .. } | Shape::Flashlight { .. }) {
            return None;
        }
        f[43] = mask.border_thickness;
    }
    if let Shape::CircularProgress {
        progress,
        inner_radius,
        rounded_caps,
        texel_size,
    } = q.shape
    {
        f[7] = u8::from(rounded_caps) as f32;
        f[53..].copy_from_slice(&[progress, inner_radius, texel_size]);
    }
    words(
        out,
        &[slot as usize, usize::from(q.blend == SpriteBlend::Additive)],
    );
    for v in f {
        if !v.is_finite() {
            return None;
        }
        out.extend_from_slice(&v.to_le_bytes());
    }
    Some(())
}

fn read<const N: usize>(data: &mut &[u8]) -> Option<[usize; N]> {
    let words = data.split_off(..N * 4)?.as_chunks::<4>().0;
    Some(std::array::from_fn(|i| {
        u32::from_le_bytes(words[i]) as usize
    }))
}

fn decode_quad(data: &mut &[u8]) -> Option<Quad> {
    let [slot, mode] = read(data)?;
    let blend = match mode {
        0 => SpriteBlend::Normal,
        1 => SpriteBlend::Additive,
        _ => return None,
    };
    let f = read::<{ quad::QUAD_FLOATS }>(data)?.map(|v| f32::from_bits(v as u32));
    if f.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let affine = |i: usize| Affine {
        a: f[i],
        b: f[i + 1],
        c: f[i + 2],
        d: f[i + 3],
        tx: f[i + 4],
        ty: f[i + 5],
    };
    let four = |i: usize| [f[i], f[i + 1], f[i + 2], f[i + 3]];
    let mask = (f[34] != 0.0).then(|| Mask {
        to_mask: affine(28),
        rect: four(36),
        corner_radius: f[40],
        corner_exponent: f[41],
        blend_range: f[42],
        border_thickness: f[43],
        border_colour: four(48),
        alpha_exponent: f[44],
        edge_offset: [f[46], f[47]],
        hollow_corner_radius: (f[6] != 0.0).then_some(f[45]),
        vertex_blend_range: f[35],
    });
    let shape = match f[52] {
        0.0 => Shape::Textured,
        1.0 => Shape::CircularProgress {
            progress: f[53],
            inner_radius: f[54],
            rounded_caps: f[7] != 0.0,
            texel_size: f[55],
        },
        2.0 => Shape::TriangleBorder {
            thickness: f[53],
            texel_size: f[54],
        },
        3.0 => Shape::InvertMask,
        4.0 => Shape::MaskBorder,
        5.0 if mask.is_none() => Shape::ArgonBar {
            size: [f[36], f[37]],
            range: [f[54], f[55]],
            radius: f[53],
            padding: f[38],
            inner_radius: f[39],
            antialias: f[44],
            glow: four(48),
        },
        6.0 if mask.is_none() => Shape::Flashlight {
            centre: [f[36], f[37]],
            size: [f[38], f[39]],
            smoothness: f[53],
        },
        _ => return None,
    };
    Some(Quad {
        tex: slot as u32,
        xform: affine(0),
        uv: four(8),
        colours: [four(12), four(16), four(20), four(24)],
        mask,
        shape,
        blend,
    })
}

fn render(packet: &mut [u8]) -> Option<usize> {
    if packet.len() > MAX_PACKET {
        return None;
    }
    let (body, footer) = packet.split_last_chunk_mut::<FOOTER>()?;
    let [magic, w, h, x, y, tw, th, images, commands] = read(&mut footer.as_slice())?;
    if magic != MAGIC as usize || images > MAX_CROPS || commands > MAX_QUADS || [tw, th] == [w, h] {
        return None;
    }
    let tile = [x, y, tw, th];
    let len = pixel_bytes([w, h], tile)?;
    let (rgba, payload) = body.split_at_mut_checked(len)?;
    let mut data = &*payload;
    let mut textures = Textures::new();
    let mut offsets = Vec::new();
    let mut remaining = MAX_TEXTURES;
    for slot in 1..=images {
        let [sw, sh, left, top, iw, ih] = read(&mut data)?;
        let size = pixel_bytes([sw, sh], [left, top, iw, ih])?;
        remaining = remaining.checked_sub(size)?;
        let bytes = data.split_off(..size)?;
        let pm = Pixmap::from_vec(bytes.to_vec(), IntSize::from_wh(iw as u32, ih as u32)?)?;
        textures.insert(slot as u32, Cow::Owned(pm));
        offsets.push([sw, sh, left, top]);
    }
    if data.len() != commands * QUAD_BYTES {
        return None;
    }
    let mut surface = Surface::tile(rgba, [w, h], tile);
    for _ in 0..commands {
        let q = decode_quad(&mut data)?;
        surface.crop = if q.tex == SLOT_WHITE {
            None
        } else {
            Some(*offsets.get(q.tex as usize - 1)?)
        };
        paint(&mut surface, &textures, &q);
    }
    Some(len)
}

// The JS owner transfers a reusable buffer. Only the used subarray crosses
// into Wasm, and the result overwrites the RGBA prefix in that same buffer.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(js_name = renderLazerTile)]
pub fn render_lazer_tile_into(packet: &js_sys::Uint8Array) -> usize {
    if !(FOOTER..=MAX_PACKET).contains(&(packet.length() as usize)) {
        return 0;
    }
    let mut bytes = packet.to_vec();
    let Some(len) = render(&mut bytes) else {
        return 0;
    };
    packet.subarray(0, len as u32).copy_from(&bytes[..len]);
    len
}

#[cfg(test)]
pub fn render_lazer_tile(mut packet: Vec<u8>) -> Vec<u8> {
    let len = render(&mut packet).unwrap_or(0);
    packet.truncate(len);
    packet
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::quad::Container;

    #[test]
    fn cpu_quad_parameters_survive_round_trip() {
        let mut mask = Container::new([17.0, 9.0, 331.5, 212.0], Affine::IDENTITY).mask();
        mask.border_thickness = 1.77;
        mask.blend_range = 1.137;
        mask.vertex_blend_range = 0.73;
        mask.hollow_corner_radius = Some(8.5);
        let mut q = Quad::new(13, Affine::rect(-10.0, 80.0, -6.5, 120.0)).masked(mask);
        q.blend = SpriteBlend::Additive;
        q.uv = [0.3, 0.7, 0.8, 0.1];
        q.shape = Shape::CircularProgress {
            progress: -0.77,
            inner_radius: 1.2,
            rounded_caps: true,
            texel_size: 0.01,
        };
        let mut bytes = Vec::new();
        encode_quad(&mut bytes, &q, q.tex).unwrap();
        assert_eq!(decode_quad(&mut bytes.as_slice()), Some(q));
    }

    #[test]
    fn tiles_match_frame_with_flipped_atlas_sprites_argon_and_triangles() {
        let mut atlas = Pixmap::new(1024, 1024).unwrap();
        for (i, p) in atlas
            .data_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            *p = [i as u8, (i / 1024) as u8, (i * 73) as u8, 255];
        }
        let textures = Textures::from([(7, Cow::Borrowed(&atlas))]);
        let screen = Affine::rect(0.0, 0.0, 1920.0, 1080.0);
        let mut sprite = Quad::new(7, screen);
        sprite.uv = [0.553, 0.117, 0.52, 0.101];
        let mut second = sprite.gradient_vertical([1.0; 4], [0.1, 0.2, 0.3, 0.6]);
        second.xform.c = 160.0;
        let mut triangle = Quad::new(SLOT_WHITE, screen);
        triangle.shape = Shape::TriangleBorder {
            thickness: 0.04,
            texel_size: 0.01,
        };
        let mut bar = Quad::new(SLOT_WHITE, screen).colour([0.5, 0.1, 0.7, 0.5]);
        bar.blend = SpriteBlend::Additive;
        bar.shape = Shape::ArgonBar {
            size: [300.0, 60.0],
            range: [0.06, 0.93],
            radius: 12.0,
            padding: 2.0,
            inner_radius: 5.0,
            antialias: 0.6,
            glow: [0.1, 0.4, 0.2, 0.25],
        };
        let quads = [sprite, second, triangle, bar];
        let mut frame = Pixmap::new(131, 79).unwrap();
        frame.fill(tiny_skia::Color::BLACK);
        let mut expected = frame.clone();
        for q in &quads {
            paint(&mut Surface::full(&mut expected), &textures, q);
        }
        for tile in [[0, 0, 65, 79], [65, 0, 66, 39], [65, 39, 66, 40]] {
            let packet = pack(&frame, &textures, &quads, tile);
            let mut pixels = Vec::new();
            copy_rect(&mut pixels, &expected, tile);
            assert!(packet.len() < pixels.len() + 5000);
            assert!(render_lazer_tile(packet) == pixels, "tile {tile:?}");
        }
    }

    #[test]
    fn rejects_bad_lengths_slots_dimensions_and_oversized_inputs() {
        let frame = Pixmap::new(9, 5).unwrap();
        let atlas = Pixmap::new(257, 256).unwrap();
        let textures = Textures::from([(7, Cow::Borrowed(&atlas))]);
        let mut q = Quad::new(7, Affine::rect(0.0, 0.0, 1920.0, 1080.0));
        let tile = [1, 1, 4, 4];
        assert!(oversized(&atlas, &q));
        assert!(pack(&frame, &textures, &[q], tile).is_empty());
        q.uv = [0.0, 0.0, 0.1, 0.1];
        assert!(!oversized(&atlas, &q));
        assert!(pack(&frame, &textures, &[q], [0, 0, 9, 5]).is_empty());
        assert!(pack(&frame, &textures, &[q], [usize::MAX, 0, 9, 5]).is_empty());
        let packet = pack(&frame, &textures, &[q], tile);
        assert_eq!(render_lazer_tile(packet.clone()).len(), 64);
        for n in [0, FOOTER, packet.len() - 1] {
            assert!(render_lazer_tile(packet[..n].to_vec()).is_empty());
        }
        for pos in [
            64,
            packet.len() - FOOTER - QUAD_BYTES,
            packet.len() - FOOTER + 4,
            packet.len() - 4,
        ] {
            let mut corrupted = packet.clone();
            corrupted[pos..pos + 4].fill(255);
            assert!(render_lazer_tile(corrupted).is_empty());
        }
        assert!(render_lazer_tile(vec![0; MAX_PACKET + 1]).is_empty());
    }
}
