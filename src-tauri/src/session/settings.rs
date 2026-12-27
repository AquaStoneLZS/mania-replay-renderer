//! One session configuration for WASM previews, queued exports and the CLI.

use serde::Deserialize;

use super::{RenderMode, RenderSession};
use crate::gpu::score_meter::Mode;
use crate::hub::ProgressBar;
use crate::intro::SkipMode;
use crate::render::AspectRatio;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StageLayout {
    pub follow_skin: bool,
    pub pan_x: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HudSettings {
    pub score_meter: Mode,
    pub score_meter_size: f32,
    pub progress_bar: ProgressBar,
    pub scoreboard: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderSettings {
    pub render_mode: RenderMode,
    pub score_mode: String,
    pub stage: StageLayout,
    pub hud: HudSettings,
    #[serde(deserialize_with = "read_skip")]
    pub skip: SkipMode,
}

fn read_skip<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<SkipMode, D::Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Skip { mode: String, at_ms: f64 }

    let skip = Skip::deserialize(deserializer)?;
    SkipMode::parse(&skip.mode, skip.at_ms).map_err(serde::de::Error::custom)
}

impl RenderSettings {
    /// Apply the settings known at construction. Preview resolves scroll,
    /// brightness and lane colours only when the new session becomes active.
    /// Offsets belong to the audio clock, not the judgement timeline.
    pub fn apply_to(&self, session: &mut RenderSession, aspect: AspectRatio) -> Result<(), String> {
        session.set_aspect_ratio(aspect);
        session.set_stage_layout(self.stage.follow_skin, self.stage.pan_x);
        session.set_render_mode(self.render_mode);
        session.set_score_mode(&self.score_mode)?;
        session.set_score_meter(self.hud.score_meter, self.hud.score_meter_size);
        session.set_progress_bar(self.hud.progress_bar);
        session.set_scoreboard(self.hud.scoreboard);
        session.set_skip_mode(self.skip);
        Ok(())
    }
}
