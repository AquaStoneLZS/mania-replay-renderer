//! Spatial masks for stable gameplay, evaluated in the target canvas space.
//! osu 官方 wiki: Gameplay/Game_modifier/{Hidden,Fade_In,Flashlight}.
//! Gradient dimensions are relative to screen height, independent of skin density.

use super::{PLAYFIELD_H, StageGeometry};
use crate::gpu::{MASK_MARK, SLOT_WHITE, Sprite, SpriteBlend};
use crate::mods::{ReplayMods, bits};
use crate::skin::ManiaLayout;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StageMasks {
    pub mods: ReplayMods,
    /// Fully obscured lane height in the 768-high reference space.
    pub height: f32,
    pub opacity: f32,
}

/// A black overlay with a vertical ramp. FL uses the absolute distance
/// from its centre, HD and FI use the signed distance along the scroll.
pub(crate) struct Mask {
    rect: [f32; 4],
    top: f32,
    bottom: f32,
    curve: f32,
    opacity: f32,
}

impl StageMasks {
    pub(crate) fn lanes(self, geometry: &StageGeometry, layout: &ManiaLayout) -> Option<Mask> {
        if self.opacity <= 0.0 || !self.mods.has(bits::HIDDEN | bits::FADE_IN) {
            return None;
        }
        let screen = PLAYFIELD_H * geometry.scale;
        let hidden = self.mods.has(bits::HIDDEN);
        let span = if hidden {
            layout.hit_position as f32 * geometry.scale
        } else {
            screen
        };
        let (top, bottom) = if layout.upside_down {
            (screen - span, screen)
        } else {
            (0.0, span)
        };
        // The fully black part ends at the hit line
        // for HD and starts at the entry edge for FI. The fade extends
        // about 23% of the canvas beyond the solid part.
        let edge = 1.0 + self.height / (768.0 * 0.23);
        let far = edge - span / (screen * 0.23);
        let (a, b) = if hidden ^ layout.upside_down {
            (far, edge)
        } else {
            (edge, far)
        };
        Some(Mask {
            rect: [
                geometry.pixel_x(0.0),
                top,
                geometry.total_w * geometry.scale,
                bottom - top,
            ],
            top: a,
            bottom: b,
            curve: 0.35,
            opacity: self.opacity,
        })
    }

    pub(crate) fn flashlight(self, width: u32, height: u32) -> Option<Mask> {
        // The aperture spans the scene, including
        // the background. Its brightest row is slightly above mid-screen.
        self.mods.has(bits::FLASHLIGHT).then_some(Mask {
            rect: [0.0, 0.0, width as f32, height as f32],
            top: -693.75 / 143.5,
            bottom: (1440.0 - 693.75) / 143.5,
            curve: -2.0 / 143.5,
            opacity: 1.0,
        })
    }
}

impl Mask {
    pub(crate) fn sprite(&self) -> Sprite {
        Sprite {
            tex: SLOT_WHITE,
            tint: [0.0, 0.0, 0.0, self.opacity],
            dst: self.rect,
            uv: [self.top, self.bottom, self.curve, MASK_MARK],
            angle: 0.0,
            mode: SpriteBlend::Normal,
        }
    }

    fn coverage(&self, y: f32) -> f32 {
        let t = self.top + (self.bottom - self.top) * ((y - self.rect[1]) / self.rect[3]);
        if self.curve < 0.0 {
            return (t.abs() + self.curve).clamp(0.0, 1.0);
        }
        let t = t.clamp(0.0, 1.0);
        let smooth = t * t * (3.0 - 2.0 * t);
        (t + self.curve * (smooth - t)) * self.opacity
    }

    pub(super) fn blend(&self, frame: &mut tiny_skia::Pixmap) {
        let [x, y, w, h] = self.rect;
        let stride = frame.width() as usize;
        let edge = |p: f32| ((p - 0.5).ceil() as usize).min(stride);
        let (left, right) = (edge(x), edge(x + w));
        if left >= right {
            return;
        }
        for (row, pixels) in frame.pixels_mut().chunks_exact_mut(stride).enumerate() {
            let centre = row as f32 + 0.5;
            if centre < y || centre >= y + h {
                continue;
            }
            let keep = ((1.0 - self.coverage(centre)) * 255.0).round() as u16;
            let band = &mut pixels[left..right];
            if keep == 0 {
                band.fill(tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, 255).unwrap());
            } else if keep < 255 {
                let dim = |c: u8| ((u16::from(c) * keep + 127) / 255) as u8;
                for pixel in band {
                    *pixel = tiny_skia::PremultipliedColorU8::from_rgba(
                        dim(pixel.red()),
                        dim(pixel.green()),
                        dim(pixel.blue()),
                        255,
                    )
                    .unwrap();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::FrameParams;

    fn lanes(mod_bit: u32, hit: f32, up: bool) -> Mask {
        let mut layout = ManiaLayout::default_for(4);
        layout.hit_position = hit;
        layout.upside_down = up;
        layout.column_width = vec![75.0];
        let p = FrameParams {
            now_ms: 0.0,
            scroll_px_per_ms: 1.0,
            canvas_w: 2560,
            canvas_h: 1440,
            stage_centered: true,
            stage_pan_x: 0.0,
            pressed: 0,
            hit_elapsed_ms: vec![],
            light_fx: Default::default(),
            masks: StageMasks {
                mods: ReplayMods(mod_bit),
                height: 238.0,
                opacity: 1.0,
            },
            hub: None,
            bg_brightness: 0.0,
        };
        let geometry = StageGeometry::new(&layout, &p, p.canvas_w, p.canvas_h);
        p.masks.lanes(&geometry, &layout).unwrap()
    }

    #[test]
    fn hidden_follows_the_hit_line_but_fade_in_starts_at_entry() {
        let hd = lanes(bits::HIDDEN, 460.0, false);
        assert_eq!(hd.rect, [830.0, 0.0, 900.0, 1380.0]);
        assert_eq!(hd.coverage(935.0), 1.0);
        assert!((hd.coverage(805.0) - 0.63).abs() < 0.02);
        assert_eq!(hd.coverage(590.0), 0.0);
        let raised = lanes(bits::HIDDEN, 400.0, false);
        assert!((raised.coverage(625.0) - hd.coverage(805.0)).abs() < 1e-5);
        for hit in [400.0, 460.0] {
            let fi = lanes(bits::FADE_IN, hit, false);
            assert_eq!(fi.coverage(445.0), 1.0);
            assert_eq!(fi.coverage(790.0), 0.0);
            for bit in [bits::HIDDEN, bits::FADE_IN] {
                let down = lanes(bit, hit, false);
                let up = lanes(bit, hit, true);
                assert!((up.coverage(840.0) - down.coverage(600.0)).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn lane_mask_clips_to_the_stage_and_breaks_reveal_the_frame() {
        let mut mask = lanes(bits::HIDDEN, 460.0, false);
        let mut canvas = tiny_skia::Pixmap::new(2560, 1440).unwrap();
        canvas.fill(tiny_skia::Color::WHITE);
        mask.opacity = 0.5;
        mask.blend(&mut canvas);
        for x in [830, 1729] {
            assert_eq!(canvas.pixel(x, 1100).unwrap().red(), 128);
            assert_eq!(canvas.pixel(x, 1380).unwrap().red(), 255);
        }
        for x in [829, 1730] {
            assert_eq!(canvas.pixel(x, 1100).unwrap().red(), 255);
        }
        assert!(StageMasks::default().flashlight(1920, 1080).is_none());
    }

    #[test]
    fn flashlight_dims_the_whole_scene_at_every_aspect() {
        let masks = StageMasks {
            mods: ReplayMods(bits::FLASHLIGHT),
            ..Default::default()
        };
        for (w, h) in [(2560, 1440), (960, 720), (1728, 1080)] {
            let mask = masks.flashlight(w, h).unwrap();
            assert_eq!(mask.rect, [0.0, 0.0, w as f32, h as f32]);
            let at = |y| mask.coverage(y * h as f32 / 1440.0);
            assert_eq!(at(540.0), 1.0);
            assert_eq!(at(694.0), 0.0);
            assert!((at(760.0) - 0.45).abs() < 0.01);
            assert_eq!(at(840.0), 1.0);
        }
    }
}
