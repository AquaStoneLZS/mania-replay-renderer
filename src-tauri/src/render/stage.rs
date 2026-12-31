//! Ordered stable playfield operations. Backends consume borrowed frames
//! immediately, without allocating a second sprite list.

use super::{FrameParams, PLAYFIELD_H, StageGeometry, masks::Mask};
use crate::judge::NoteData;
use crate::skin::{ElementKind, ManiaLayout};
use std::collections::HashSet;

pub(crate) struct Image<'a, T> {
    pub texture: &'a T,
    pub width: u32,
    pub height: u32,
    pub is2x: bool,
    pub paints: bool,
    pub fallback: [u8; 4],
}

impl<T> Image<'_, T> {
    fn density(&self) -> f32 {
        if self.is2x { 2.0 } else { 1.0 }
    }

    fn visible(&self) -> bool {
        self.paints && self.width > 0 && self.height > 0
    }
}

pub(crate) enum Op<'a, T> {
    Block([u8; 4], [f32; 4]),
    Texture(&'a T, [f32; 4], bool),
    ColumnLight(&'a T, [f32; 4], f32),
    Glow(&'a T, [f32; 4], f32),
    Warnings,
    Notes,
    Cover(Mask),
    Hud(Option<Mask>),
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn walk<'a, T: 'a>(
    layout: &ManiaLayout,
    geometry: &StageGeometry,
    columns: &[f32],
    p: &FrameParams,
    notes: &NoteData,
    held: &HashSet<(usize, usize)>,
    reheld: &HashSet<(usize, usize)>,
    full: bool,
    frame: impl Fn(&ElementKind, f32) -> Option<Image<'a, T>>,
    mut paint: impl FnMut(Op<'a, T>),
) {
    let scale = geometry.scale;
    let top = |y, height| geometry.top(y, height, layout.upside_down);
    let width = |k: usize| geometry.widths[k] * scale;
    let pressed = |k: usize| p.pressed & (1 << k) != 0;
    if full && let Some(light) = frame(&ElementKind::StageLight, p.now_ms).filter(Image::visible) {
        // lazer 源码: osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyColumnBackground.cs.
        // Squash towards LightPosition as the column fades on release.
        let height = light.height as f32 / light.density() / 1.6 * scale;
        let bottom = layout.light_position * scale;
        for (k, &x) in columns.iter().enumerate() {
            let alpha = if pressed(k) {
                1.0
            } else if let Some(&t) = p.light_fx.since_key_release_ms.get(k).filter(|&&t| t < 250.0) {
                1.0 - t / 250.0
            } else {
                continue;
            };
            let h = height * alpha;
            if h >= 0.5 {
                paint(Op::ColumnLight(light.texture, [x, top(bottom - h, h), width(k), h], alpha));
            }
        }
    }
    if !notes.barlines.is_empty() {
        let height = (layout.barline_height / 1.6 * scale).max(1.0);
        let hit = layout.hit_position;
        let speed = p.scroll_px_per_ms;
        let dist = |t| notes.scroll.dist_between(f64::from(p.now_ms), t);
        let first = notes.barlines.partition_point(|&t| {
            dist(t) * f64::from(speed)
                < f64::from(hit) - f64::from(p.canvas_h) / f64::from(scale) - f64::from(height)
        });
        let last = columns.len() - 1;
        let span = columns[last] + width(last) - columns[0];
        for &t in &notes.barlines[first..] {
            let cy = (hit - dist(t) as f32 * speed) * scale;
            if cy < -height {
                break;
            }
            paint(Op::Block(layout.barline_colour, [columns[0], top(cy - height / 2.0, height), span, height]));
        }
    }
    if full {
        paint(Op::Warnings);
    }
    // osu 官方 wiki: Skinning/skin.ini, KeysUnderNotes. Both key states
    // preserve the image's native 768-space height, including padding.
    for under in [true, false] {
        if layout.keys_under_notes == under {
            for (k, &x) in columns.iter().enumerate() {
                let (kind, fallback) = if pressed(k) {
                    (ElementKind::KeyDown { column: k }, [80, 160, 255, 255])
                } else {
                    (ElementKind::Key { column: k }, [40, 40, 48, 255])
                };
                let image = frame(&kind, p.now_ms);
                let w = width(k);
                let bottom = PLAYFIELD_H * scale;
                match image {
                    Some(img) if img.visible() => {
                        let h = img.height as f32 / img.density() * (scale / 1.6);
                        let y = if layout.upside_down { 0.0 } else { bottom - h };
                        paint(Op::Texture(img.texture, [x, y, w, h], layout.key_flipped(k, pressed(k))));
                    }
                    Some(img) if !img.paints => {}
                    missing => paint(Op::Block(missing.map_or(fallback, |img| img.fallback), [x, top(bottom - w, w), w, w])),
                }
            }
        }
        if under {
            paint(Op::Notes);
            if full && let Some(mask) = p.masks.lanes(geometry, layout) {
                paint(Op::Cover(mask));
            }
        }
    }
    if full {
        if let Some(img) = frame(&ElementKind::StageBottom, p.now_ms).filter(Image::visible) {
            let dst = geometry.stage_bottom(img.width, img.height, img.is2x, layout.upside_down);
            paint(Op::Texture(img.texture, dst, false));
        }
        let mut holding = [false; crate::judge::MAX_KEYS];
        for &(_, k) in held.iter().chain(reheld) {
            if let Some(slot) = holding.get_mut(k) {
                *slot = true;
            }
        }
        for (k, &x) in columns.iter().enumerate() {
            let mut glow = |kind, elapsed, alpha, widths: &[f32]| {
                let Some(img) = frame(&kind, elapsed).filter(Image::visible) else { return };
                let units = img.width as f32 / img.density();
                let w = layout.light_draw_units(units, widths.get(k).copied().unwrap_or(0.0), k) * scale;
                let h = w * (img.height as f32 / img.width as f32);
                let left = x + width(k) / 2.0 - w / 2.0;
                let y = top(layout.hit_position * scale, 0.0) - h / 2.0;
                paint(Op::Glow(img.texture, [left, y, w, h], alpha));
            };
            if let Some(&t) = p.hit_elapsed_ms.get(k).filter(|&&t| t < 200.0) {
                let alpha = ((t / 80.0).min(1.0) * ((200.0 - t) / 120.0).min(1.0)).clamp(0.0, 1.0);
                glow(ElementKind::LightingN, t, alpha, &layout.lighting_n_width);
            }
            // Freeze the frame on release. A re-grab starts a fresh fade-in.
            let start = p.light_fx.since_hold_start_ms.get(k).copied().unwrap_or(f32::MAX);
            let release = p.light_fx.since_hold_release_ms.get(k).copied().unwrap_or(f32::MAX);
            if holding[k] && start.is_finite() {
                glow(ElementKind::LightingL, start, (start / 80.0).clamp(0.0, 1.0), &layout.lighting_l_width);
            } else if release < 120.0 && start.is_finite() {
                glow(ElementKind::LightingL, (start - release).max(0.0), 1.0 - release / 120.0, &layout.lighting_l_width);
            }
        }
    }
    // The GPU HUD places its health bar under FL. CPU supports the mask alone.
    if full || p.hub.is_some() {
        paint(Op::Hud(p.masks.flashlight(p.canvas_w, p.canvas_h)));
    }
}
