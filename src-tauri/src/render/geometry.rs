//! Stable lane positions shared by the static layer and both frame painters.

use super::{FrameParams, PLAYFIELD_H, PLAYFIELD_W, stage_origin_x};
use crate::skin::ManiaLayout;

/// The held head masks the body and the tail at its centre (lazer 源码,
/// osu.Game.Rulesets.Mania/Objects/Drawables/DrawableHoldNote.cs).
/// The seam overlap belongs only to the body. A dropped or missed hold
/// keeps falling, and a transparent head cannot conceal the join.
pub(crate) struct HoldSpan {
    pub body_top: f32,
    pub body_bottom: f32,
    pub tail_bottom: f32,
}

impl HoldSpan {
    pub fn new(head_y: f32, tail_y: f32, head_cover: Option<f32>, tail_cover: Option<f32>, pinned: bool) -> Self {
        let mask = head_cover.map(|height| head_y - height / 2.0);
        Self {
            body_top: tail_y - tail_cover.map_or(0.0, |h| h / 2.0 + 1.0),
            body_bottom: mask.map_or(head_y, |y| y + 1.0),
            tail_bottom: if pinned { mask.map_or(tail_y, |y| tail_y.min(y)) } else { tail_y },
        }
    }
}

pub(crate) struct StageGeometry {
    pub scale: f32,
    pub widths: Vec<f32>,
    pub total_w: f32,
    spacings: Vec<f32>,
    origin_x: f32,
    stage_x: f32,
}

impl StageGeometry {
    // Static textures use the output dimensions. The dynamic draw list
    // stays in the virtual frame even when exporting at higher resolution.
    pub fn new(layout: &ManiaLayout, p: &FrameParams, w: u32, h: u32) -> Self {
        let scale = h as f32 / PLAYFIELD_H;
        let origin_x = (w as f32 - PLAYFIELD_W * scale) / 2.0;
        let widths = layout.widths();
        let spacings = layout.spacings();
        let total_w = widths.iter().sum::<f32>() + spacings.iter().sum::<f32>();
        let stage_x = stage_origin_x(p.stage_centered, p.stage_pan_x, w, h, total_w, layout.column_start);
        Self { scale, widths, total_w, spacings, origin_x, stage_x }
    }

    /// Project a downscroll rectangle without changing the scroll clock.
    pub fn top(&self, y: f32, height: f32, up: bool) -> f32 {
        if up { PLAYFIELD_H * self.scale - (y + height) } else { y }
    }

    pub fn pixel_x(&self, offset: f32) -> f32 {
        self.origin_x + (self.stage_x + offset) * self.scale
    }

    // osu 官方 wiki (Skinning/osu!mania, mania-stage-bottom) and lazer 源码
    // osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyStageForeground.cs:
    // native 480-unit artwork, centred without stretching to the lanes.
    pub fn stage_bottom(&self, width: u32, height: u32, is2x: bool, upside_down: bool) -> [f32; 4] {
        let scale = if is2x { self.scale / 2.0 } else { self.scale };
        let (w, h) = (width as f32 * scale, height as f32 * scale);
        let x = self.pixel_x(self.total_w / 2.0) - w / 2.0;
        let y = if upside_down { 0.0 } else { PLAYFIELD_H * self.scale - h };
        [x, y, w, h]
    }

    // Accumulate in skin units and project each boundary independently.
    // Adding rounded pixel widths would make the last lanes drift.
    pub fn edges(&self) -> impl ExactSizeIterator<Item = (f32, f32)> + '_ {
        let mut x = self.stage_x;
        self.widths.iter().enumerate().map(move |(i, width)| {
            let left = self.origin_x + x * self.scale;
            x += width;
            let right = self.origin_x + x * self.scale;
            x += self.spacings.get(i).copied().unwrap_or(0.0);
            (left, right)
        })
    }

    pub fn column_positions(&self) -> Vec<f32> {
        self.edges().map(|(left, _)| left).collect()
    }
}
