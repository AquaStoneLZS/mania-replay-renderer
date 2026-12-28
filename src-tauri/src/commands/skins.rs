//! Skin discovery and imports, file requests and UI sounds.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::run_blocking;
use crate::{lazer, shell, skin, wrap_err, wrap_ok};

mod folders;
pub(super) use folders::{Folders, stable_root};

pub(super) fn owned_skin_root(app: &AppHandle) -> Result<PathBuf, String> {
    let root = app.path().app_local_data_dir().map_err(|e| format!("no app data dir: {e}"))?.join("skins");
    super::storage::check_directory(&root, true, false).map_err(|_| "bad skin directory")?;
    Ok(root)
}

#[tauri::command]
pub(crate) fn skins_list(app: AppHandle, osu_path: String) -> Value {
    let folders = Folders::new(&app, stable_root(&osu_path));
    wrap_ok(json!({ "skins": folders.list(false) }))
}

#[tauri::command]
pub(crate) fn skin_ini_read(app: AppHandle, osu_path: String, skin_name: String) -> Value {
    let skin_dir = match Folders::new(&app, stable_root(&osu_path)).resolve(&skin_name) {
        Ok(dir) => dir,
        Err(e) => return wrap_err(&e),
    };
    let sections = shell::ini_reader::read_skin_ini(&skin_dir.to_string_lossy());
    wrap_ok(json!({ "sections": sections }))
}

/// Skin sound file for UI moments (results applause, osu 官方 wiki
/// "Skinning/Sounds": played on the ranking screen). Sounds are NOT part of
/// the wasm skin payload (the renderer never draws them) — this rides its
/// own command and returns the first candidate found in the highest skin of
/// the stack that has one, as base64, or nulls when none does (silent
/// degradation; the built-in default skin ships no sounds).
#[tauri::command]
pub(crate) async fn skin_sound_read(app: AppHandle, osu_path: String, skin_names: Vec<String>, names: Vec<String>) -> Value {
    run_blocking(move || read_sound(app, osu_path, skin_names, names)).await
}

fn read_sound(app: AppHandle, osu_path: String, skin_names: Vec<String>, names: Vec<String>) -> Value {
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    // The names come from our own frontend list; refuse separators anyway
    // so this can never read outside the skin directory.
    let names: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| !name.contains('\\') && !name.contains('/') && !name.contains(".."))
        .collect();
    let dirs = match Folders::new(&app, stable_root(&osu_path)).stack(&skin_names) {
        Ok(dirs) => dirs,
        Err(e) => return wrap_err(&e),
    };
    let found = skin::SkinStack::new(&dirs)
        .find_file(&names)
        .and_then(|(name, path)| Some((name, std::fs::read(path).ok()?)));
    match found {
        Some((name, bytes)) => wrap_ok(json!({ "name": name, "b64": engine.encode(bytes) })),
        None => wrap_ok(json!({ "name": null, "b64": null })),
    }
}

/// A lazer UI sample (the skip button's confirm sound) from the local
/// lazer install's resources, as base64; nulls when lazer is missing.
#[tauri::command]
pub(crate) fn lazer_sample_read(name: String) -> Value {
    use base64::Engine as _;
    match lazer::play::sample(&name) {
        Some(bytes) => wrap_ok(json!({ "b64": base64::engine::general_purpose::STANDARD.encode(bytes) })),
        None => wrap_ok(json!({ "b64": null })),
    }
}

/// lazer UI samples behind the interface's hover/click sounds
/// (`src/js/core/sfx.js`), names as lazer's `AudioManager.Samples` takes
/// them. The sample per control follows lazer 源码
/// `osu.Game/Graphics/UserInterface/HoverSampleSet.cs`,
/// `HoverClickSounds.cs` and the screens that play the rest.
const UI_SAMPLES: &[&str] = &[
    "UI/default-hover",
    "UI/default-select",
    "UI/button-hover",
    "UI/button-select",
    "UI/button-sidebar-hover",
    "UI/button-sidebar-select",
    "UI/tabselect-select",
    "UI/check-on",
    "UI/check-off",
    "UI/dropdown-open",
    "UI/dropdown-close",
    "UI/overlay-pop-in",
    "UI/overlay-pop-out",
    "UI/dialog-pop-in",
    "UI/dialog-pop-out",
    "UI/dialog-ok-select",
    "UI/dialog-cancel-select",
    "UI/notification-default",
    "UI/notification-done",
    "UI/notification-error",
    "SongSelect/select-expand",
    "SongSelect/confirm-selection",
    "Keyboard/key-press-1",
    "Keyboard/key-press-2",
    "Keyboard/key-press-3",
    "Keyboard/key-press-4",
    "Keyboard/key-delete",
];

/// Every `UI_SAMPLES` entry the local lazer install has, read with one
/// open of its resources: `{ samples: { name: base64 } }`, empty when lazer
/// is not installed (the interface then stays silent). Runs off the main
/// thread (opening the resources DLL takes a moment).
#[tauri::command]
pub(crate) async fn lazer_ui_samples() -> Value {
    run_blocking(|| {
        use base64::Engine as _;
        let mut samples = serde_json::Map::new();
        if let Some(dll) = lazer::play::resources() {
            for name in UI_SAMPLES {
                if let Some(bytes) = lazer::play::sample_from(&dll, name) {
                    samples.insert((*name).to_string(), json!(base64::engine::general_purpose::STANDARD.encode(bytes)));
                }
            }
        }
        wrap_ok(json!({ "samples": samples }))
    })
    .await
}

/// Only offer the stable destination for an available client. Recheck
/// the folder when the user confirms, without redirecting a stale choice.
#[tauri::command]
pub(crate) async fn inspect_skin_import(paths: Vec<PathBuf>, osu_path: String) -> Value {
    run_blocking(move || match shell::import::inspect_skin_packs(&paths) {
        Ok(names) => wrap_ok(json!({ "names": names, "stable": stable_root(&osu_path).is_some() })),
        Err(e) => wrap_err(&e),
    }).await
}

#[tauri::command]
pub(crate) async fn install_skin_import(
    app: AppHandle, paths: Vec<PathBuf>, osu_path: String, expected: Vec<String>, destination: String,
) -> Value {
    run_blocking(move || {
        let (root, owned) = match destination.as_str() {
            "renderer" => match owned_skin_root(&app) {
                Ok(dir) => (dir, true),
                Err(e) => return wrap_err(&e),
            },
            "stable" => match stable_root(&osu_path) {
                Some(dir) => (dir.join("Skins"), false),
                None => return wrap_err("stable skin destination unavailable"),
            },
            _ => return wrap_err("bad skin directory"),
        };
        match shell::import::install_skin_packs(&paths, &root, owned, &expected) {
            Ok(names) => {
                let ids: Vec<_> = names.into_iter().map(|name| {
                    if owned { format!("local:{name}") } else { name }
                }).collect();
                wrap_ok(json!({ "ids": ids }))
            }
            Err(e) => wrap_err(&e),
        }
    }).await
}

/// Traditional skin archives are routed to the destination picker before
/// extraction. Native lazer exports keep their skininfo.json import rules.
#[tauri::command]
pub(crate) async fn import_package(app: AppHandle, path: String, render_mode: Option<String>) -> Value {
    run_blocking(move || import_package_blocking(app, path, render_mode)).await
}

fn import_package_blocking(app: AppHandle, path: String, render_mode: Option<String>) -> Value {
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => return wrap_err(&format!("cannot read package: {e}")),
    };
    let stem = Path::new(&path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "pack".to_string());
    let ext = Path::new(&path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if ext == "7z" {
        return wrap_err(".7z is not supported — use .osz/.zip");
    }
    let kind = match ext.as_str() {
        "osz" => "chart",
        "osk" => "skin",
        "zip" => match shell::import::sniff_zip_kind(&bytes) {
            Ok(k) => k,
            Err(e) => return wrap_err(&e),
        },
        _ => return wrap_err("unsupported package type — use .osz/.osk/.zip"),
    };
    if kind == "skin" {
        let native = render_mode.as_deref() == Some("lazer")
            && zip::ZipArchive::new(std::io::Cursor::new(&bytes)).is_ok_and(|archive| {
                archive.file_names().any(|name| name.eq_ignore_ascii_case("skininfo.json"))
            });
        if !native {
            return wrap_ok(json!({ "kind": "traditional" }));
        }
        let name = Path::new(&path).file_name().map_or_else(|| stem.clone(), |n| n.to_string_lossy().into_owned());
        return match lazer_skin_store(&app).and_then(|store| {
            lazer::skin::import::import(&name, lazer::skin::import::zip_entries(&bytes)?, &store)
        }) {
            Ok(done) => wrap_ok(json!({
                "kind": "skin",
                "charts": 0,
                "lazerId": format!("import:{}", done.skin.id),
                "reused": done.reused,
            })),
            Err(e) => wrap_err(&e),
        };
    }
    let Ok(_guard) = super::storage::WRITE_LOCK.lock() else {
        return wrap_err("library: io");
    };
    let library_root = match super::storage::import_root(&app) {
        Ok(root) => root,
        Err(e) => return wrap_err(&e),
    };
    match shell::import::import_chart_pack(&bytes, &library_root, &stem) {
        Ok((report, _)) => wrap_ok(json!({
            "kind": kind,
            "charts": report.charts,
            "focusMd5": report.focus_md5,
            "chartPath": report.chart_path,
            "dest": report.dest.to_string_lossy(),
        })),
        Err(e) => wrap_err(&e),
    }
}

/// The lazer-mode skin store: this app's own copies of skins imported in
/// lazer mode (lazer's data folder is never written).
pub(super) fn lazer_skin_store(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_local_data_dir().map(|d| d.join("lazer-skins")).map_err(|e| format!("no app data dir: {e}"))
}

/// Skins the lazer-mode stack can use, in lazer's dropdown order: the
/// built-ins and lazer's own skins (`lazer:<guid>`), then skins imported
/// here (`import:<id>`), then stable skin folders (`stable:<folder>`,
/// imported on first use). `current` is the skin lazer itself starts with.
#[tauri::command]
pub(crate) fn lazer_skins_list(app: AppHandle, osu_path: String) -> Value {
    use lazer::skin::{import, info};
    let mut skins = Vec::new();
    let realm = lazer::install::data_dir()
        .and_then(|dir| lazer::realm::Realm::open(&dir.join("client.realm")).ok().map(|r| (r, dir)));
    let (lazer_skins, current) = match &realm {
        Some((realm, dir)) => (
            info::usable(realm, dir).unwrap_or_else(|_| info::builtins()),
            info::current(realm, dir).map(|s| s.id).unwrap_or_else(|_| info::ARGON.to_string()),
        ),
        None => (info::builtins(), info::ARGON.to_string()),
    };
    for skin in &lazer_skins {
        let group = if skin.protected { "builtin" } else { "lazer" };
        skins.push(json!({ "id": format!("lazer:{}", skin.id), "name": skin.display(), "group": group }));
    }
    if let Ok(store) = lazer_skin_store(&app) {
        for skin in import::list(&store) {
            let name = skin.to_lazer(&store).display();
            skins.push(json!({ "id": format!("import:{}", skin.id), "name": name, "group": "imported" }));
        }
    }
    skins.extend(Folders::new(&app, stable_root(&osu_path)).list(true));
    wrap_ok(json!({
        "skins": skins,
        "current": format!("lazer:{current}"),
        "installed": lazer::install::app_dir().is_some(),
    }))
}

/// Import one traditional skin folder into the lazer-mode store, as lazer's
/// "import from stable" does; returns its `import:<id>`.
#[tauri::command]
pub(crate) async fn lazer_skin_import_folder(app: AppHandle, osu_path: String, folder: String) -> Value {
    run_blocking(move || import_folder(app, osu_path, folder)).await
}

fn import_folder(app: AppHandle, osu_path: String, folder: String) -> Value {
    use lazer::skin::import;
    let dir = match Folders::new(&app, stable_root(&osu_path)).resolve(&folder) {
        Ok(dir) => dir,
        Err(e) => return wrap_err(&e),
    };
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    match lazer_skin_store(&app).and_then(|store| import::import(&name, import::folder_entries(&dir)?, &store)) {
        Ok(done) => wrap_ok(json!({ "id": format!("import:{}", done.skin.id), "reused": done.reused })),
        Err(e) => wrap_err(&e),
    }
}

#[cfg(test)]
mod ui_sample_tests {
    /// Every UI sample name exists in the local lazer install (skipped
    /// without one), so no control is silent because of a misspelt name.
    #[test]
    fn ui_samples_exist_in_local_lazer() {
        let Some(dll) = crate::lazer::play::resources() else {
            eprintln!("lazer not installed — skipped");
            return;
        };
        let missing: Vec<&str> =
            super::UI_SAMPLES.iter().copied().filter(|n| crate::lazer::play::sample_from(&dll, n).is_none()).collect();
        assert!(missing.is_empty(), "missing: {missing:?}");
    }
}
