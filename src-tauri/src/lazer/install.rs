//! Locating the local osu!lazer install.

use std::path::{Path, PathBuf};

/// The assembly holding lazer's embedded textures, samples and fonts.
pub const RESOURCES_DLL: &str = "osu.Game.Resources.dll";

/// The installed lazer app folder. The lazer installer keeps the live
/// version in `%LOCALAPPDATA%\osulazer\current`.
pub fn app_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("osulazer")
        .join("current");
    dir.join(RESOURCES_DLL).is_file().then_some(dir)
}

/// lazer's data folder (realm database and file store): `%APPDATA%\osu`,
/// or the `FullPath` that its `storage.ini` points to (lazer
/// `osu.Game/Configuration/StorageConfigManager.cs`, empty = default).
pub fn data_dir() -> Option<PathBuf> {
    data_root().filter(|dir| dir.join("client.realm").is_file())
}

/// Where lazer's data folder is, whether or not lazer has created its
/// database there yet (a fresh install before its first run).
pub fn data_root() -> Option<PathBuf> {
    let default = PathBuf::from(std::env::var_os("APPDATA")?).join("osu");
    let custom = std::fs::read_to_string(default.join("storage.ini")).ok().and_then(|ini| {
        ini.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "FullPath" && !value.trim().is_empty()).then(|| PathBuf::from(value.trim()))
        })
    });
    Some(custom.unwrap_or(default))
}

/// The installed version from the installer's `sq.version` manifest,
/// e.g. `2026.1117.0-lazer`.
pub fn version(app_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(app_dir.join("sq.version")).ok()?;
    let start = text.find("<version>")? + "<version>".len();
    let end = start + text[start..].find("</version>")?;
    Some(text[start..end].trim().to_string())
}
