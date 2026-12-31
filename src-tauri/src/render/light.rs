/// Blend modes for the light elements (mirror of `gpu::SpriteBlend`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LightBlend {
    Additive,
    Multiplicative,
    MultiplicativeFlipped,
}

/// Clip a light to a tile of the canvas, in global pixel coordinates.
pub(crate) fn bounds(
    [left, top, width, height]: [usize; 4],
    [x, y, w, h]: [f32; 4],
    alpha: f32,
) -> Option<[usize; 4]> {
    if alpha <= 0.0 || w < 0.5 || h < 0.5 {
        return None;
    }
    let x0 = (x.floor() as usize).max(left);
    let y0 = (y.floor() as usize).max(top);
    let x1 = ((x + w).ceil() as usize).min(left + width);
    let y1 = ((y + h).ceil() as usize).min(top + height);
    (x0 < x1 && y0 < y1).then_some([x0, y0, x1, y1])
}

fn axis(px: usize, start: f32, span: f32, size: usize) -> (usize, usize, f32) {
    let last = size as f32 - 1.0;
    let pos = ((px as f32 + 0.5 - start) / span * size as f32 - 0.5).clamp(0.0, last);
    let low = pos.floor();
    (low as usize, (low + 1.0).min(last) as usize, pos - low)
}

/// Sampling is monotonic. Include both neighbours of the last visible pixel.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn source_rows(
    tile: [usize; 4],
    rect: [f32; 4],
    alpha: f32,
    sh: usize,
) -> Option<[usize; 2]> {
    let [_, top, _, end] = bounds(tile, rect, alpha)?;
    let [_, y, _, h] = rect;
    Some([axis(top, y, h, sh).0, axis(end - 1, y, h, sh).1 + 1])
}

/// Composite one light texture straight onto the frame with its blend mode.
/// tiny-skia only speaks source-over, so this is a manual per-pixel pass,
/// bilinear-sampled to match the GPU's linear sampler:
/// • additive (premultiplied): `dst += src·α` — the glow sums;
/// • multiplicative: `dst ×= src·α + (255 − srcα·α)` — transparent texels
///   are a no-op, matching the GPU pass's (DstColor, OneMinusSrcAlpha).
/// The frame stays fully opaque (alpha channel untouched).
pub(crate) fn blend(
    dest: &mut [u8],
    tile: [usize; 4],
    source: &[u8],
    [sw, sh]: [usize; 2],
    source_first_row: usize,
    rect: [f32; 4],
    mode: LightBlend,
    alpha: f32,
) {
    let Some([x0, y0, x1, y1]) = bounds(tile, rect, alpha) else {
        return;
    };
    let [left, top_y, stride, _] = tile;
    let [dst_x, dst_y, dst_w, dst_h] = rect;
    let (source, _) = source.as_chunks::<4>();
    let (dest, _) = dest.as_chunks_mut::<4>();
    // Reuse horizontal samples across rows with bounded stack space.
    let mut columns = [(0usize, 0usize, 0.0f32); 128];
    for start in (x0..x1).step_by(columns.len()) {
        let end = start.saturating_add(columns.len()).min(x1);
        let block = &mut columns[..end - start];
        for (slot, px) in block.iter_mut().zip(start..end) {
            *slot = axis(px, dst_x, dst_w, sw);
        }
        for py in y0..y1 {
            let (ya, yb, ty) = axis(py, dst_y, dst_h, sh);
            let (ya, yb) = if mode == LightBlend::MultiplicativeFlipped {
                (sh - 1 - ya, sh - 1 - yb)
            } else {
                (ya, yb)
            };
            let (ya, yb) = (ya - source_first_row, yb - source_first_row);
            let top = &source[ya * sw..(ya + 1) * sw];
            let bottom = &source[yb * sw..(yb + 1) * sw];
            // Only the address is tile-relative. Sampling stays in canvas space.
            let offset = (py - top_y) * stride + (start - left);
            let row = &mut dest[offset..offset + block.len()];
            for (pixel, &(xa, xb, tx)) in row.iter_mut().zip(block.iter()) {
                let (a, b, c, d) = (top[xa], top[xb], bottom[xa], bottom[xb]);
                if a == [0; 4] && b == [0; 4] && c == [0; 4] && d == [0; 4] {
                    continue;
                }
                let sample = |ch: usize| {
                    let u = a[ch] as f32 * (1.0 - tx) + b[ch] as f32 * tx;
                    let v = c[ch] as f32 * (1.0 - tx) + d[ch] as f32 * tx;
                    (u * (1.0 - ty) + v * ty) * alpha
                };
                match mode {
                    LightBlend::Additive => {
                        for ch in 0..3 {
                            let v = pixel[ch] as f32 + sample(ch);
                            pixel[ch] = v.round().min(255.0) as u8;
                        }
                    }
                    LightBlend::Multiplicative | LightBlend::MultiplicativeFlipped => {
                        let inverse = 255.0 - sample(3);
                        for ch in 0..3 {
                            let v = pixel[ch] as f32 * (sample(ch) + inverse) / 255.0;
                            pixel[ch] = v.round().min(255.0) as u8;
                        }
                    }
                }
            }
        }
    }
}
