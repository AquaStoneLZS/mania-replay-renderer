//! Disc sprites on the native GPU: the sprite shader's anti-aliased disc,
//! ring and sector mode (`gpu::drawlist::disc_sprite`, used by the stable
//! progress dial), rendered offscreen and checked pixel by pixel.
//!
//! Requires a GPU on the machine.

use osr_reply_loader::gpu::{
    drawlist::disc_sprite, offscreen::OffscreenRenderer, pipeline::GpuFrame, GpuSkin, Sprite,
    SpriteBlend, GPU_TIER_FULL, SLOT_STATIC,
};

const W: usize = 1920;
const H: usize = 1080;

fn render(sprites: &[Sprite]) -> Vec<u8> {
    let skin = GpuSkin::build(&osr_reply_loader::skin::load_with(&|_| None, 4), &|_| None);
    let black: Vec<u8> = [0, 0, 0, 255].repeat(W * H);
    let mut all = vec![Sprite {
        tex: SLOT_STATIC,
        tint: [1.0; 4],
        dst: [0.0, 0.0, W as f32, H as f32],
        uv: [0.0, 0.0, 1.0, 1.0],
        angle: 0.0,
        mode: SpriteBlend::Normal,
    }];
    all.extend_from_slice(sprites);
    let mut gpu = OffscreenRenderer::new().expect("GPU");
    gpu.submit(GpuFrame {
        skin: &skin,
        sprites: &all,
        quads: &[],
        blur_layers: &[],
        static_layer: (&black, W as u32, H as u32, 1),
        tier: GPU_TIER_FULL,
    })
    .unwrap();
    let mut pixels = Vec::new();
    assert!(gpu.write_oldest(&mut pixels).unwrap());
    pixels
}

/// Red channel at pixel (x, y).
fn red(pixels: &[u8], x: usize, y: usize) -> u8 {
    pixels[(y * W + x) * 4]
}

#[test]
fn disc_sprites_cover_their_shape_with_soft_edges() {
    let red_tint = [1.0, 0.0, 0.0, 1.0];
    // A: a half sector (12 → 6 o'clock clockwise) of radius 40 centred on
    // pixel (200, 200)'s centre.
    // B: a ring, outer 40, inner 30, at (400, 200).
    // C: a full disc of radius 40 at (600.25, 200).
    // D: an eighth sector starting at 3 o'clock, at (800, 200).
    let pixels = render(&[
        disc_sprite(200.5, 200.5, 40.0, 0.0, 0.0, 0.5, red_tint),
        disc_sprite(400.0, 200.0, 40.0, 0.75, 0.0, 1.0, red_tint),
        disc_sprite(600.25, 200.0, 40.0, 0.0, 0.0, 1.0, red_tint),
        disc_sprite(800.0, 200.0, 40.0, 0.0, 0.25, 0.125, red_tint),
    ]);

    // A: right half full, left half empty, the 12/6 o'clock edge soft.
    assert_eq!(red(&pixels, 220, 200), 255, "inside the half sector");
    assert_eq!(red(&pixels, 180, 200), 0, "outside the half sector");
    let edge = red(&pixels, 200, 180);
    assert!((120..=136).contains(&edge), "the edge ray through the pixel centre is half covered: {edge}");

    // B: the band full, the hole and the outside empty.
    assert_eq!(red(&pixels, 435, 200), 255, "inside the ring band");
    assert_eq!(red(&pixels, 400, 200), 0, "the ring's hole");
    assert_eq!(red(&pixels, 410, 200), 0, "inside the hole near its edge");
    assert_eq!(red(&pixels, 445, 200), 0, "outside the ring");

    // C: the outer edge fades over about one pixel and no further.
    assert_eq!(red(&pixels, 600, 200), 255);
    let row: Vec<u8> = (640..=642).map(|x| red(&pixels, x, 200)).collect();
    assert!(row[0] > 0 && row[0] < 255, "edge pixel at r ≈ 40.25 is partial: {row:?}");
    assert_eq!(row[2], 0, "nothing past the edge: {row:?}");
    // Anti-aliasing: the 45° edge has partial pixels, not a hard step.
    let partial = (560..640)
        .flat_map(|x| (160..240).map(move |y| (x, y)))
        .filter(|&(x, y)| (1..255).contains(&red(&pixels, x, y)))
        .count();
    assert!(partial > 100, "the rim is anti-aliased ({partial} partial pixels)");

    // D: 3 o'clock → 4:30, the sector below the horizontal and above the diagonal.
    assert_eq!(red(&pixels, 830, 210), 255, "inside the eighth");
    assert_eq!(red(&pixels, 830, 190), 0, "above 3 o'clock");
    assert_eq!(red(&pixels, 810, 230), 0, "past 4:30");
}
