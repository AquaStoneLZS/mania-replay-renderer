//! Read-only client mixer levels. Stable stores percentages (osu 官方 wiki,
//! Client/Program_files/User_configuration_file). Lazer uses unit gains
//! (osu-framework, osu.Framework/Configuration/FrameworkConfigManager.cs).
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Volumes {
    pub master: f32,
    pub music: f32,
    pub effect: f32,
}

impl Default for Volumes {
    fn default() -> Self {
        Self { master: 0.5, music: 1.0, effect: 0.25 }
    }
}

impl Volumes {
    pub fn stable(root: Option<&Path>) -> Self {
        root.and_then(super::osu_path::user_cfg).map(|ini| Self::parse(&ini, 100.0)).unwrap_or_default()
    }

    pub fn lazer() -> Self {
        crate::lazer::localisation::framework_ini().as_deref().map(Self::framework).unwrap_or_default()
    }

    pub(crate) fn framework(ini: &str) -> Self {
        Self::parse(ini, 1.0)
    }

    fn parse(ini: &str, scale: f32) -> Self {
        let mut levels = Self::default();
        for line in ini.trim_start_matches('\u{feff}').lines() {
            let Some((key, raw)) = line.split_once('=') else { continue };
            let value = match key.trim() {
                "VolumeUniversal" => &mut levels.master,
                "VolumeMusic" => &mut levels.music,
                "VolumeEffect" => &mut levels.effect,
                _ => continue,
            };
            if let Some(v) = raw.trim().parse::<f32>().ok().filter(|v| (0.0..=scale).contains(v)) {
                *value = v / scale;
            }
        }
        levels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clients_use_different_scales_and_fall_back_per_field() {
        let stable = Volumes::parse("\u{feff}VolumeUniversal = 42\r\nVolumeMusic=0\nVolumeEffect = 1", 100.0);
        assert_eq!(stable, Volumes { master: 0.42, music: 0.0, effect: 0.01 });
        assert_eq!(stable, Volumes::framework("VolumeUniversal=.42\nVolumeMusic=0\nVolumeEffect=.01"));
        assert_eq!(Volumes::framework("VolumeMusic = NaN\nVolumeEffect=2\nVolumeUniversal=-1"), Volumes::default());
        assert_eq!(Volumes::parse("VolumeEffect=0", 100.0), Volumes { effect: 0.0, ..Default::default() });
        assert_eq!(Volumes::stable(None), Volumes::default());
    }
}
