//! Read the client's gameplay aspect and skin texture preference together.

use crate::lazer::{install, localisation};
use crate::skin::TextureMode;
use std::path::Path;

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameDisplay {
    aspect: Option<&'static str>,
    texture_mode: TextureMode,
}

pub(crate) fn detect(
    mode: &str,
    osu_path: Option<&Path>,
    display: impl FnOnce(usize) -> Option<(u32, u32)>,
) -> GameDisplay {
    match mode {
        "stable" => osu_path.and_then(super::osu_path::user_cfg)
            .map(|cfg| stable(&cfg)).unwrap_or_default(),
        "lazer" => {
            let aspect = install::app_dir().and_then(|_| {
                let framework = localisation::framework_ini()?;
                let game = std::fs::read_to_string(install::data_root()?.join("game.ini")).ok()?;
                lazer_aspect(&framework, &game, display)
            });
            GameDisplay { aspect, texture_mode: TextureMode::Hd }
        }
        _ => GameDisplay::default(),
    }
}

fn setting<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.trim_start_matches('\u{feff}').lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == name).then(|| value.trim())
    })
}

// Allow rounded window sizes such as 1366x768 only at detection time.
fn aspect(w: f64, h: f64) -> Option<&'static str> {
    let ratio = w / h;
    [(16.0 / 9.0, "16:9"), (1.6, "16:10"), (4.0 / 3.0, "4:3")]
        .into_iter()
        .find_map(|(target, label)| ((ratio / target - 1.0).abs() <= 0.01).then_some(label))
}

fn stable(cfg: &str) -> GameDisplay {
    let size = |w, h| Some((setting(cfg, w)?.parse::<u32>().ok()?, setting(cfg, h)?.parse::<u32>().ok()?));
    let active = match setting(cfg, "Fullscreen") {
        Some("1" | "True") => size("WidthFullscreen", "HeightFullscreen").or_else(|| size("Width", "Height")),
        Some("0" | "False") | None => size("Width", "Height"),
        _ => None,
    }.filter(|&(w, h)| w > 0 && h > 0);
    // osu 官方 wiki: Skinning/FAQ (HD images), Client/Program_files/User_configuration_file.
    // The SD override wins even if the other flag is set or the resolution is missing.
    let enabled = |key| setting(cfg, key).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let texture_mode = if enabled("LowResolution")
        || (!enabled("HighResolution") && active.is_some_and(|(_, h)| h < 800))
    {
        TextureMode::SdStrict
    } else {
        TextureMode::Hd
    };
    GameDisplay { aspect: active.and_then(|(w, h)| aspect(w.into(), h.into())), texture_mode }
}

// lazer 源码 (2026.1117.0-lazer): osu.Framework/Configuration/FrameworkConfigManager.cs,
// osu.Game/Configuration/OsuConfigManager.cs, osu.Game/Graphics/Containers/ScalingContainer.cs,
// osu.Game/OsuGame.cs and osu.Game/Screens/Play/Player.cs.
fn lazer_aspect(
    framework: &str,
    game: &str,
    display: impl FnOnce(usize) -> Option<(u32, u32)>,
) -> Option<&'static str> {
    let size = |key| {
        let (w, h) = setting(framework, key)?.split_once('x')?;
        Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?))
    };
    let screen = || {
        let device = setting(framework, "LastDisplayDevice").unwrap_or("First");
        let index = ["First", "Second", "Third", "Fourth", "Fifth", "Sixth"].iter().position(|&d| d == device)?;
        display(index)
    };
    let (w, h) = match setting(framework, "WindowMode")? {
        "Windowed" => size("WindowedSize")?,
        "Borderless" => screen()?,
        "Fullscreen" => match size("SizeFullscreen")? {
            (9999, 9999) => screen()?,
            resolution => resolution,
        },
        _ => return None,
    };
    let scale = |key| {
        let value = setting(game, key).unwrap_or("0.8").parse::<f64>().ok()?;
        (0.2..=1.0).contains(&value).then_some(value)
    };
    match setting(game, "Scaling").unwrap_or("Off") {
        "Off" => aspect(w.into(), h.into()),
        "Everything" | "ExcludeOverlays" | "Gameplay" => {
            aspect(w as f64 * scale("ScalingSizeX")?, h as f64 * scale("ScalingSizeY")?)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_uses_the_active_resolution_without_letterbox_borders() {
        let sizes = "Width = 1280\r\nHeight = 800\nWidthFullscreen=1024\nHeightFullscreen=768";
        assert_eq!(stable(&format!("\u{feff}Fullscreen = 0\n{sizes}")).aspect, Some("16:10"));
        assert_eq!(stable(&format!("Fullscreen=1\nLetterboxing=1\n{sizes}")).aspect, Some("4:3"));
        assert_eq!(stable("Fullscreen=1\nWidth=1366\nHeight=768").aspect, Some("16:9"));
        assert_eq!(stable("Width=1920\nHeight=0").aspect, None);
        assert_eq!(stable("Width=1280\nHeight=1024").aspect, None);
        assert_eq!(stable("Width=1024\nHeightFullscreen=768").aspect, None);
    }

    #[test]
    fn stable_texture_mode_uses_game_height_and_respects_explicit_overrides() {
        use TextureMode::{Hd, SdStrict};
        let sizes = "Width=1280\nHeight=800\nWidthFullscreen=1024\nHeightFullscreen=768";
        assert_eq!(stable(sizes).texture_mode, Hd);
        assert_eq!(stable(&format!("Fullscreen=1\n{sizes}")).texture_mode, SdStrict);
        assert_eq!(stable("Width=1280\nHeight=799").texture_mode, SdStrict);
        assert_eq!(stable("Width=1280\nHeight=720\nHighResolution=1").texture_mode, Hd);
        assert_eq!(stable("LowResolution=True\nHighResolution=1").texture_mode, SdStrict);
        assert_eq!(stable("LowResolution=1\nWidth=1920\nHeight=1080").texture_mode, SdStrict);
        assert_eq!(stable("Width=1920\nHeight=0").texture_mode, Hd);
        assert_eq!(stable("").texture_mode, Hd);
        let detected = serde_json::to_value(stable("Width=1280\nHeight=720")).unwrap();
        assert_eq!(detected, serde_json::json!({ "aspect": "16:9", "textureMode": "sd-strict" }));
    }

    #[test]
    fn lazer_uses_window_or_fullscreen_size_before_applying_scaling() {
        let sizes = "WindowedSize = 1024x768\nSizeFullscreen = 1920x1200";
        let windowed = format!("WindowMode=Windowed\n{sizes}");
        let fullscreen = format!("WindowMode=Fullscreen\n{sizes}");
        let off = "Scaling=Off\nScalingSizeX=0.75\nUIScale=1.5";
        assert_eq!(lazer_aspect(&windowed, off, |_| panic!()), Some("4:3"));
        assert_eq!(lazer_aspect(&fullscreen, "", |_| panic!()), Some("16:10"));
        assert_eq!(lazer_aspect(&fullscreen, "Scaling=Gameplay\nScalingSizeY=0.96", |_| None), Some("4:3"));
    }

    #[test]
    fn lazer_scales_the_selected_physical_display_for_gameplay() {
        let borderless = "WindowMode=Borderless\nLastDisplayDevice=Second\nWindowedSize=1024x768";
        let screen = |index| (index == 1).then_some((2560, 1600));
        for mode in ["Everything", "ExcludeOverlays", "Gameplay"] {
            let game = format!("Scaling={mode}\nScalingSizeX=1.0\nScalingSizeY=0.9\nScalingPositionX=0");
            assert_eq!(lazer_aspect(borderless, &game, screen), Some("16:9"));
        }
        assert_eq!(lazer_aspect(borderless, "", screen), Some("16:10"));
        let native = "WindowMode=Fullscreen\nSizeFullscreen=9999x9999";
        assert_eq!(lazer_aspect(native, "", |i| (i == 0).then_some((1600, 1200))), Some("4:3"));
    }

    #[test]
    fn missing_and_unsupported_game_sizes_are_not_guessed() {
        let wide = "WindowMode=Windowed\nWindowedSize=3440x1440";
        for ini in [wide, "WindowMode=Borderless", "WindowMode=Windowed\nWindowedSize=0x0", ""] {
            assert_eq!(lazer_aspect(ini, "", |_| None), None);
        }
        let window = "WindowMode=Windowed\nWindowedSize=1600x1200";
        assert_eq!(lazer_aspect(window, "Scaling=Gameplay\nScalingSizeX=NaN", |_| None), None);
    }
}
