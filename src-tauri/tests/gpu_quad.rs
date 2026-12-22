//! lazer quads on the native GPU (decision D14): masking, border, circular
//! progress, gradients and edge effects rendered offscreen, checked against
//! values worked out from the osu-framework formulas (`gpu::quad`).
//!
//! Requires a GPU on the machine.

use osr_reply_loader::gpu::{
    offscreen::OffscreenRenderer,
    pipeline::GpuFrame,
    quad::{edge_effect, kernel_size, Affine, BlurLayer, Container, EdgeEffect, EdgeEffectKind, Quad, Shape},
    GpuSkin, Sprite, SpriteBlend, GPU_TIER_FULL, SLOT_STATIC, SLOT_WHITE,
};

const W: usize = 1920;
const H: usize = 1080;

fn render(quads: &[Quad], blur_layers: &[BlurLayer]) -> Vec<u8> {
    let skin = GpuSkin::build(&osr_reply_loader::skin::load_with(&|_| None, 4), &|_| None);
    let black: Vec<u8> = [0, 0, 0, 255].repeat(W * H);
    let background = Sprite {
        tex: SLOT_STATIC,
        tint: [1.0; 4],
        dst: [0.0, 0.0, W as f32, H as f32],
        uv: [0.0, 0.0, 1.0, 1.0],
        angle: 0.0,
        mode: SpriteBlend::Normal,
    };
    let mut gpu = OffscreenRenderer::new().expect("GPU");
    gpu.submit(GpuFrame {
        skin: &skin,
        sprites: &[background],
        quads,
        blur_layers,
        static_layer: (&black, W as u32, H as u32, 1),
        tier: GPU_TIER_FULL,
    })
    .unwrap();
    let mut pixels = Vec::new();
    assert!(gpu.write_oldest(&mut pixels).unwrap());
    pixels
}

fn px(pixels: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * W + x) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn near(got: [u8; 3], want: [u8; 3], tolerance: u8) -> bool {
    got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= tolerance)
}

#[test]
fn quads_follow_the_framework_shaders() {
    // A: a 200×100 masked container at (100, 100), corner radius 20 and a
    // 4 px red border, filled by a blue box.
    let mut box_a = Container::new([0.0, 0.0, 200.0, 100.0], Affine::rect(100.0, 100.0, 1.0, 1.0));
    box_a.corner_radius = 20.0;
    box_a.border_thickness = 4.0;
    box_a.border_colour = [1.0, 0.0, 0.0, 1.0];
    let fill_a = Quad::new(SLOT_WHITE, Affine::rect(100.0, 100.0, 200.0, 100.0))
        .colour([0.0, 0.0, 1.0, 1.0])
        .masked(box_a.mask());

    // B: a 100×100 circular progress at (500, 100), a quarter full, ring
    // 10 px thick (inner radius 0.2 of the 50 px radius).
    let ring = Quad {
        shape: Shape::CircularProgress { progress: 0.25, inner_radius: 0.2, rounded_caps: false, texel_size: 1.5 / 100.0 },
        ..Quad::new(SLOT_WHITE, Affine::rect(500.0, 100.0, 100.0, 100.0))
    };

    // C: a vertical gradient, red at the top to green at the bottom.
    let gradient = Quad::new(SLOT_WHITE, Affine::rect(800.0, 100.0, 100.0, 100.0))
        .gradient_vertical([1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]);

    // D: a 100×100 container at (1100, 100) with a white 20 px glow.
    let box_d = Container::new([0.0, 0.0, 100.0, 100.0], Affine::rect(1100.0, 100.0, 1.0, 1.0));
    let glow = EdgeEffect {
        kind: EdgeEffectKind::Glow,
        colour: [1.0, 1.0, 1.0, 1.0],
        radius: 20.0,
        roundness: 0.0,
        offset: [0.0, 0.0],
        hollow: false,
    };
    let glow_d = edge_effect(SLOT_WHITE, &box_d.mask(), box_d.to_screen, &glow, 1.0).unwrap();

    let pixels = render(&[fill_a, ring, gradient, glow_d], &[]);

    // A: content, border band, and the corner cut away by the radius.
    assert!(near(px(&pixels, 200, 150), [0, 0, 255], 0), "{:?}", px(&pixels, 200, 150));
    assert!(near(px(&pixels, 200, 101), [255, 0, 0], 2), "{:?}", px(&pixels, 200, 101));
    assert!(near(px(&pixels, 200, 110), [0, 0, 255], 0), "{:?}", px(&pixels, 200, 110));
    assert!(near(px(&pixels, 101, 101), [0, 0, 0], 0), "{:?}", px(&pixels, 101, 101));

    // B: filled from 12 to 3 o'clock on the ring, empty elsewhere and in
    // the hole (centre (550, 150), ring between radii 40 and 50).
    assert!(near(px(&pixels, 582, 118), [255, 255, 255], 2), "{:?}", px(&pixels, 582, 118));
    assert!(near(px(&pixels, 518, 182), [0, 0, 0], 0), "{:?}", px(&pixels, 518, 182));
    assert!(near(px(&pixels, 550, 150), [0, 0, 0], 0), "{:?}", px(&pixels, 550, 150));

    // C: red at the top, green at the bottom, half-way in the middle.
    assert!(near(px(&pixels, 850, 100), [255, 0, 0], 3), "{:?}", px(&pixels, 850, 100));
    assert!(near(px(&pixels, 850, 199), [0, 255, 0], 3), "{:?}", px(&pixels, 850, 199));
    assert!(near(px(&pixels, 850, 150), [128, 128, 0], 3), "{:?}", px(&pixels, 850, 150));

    // D: pixel 1089's centre is 10.5 px outside the box, so the glow is at
    // (1 − 10.5 / 20)² · 255 = 57.5; nothing at 30 px; full strength inside.
    assert!(near(px(&pixels, 1089, 150), [58, 58, 58], 1), "{:?}", px(&pixels, 1089, 150));
    assert!(near(px(&pixels, 1069, 150), [0, 0, 0], 0), "{:?}", px(&pixels, 1069, 150));
    assert!(near(px(&pixels, 1150, 150), [255, 255, 255], 0), "{:?}", px(&pixels, 1150, 150));
}

/// The framework's two-pass gaussian on the CPU: samples between texel
/// pairs (offset i − 0.5, weight doubled), clamp-to-edge, 8-bit storage
/// between passes.
fn cpu_blur(src: &[f64], size: usize, sigma: f32, radius: u32, horizontal: bool) -> Vec<f64> {
    let gauss = |x: f64| 0.39894 * (-0.5 * x * x / f64::from(sigma * sigma)).exp() / f64::from(sigma);
    let at = |x: i64, y: i64| src[y.clamp(0, size as i64 - 1) as usize * size + x.clamp(0, size as i64 - 1) as usize];
    let mut out = vec![0.0; size * size];
    for y in 0..size as i64 {
        for x in 0..size as i64 {
            let tap = |offset: i64| if horizontal { at(x + offset, y) } else { at(x, y + offset) };
            let mut sum = tap(0) * gauss(0.0);
            let mut total = gauss(0.0);
            let mut i = 2;
            while i <= 200 {
                let factor = gauss(i as f64 - 0.5) * 2.0;
                total += 2.0 * factor;
                // Half-way between texels i − 1 and i on each side.
                sum += (tap(i - 1) + tap(i)) / 2.0 * factor + (tap(1 - i) + tap(-i)) / 2.0 * factor;
                if i >= radius as i64 {
                    break;
                }
                i += 2;
            }
            out[y as usize * size + x as usize] = (sum / total * 255.0).round() / 255.0;
        }
    }
    out
}

#[test]
fn blur_layers_match_the_framework_gaussian() {
    const SLOT: u32 = 1_000_000;
    // A 200×200 framebuffer at (400, 400) holding a white 100×100 square on
    // opaque black, blurred with sigma 5, drawn back 1:1.
    let layer = BlurLayer {
        rect: [400.0, 400.0, 200.0, 200.0],
        scale: 1.0,
        sigma: [5.0, 5.0],
        rotation: 0.0,
        clear: [0.0, 0.0, 0.0, 1.0],
        quads: vec![Quad::new(SLOT_WHITE, Affine::rect(450.0, 450.0, 100.0, 100.0))],
        slot: SLOT,
    };
    let pixels = render(&[Quad::new(SLOT, Affine::rect(400.0, 400.0, 200.0, 200.0))], &[layer]);

    let size = 200;
    let square: Vec<f64> = (0..size * size)
        .map(|i| if (50..150).contains(&(i % size)) && (50..150).contains(&(i / size)) { 1.0 } else { 0.0 })
        .collect();
    let radius = kernel_size(5.0);
    let expected = cpu_blur(&cpu_blur(&square, size, 5.0, radius, true), size, 5.0, radius, false);
    let mut worst = 0u8;
    for y in (0..size).step_by(3) {
        for x in (0..size).step_by(3) {
            let want = (expected[y * size + x] * 255.0).round() as u8;
            let got = px(&pixels, 400 + x, 400 + y)[0];
            worst = worst.max(got.abs_diff(want));
        }
    }
    assert!(worst <= 2, "largest difference from the CPU model: {worst}/255");
    // The edge itself is about half way; corners and centre are untouched.
    assert!((110..=145).contains(&px(&pixels, 500, 450)[0]), "{:?}", px(&pixels, 500, 450));
    assert_eq!(px(&pixels, 500, 500), [255, 255, 255]);
    assert_eq!(px(&pixels, 405, 405), [0, 0, 0]);
}

#[test]
fn triangle_outlines_are_drawn_inside_their_edges() {
    // Side 200 px (height 173.2), outline 0.05 of the side = 10 px.
    let triangle = Quad {
        shape: Shape::TriangleBorder { thickness: 0.05, texel_size: 1.5 / 200.0 },
        ..Quad::new(SLOT_WHITE, Affine::rect(1300.0, 500.0, 200.0, 173.2))
    };
    let pixels = render(&[triangle], &[]);
    // 5 px above the base: on the outline.
    assert_eq!(px(&pixels, 1400, 668), [255, 255, 255]);
    // The centroid is ~58 px from every edge: hollow.
    assert_eq!(px(&pixels, 1400, 615), [0, 0, 0]);
    // Left of the apex: outside the triangle.
    assert_eq!(px(&pixels, 1310, 510), [0, 0, 0]);
    // 15 px above the base: past the outline.
    assert_eq!(px(&pixels, 1400, 658), [0, 0, 0]);
}
