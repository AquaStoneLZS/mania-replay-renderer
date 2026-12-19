//! Resolve the PlayerLoader (L4.2) from the local installation: the
//! metadata display's text, the disclaimers and the player settings'
//! values.
//!
//! Lazer source: osu.Game/Screens/Play/PlayerLoader.cs, BeatmapMetadataDisplay.cs,
//! osu.Game/Screens/Play/PlayerSettings/{VisualSettings,AudioSettings,InputSettings,
//! BeatmapOffsetControl}.cs, osu.Game/Configuration/OsuConfigManager.cs (defaults and
//! ranges) and osu.Game/Localisation/{PlayerSettingsOverlay,GameplaySettings,
//! GraphicsSettings,SkinSettings,BeatmapOffsetControl,MouseSettings,PlayerLoader,
//! Common}Strings.cs.

use super::{Assets, Library, ResourceDll, Settings};
use crate::lazer_play::{
    replay_overlay::ReplaySpec,
    select::{loader::{Disclaimer, Group, LoaderSpec, Setting}, spec::status},
};

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve(
    library: &Library, beatmap: usize, settings: &Settings, overlay: Option<&ReplaySpec>, beatmap_offset: f64,
    epilepsy: bool, unicode: bool, tr: &impl Fn(&str, &str) -> String, assets: &mut Assets<'_>, dll: Option<&ResourceDll>,
) -> LoaderSpec {
    let own = &library.beatmaps[beatmap];
    let metadata = &own.metadata;
    let pick = |unicode_text: &str, text: &str| {
        if unicode && !unicode_text.is_empty() { unicode_text.to_string() } else { text.to_string() }
    };
    let key = |prefix: &str, key: &str, fallback: &str| tr(&format!("osu.Game.Resources.Localisation.{prefix}:{key}"), fallback);
    let dash = |s: &str| if s.is_empty() { "-".to_string() } else { s.to_string() };

    let mut disclaimers = Vec::new();
    if epilepsy {
        disclaimers.push(Disclaimer {
            title: key("PlayerLoader", "epilepsy_warning_title", "This beatmap contains scenes with rapidly flashing colours"),
            content: key("PlayerLoader", "epilepsy_warning_content", "Please take caution if you are affected by epilepsy."),
            visible: settings.show_storyboard,
        });
    }
    // `api.ScoreProcessingNoticeUrl` is empty offline.
    match own.status {
        status::LOVED => disclaimers.push(Disclaimer {
            title: key("PlayerLoader", "loved_beatmap_disclaimer_title", "This beatmap is loved"),
            content: key("PlayerLoader", "loved_beatmap_disclaimer_content", "No performance points will be awarded.\nLeaderboards may be reset."),
            visible: true,
        }),
        status::QUALIFIED => disclaimers.push(Disclaimer {
            title: key("PlayerLoader", "qualified_beatmap_disclaimer_title", "This beatmap is qualified"),
            content: key("PlayerLoader", "qualified_beatmap_disclaimer_content",
                "No performance points will be awarded.\nLeaderboards will be reset when the beatmap is ranked."),
            visible: true,
        }),
        _ => {}
    }

    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let slider = |label: String, value: f64, min: f64, max: f64, default: f64| Setting {
        label, slider: true, value: ((value - min) / (max - min)).clamp(0.0, 1.0) as f32, changed: !near(value, default),
    };
    let checkbox = |label: String, value: bool, default: bool| Setting {
        label, slider: false, value: if value { 1.0 } else { 0.0 }, changed: value != default,
    };
    let groups = vec![
        Group {
            title: key("PlaybackSettings", "visual_settings_title", "Visual Settings"),
            items: vec![
                slider(key("GameplaySettings", "dim", "Background dim"), settings.dim_level, 0.0, 1.0, 0.7),
                slider(key("GameplaySettings", "blur", "Background blur"), settings.blur_level, 0.0, 1.0, 0.0),
                checkbox(key("GraphicsSettings", "storyboard_video", "Storyboard / video"), settings.show_storyboard, true),
                checkbox(key("SkinSettings", "beatmap_skins", "Beatmap skins"), settings.beatmap_skins, true),
                checkbox(key("SkinSettings", "beatmap_colours", "Beatmap colours"), settings.beatmap_colours, true),
                slider(key("GraphicsSettings", "combo_colour_normalisation", "Combo colour normalisation"),
                    settings.combo_colour_normalisation, 0.0, 1.0, 0.2),
            ],
        },
        Group {
            title: key("PlaybackSettings", "audio_settings_title", "Audio Settings"),
            items: vec![
                checkbox(key("SkinSettings", "beatmap_hitsounds", "Beatmap hitsounds"), settings.beatmap_hitsounds, true),
                slider(key("SkinSettings", "hitsound_volume", "Hitsound volume"), settings.hitsound_volume, 0.0, 1.0, 0.6),
                // `BeatmapOffsetControl.Current`: −50 to 50. No reference
                // score this session, so no graph or calibration.
                slider(key("BeatmapOffsetControl", "beatmap_offset", "Audio offset (this beatmap)"), beatmap_offset, -50.0, 50.0, 0.0),
            ],
        },
        Group {
            title: key("PlaybackSettings", "input_settings_title", "Input Settings"),
            items: vec![checkbox(key("MouseSettings", "disable_clicks", "Disable clicks during gameplay"), settings.mouse_disable_buttons, false)],
        },
    ];
    let back_icon = dll.and_then(|dll| {
        let path = "Textures/Icons/LeftCircle.png";
        assets.add(format!("res:{path}"), 2.0, || dll.read(path).ok().flatten())
    });
    LoaderSpec {
        title: pick(&metadata.title_unicode, &metadata.title),
        artist: pick(&metadata.artist_unicode, &metadata.artist),
        difficulty: own.difficulty_name.clone(),
        stars: own.star_rating,
        source: [tr("osu.Game.Resources.Localisation.Web.Beatmapsets:show.info.source", "Source"), dash(&metadata.source)],
        mapper: [key("Common", "mapper", "Mapper"), dash(&metadata.author)],
        mods: overlay.map(|o| o.mods.clone()).unwrap_or_default(),
        disclaimers,
        groups,
        back: key("Common", "back", "Back").to_lowercase(),
        back_icon,
    }
}

/// `[General] EpilepsyWarning: 1`.
pub fn epilepsy_warning(chart_text: &str) -> bool {
    let mut general = false;
    for line in chart_text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            general = line == "[General]";
        } else if general {
            if let Some((key, value)) = line.split_once(':') {
                if key.trim() == "EpilepsyWarning" {
                    return value.trim() == "1";
                }
            }
        }
    }
    false
}
