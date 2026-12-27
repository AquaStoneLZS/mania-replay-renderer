//! The native target above 1080p: draw lists stay in the virtual 1080-high
//! space while the frame, the texture mip choice and CPU rasters follow the
//! render scale.
//!
//! Requires a GPU on the machine.

use osr_reply_loader::gpu::{
    drawlist::disc_sprite, offscreen::OffscreenRenderer, pipeline::GpuFrame, GpuSkin, RenderScaleGuard,
    Sprite, SpriteBlend, GPU_TIER_FULL, SLOT_STATIC,
};

fn sprite(tex: u32, dst: [f32; 4]) -> Sprite {
    Sprite { tex, tint: [1.0; 4], dst, uv: [0.0, 0.0, 1.0, 1.0], angle: 0.0, mode: SpriteBlend::Normal }
}

/// One-pixel vertical stripes, white on even columns.
fn stripes(width: u32, height: u32) -> Vec<u8> {
    (0..width * height).flat_map(|i| if i % width % 2 == 0 { [255; 4] } else { [0, 0, 0, 255] }).collect()
}

#[test]
fn narrow_frames_keep_both_edges_and_strip_row_padding() {
    use osr_reply_loader::{gpu::{SLOT_WHITE, quad::{Affine, Quad}}, render::AspectRatio};
    let skin = GpuSkin::build(&osr_reply_loader::skin::load_with(&|_| None, 4), &|_| None);
    for aspect in [AspectRatio::Standard4x3, AspectRatio::Wide16x10] {
        let mut gpu = OffscreenRenderer::with_aspect(aspect, 1.0).unwrap();
        let (w, h) = gpu.size();
        assert_eq!((w, h), (aspect.width(), 1080));
        let black = [0, 0, 0, 255].repeat((w * h) as usize);
        let sprites = [
            sprite(SLOT_STATIC, [0.0, 0.0, w as f32, h as f32]),
            sprite(SLOT_WHITE, [w as f32 - 2.0, 0.0, 2.0, h as f32]),
        ];
        let quad = Quad::new(SLOT_WHITE, Affine::rect(w as f32 - 1.0, 0.0, 1.0, h as f32))
            .colour([1.0, 0.0, 0.0, 1.0]);
        gpu.submit(GpuFrame {
            skin: &skin, sprites: &sprites, quads: &[quad], blur_layers: &[],
            static_layer: (&black, w, h, 1), tier: GPU_TIER_FULL,
        }).unwrap();
        let mut pixels = Vec::new();
        assert!(gpu.write_oldest(&mut pixels).unwrap());
        assert_eq!(pixels.len(), black.len());
        for row in pixels.chunks_exact(w as usize * 4) {
            assert_eq!(&row[..4], &[0, 0, 0, 255]);
            assert_eq!(&row[row.len() - 12..], &[0, 0, 0, 255, 255, 255, 255, 255, 255, 0, 0, 255]);
        }
    }
}

#[test]
fn a_scaled_target_keeps_virtual_geometry_and_real_detail() {
    for (scale, size) in [(4.0 / 3.0, (2560_u32, 1440_u32)), (2.0, (3840, 2160))] {
        let _scale = RenderScaleGuard::set(scale);
        let mut skin = GpuSkin::build(&osr_reply_loader::skin::load_with(&|_| None, 4), &|_| None);
        // A raster for a 31×15 virtual box: the upload rounds up and only
        // the box's part of it is sampled.
        let (width, height) = (osr_reply_loader::text::raster_size(31, scale), osr_reply_loader::text::raster_size(15, scale));
        skin.add_raster("stripes", (31, 15), stripes(width, height));
        let meta = skin.meta_dynamic("stripes").unwrap().clone();
        assert_eq!((meta.w, meta.h), (31, 15));
        let covered = skin.content_uv(meta.slot);
        assert!((covered[0] * width as f32 - 31.0 * scale).abs() < 1e-3, "{covered:?}");

        let mut gpu = OffscreenRenderer::with_scale(scale).expect("GPU");
        assert_eq!(gpu.size(), size);
        let black: Vec<u8> = [0, 0, 0, 255].repeat((size.0 * size.1) as usize);
        let sprites = [
            sprite(SLOT_STATIC, [0.0, 0.0, 1920.0, 1080.0]),
            // Virtual 300 is a whole output pixel at both scales.
            sprite(meta.slot, [300.0, 300.0, 31.0, 15.0]),
            disc_sprite(600.0, 300.0, 30.0, 0.0, 0.0, 1.0, [1.0, 0.0, 0.0, 1.0]),
        ];
        gpu.submit(GpuFrame {
            skin: &skin,
            sprites: &sprites,
            quads: &[],
            blur_layers: &[],
            static_layer: (&black, size.0, size.1, 1),
            tier: GPU_TIER_FULL,
        })
        .unwrap();
        let mut pixels = Vec::new();
        assert!(gpu.write_oldest(&mut pixels).unwrap());
        assert_eq!(pixels.len(), (size.0 * size.1 * 4) as usize);
        let red = |x: f32, y: f32| pixels[((y as u32 * size.0 + x as u32) * 4) as usize];

        // One texel per output pixel: the stripes survive unfiltered.
        let at = 300.0 * scale;
        for i in 0..(31.0 * scale) as u32 {
            let value = red(at + i as f32, at + 4.0);
            assert!(value.abs_diff(if i % 2 == 0 { 255 } else { 0 }) <= 2, "scale {scale}, column {i}: {value}");
        }
        // The disc keeps its virtual radius.
        let (cx, cy, r) = (600.0 * scale, 300.0 * scale, 30.0 * scale);
        assert_eq!(red(cx + r - 2.0, cy), 255, "scale {scale}");
        assert_eq!(red(cx + r + 1.0, cy), 0, "scale {scale}");
    }
}
