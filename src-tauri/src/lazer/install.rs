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

// The desktop app can override the data location. The resource DLLs
// still come from the installed app, and CLI tools keep auto-detection.
static DATA_OVERRIDE: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

pub(crate) fn set_data_override(path: Option<PathBuf>) {
    *DATA_OVERRIDE.write().unwrap_or_else(|e| e.into_inner()) = path;
}

pub fn data_root() -> Option<PathBuf> {
    let manual = DATA_OVERRIDE.read().unwrap_or_else(|e| e.into_inner()).clone();
    manual.or_else(detect_data_root)
}

pub(crate) fn resolve_data_dir(picked: &Path) -> Option<&Path> {
    picked.ancestors().take(4).find(|dir| dir.join("client.realm").is_file())
}

/// Where lazer stores its data, including before its first run.
pub(crate) fn detect_data_root() -> Option<PathBuf> {
    let default = PathBuf::from(std::env::var_os("APPDATA")?).join("osu");
    let custom = std::fs::read_to_string(default.join("storage.ini")).ok().and_then(|ini| {
        ini.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "FullPath" && !value.trim().is_empty()).then(|| PathBuf::from(value.trim()))
        })
    });
    Some(custom.unwrap_or(default))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_picker_recognizes_the_database_parent_and_keeps_app_files_separate() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp")
            .join(format!("lazer-directory-{}", std::process::id()));
        let child = root.join("files/a/b");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(root.join(RESOURCES_DLL), []).unwrap();
        assert_eq!(resolve_data_dir(&root), None);
        std::fs::write(root.join("client.realm"), []).unwrap();
        assert_eq!(resolve_data_dir(&child), Some(root.as_path()));
        assert_eq!(resolve_data_dir(&root), Some(root.as_path()));
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// The installed version from the installer's `sq.version` manifest,
/// e.g. `2026.1117.0-lazer`.
pub fn version(app_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(app_dir.join("sq.version")).ok()?;
    let start = text.find("<version>")? + "<version>".len();
    let end = start + text[start..].find("</version>")?;
    Some(text[start..end].trim().to_string())
}
