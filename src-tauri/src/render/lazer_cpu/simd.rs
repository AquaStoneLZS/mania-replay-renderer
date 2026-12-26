//! Constant-colour runs shared by filled quads and the centres of rounded masks.

use super::{Pixel, Rgba, blend};
use crate::gpu::SpriteBlend;

pub(super) fn fill_span(row: &mut [Pixel], colour: Rgba, mode: SpriteBlend) {
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    let row = fill_blocks(row, colour, mode);
    for pixel in row {
        blend(pixel, colour, mode);
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
fn fill_blocks(row: &mut [Pixel], colour: Rgba, mode: SpriteBlend) -> &mut [Pixel] {
    use core::arch::wasm32::*;
    let keep = f32x4_splat(match mode {
        SpriteBlend::Normal => 1.0 - colour[3],
        SpriteBlend::Additive => 1.0,
        SpriteBlend::Multiplicative => return row,
    });
    let [r, g, b, a] = colour.map(|v| v * 255.0);
    let src = f32x4(r, g, b, a);
    // Preserve blend's operation order, including its half-up conversion.
    let pixel = |dst| {
        let retained = f32x4_mul(f32x4_convert_u32x4(dst), keep);
        i32x4_trunc_sat_f32x4(f32x4_add(f32x4_add(src, retained), f32x4_splat(0.5)))
    };
    let pair = |v| {
        i16x8_narrow_i32x4(
            pixel(u32x4_extend_low_u16x8(v)),
            pixel(u32x4_extend_high_u16x8(v)),
        )
    };
    let (blocks, tail) = row.as_chunks_mut::<4>();
    for block in blocks {
        // SAFETY: four RGBA pixels occupy exactly 16 writable bytes. Wasm
        // v128 loads and stores accept unaligned addresses.
        unsafe {
            let ptr = block.as_mut_ptr().cast::<v128>();
            let old = v128_load(ptr);
            let lo = pair(u16x8_extend_low_u8x16(old));
            let hi = pair(u16x8_extend_high_u8x16(old));
            v128_store(ptr, u8x16_narrow_i16x8(lo, hi));
        }
    }
    tail
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_match_scalar_blending_with_unaligned_start_and_tail() {
        for mode in [SpriteBlend::Normal, SpriteBlend::Additive] {
            for colour in [[0.1, 0.25, 0.0, 0.5], [0.73, 0.2, 0.98, 0.999], [0.0; 4]] {
                let mut got: [Pixel; 258] =
                    std::array::from_fn(|i| [i as u8, (i * 3) as u8, 127, 255]);
                let mut expected = got;
                for p in &mut expected[1..] {
                    blend(p, colour, mode);
                }
                fill_span(&mut got[1..], colour, mode);
                assert_eq!(got, expected);
            }
        }
    }
}
