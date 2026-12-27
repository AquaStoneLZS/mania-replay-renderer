//! Stable lane positions shared by the static layer and both frame painters.

use super::{FrameParams, PLAYFIELD_H, PLAYFIELD_W, stage_origin_x};
use crate::skin::ManiaLayout;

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

    pub fn pixel_x(&self, offset: f32) -> f32 {
        self.origin_x + (self.stage_x + offset) * self.scale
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
