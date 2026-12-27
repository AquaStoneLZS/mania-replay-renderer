//! The desktop dialog and both native entry points accept the same sizes.

use std::{collections::HashMap, sync::LazyLock};

use crate::render::AspectRatio;

static PRESETS: LazyLock<HashMap<AspectRatio, Vec<u32>>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../src/video-presets.json")).expect("bundled video presets")
});

/// Frames are rendered at the encoded size unless supersampling is requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSettings {
    pub aspect: AspectRatio,
    pub height: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub full_power: bool,
    pub supersample: bool,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self { aspect: Default::default(), height: 1080, fps: 60, bitrate_mbps: 12, full_power: false, supersample: false }
    }
}

impl VideoSettings {
    pub fn new(height: u32, fps: u32, bitrate_mbps: u32) -> Result<Self, String> {
        Self::from_size(height.saturating_mul(16) / 9, height, fps, bitrate_mbps)
    }

    pub fn from_size(width: u32, height: u32, fps: u32, bitrate_mbps: u32) -> Result<Self, String> {
        let aspect = AspectRatio::from_size(width, height)
            .ok_or_else(|| format!("unsupported resolution: {width}x{height}"))?;
        Self::for_aspect(aspect, height, fps, bitrate_mbps)
    }

    pub fn for_aspect(aspect: AspectRatio, height: u32, fps: u32, bitrate_mbps: u32) -> Result<Self, String> {
        if !PRESETS.get(&aspect).is_some_and(|heights| heights.contains(&height)) {
            let width = u64::from(height) * u64::from(aspect.width()) / 1080;
            return Err(format!("unsupported resolution: {width}x{height}"));
        }
        if !(1..=240).contains(&fps) {
            return Err(format!("frame rate must be 1–240 fps, got {fps}"));
        }
        if !(1..=200).contains(&bitrate_mbps) {
            return Err(format!("video bitrate must be 1–200 Mbps, got {bitrate_mbps}"));
        }
        Ok(Self { aspect, height, fps, bitrate_mbps, ..Self::default() })
    }

    /// Output frame size in square pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.height * self.aspect.width() / 1080, self.height)
    }

    /// Supersampling uses the 1080-high virtual canvas for smaller outputs.
    pub fn render_scale(&self) -> f32 {
        let render_height = if self.supersample { self.height.max(1080) } else { self.height };
        render_height as f32 / 1080.0
    }
}
