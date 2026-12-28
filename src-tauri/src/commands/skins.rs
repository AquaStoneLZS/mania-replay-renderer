//! Skin discovery and imports, file requests and UI sounds.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::run_blocking;
use crate::{lazer, shell, skin, wrap_err, wrap_ok};

#[tauri::command]
pub(crate) fn skins_list(osu_path: String) -> Value {
    wrap_ok(json!({ "skins": shell::skin_scanner::scan_skins(&osu_path) }))
}

#[tauri::command]
pub(crate) fn skin_ini_read(osu_path: String, skin_name: String) -> Value {
    let skin_dir = shell::osu_path::get_skin_path(&osu_path, &skin_name);
    let sections = shell::ini_reader::read_skin_ini(&skin_dir.to_string_lossy());
    wrap_ok(json!({ "sections": sections }))
}

/// The skin stack for a list of skin folder names (top priority first);
/// the built-in default skin is always the bottom layer.
pub(super) fn skin_stack(osu_path: &str, skin_names: &[String]) -> skin::SkinStack {
    let dirs: Vec<PathBuf> = skin_names
        .iter()
        .filter(|name| !name.is_empty() && !name.contains(['/', '\\']) && *name != "..")
        .map(|name| shell::osu_path::get_skin_path(osu_path, name))
        .collect();
    skin::SkinStack::new(&dirs)
}

/// Skin sound file for UI moments (results applause, osu 官方 wiki
/// "Skinning/Sounds": played on the ranking screen). Sounds are NOT part of
/// the wasm skin payload (the renderer never draws them) — this rides its
/// own command and returns the first candidate found in the highest skin of
/// the stack that has one, as base64, or nulls when none does (silent
/// degradation; the built-in default skin ships no sounds).
#[tauri::command]
pub(crate) fn skin_sound_read(osu_path: String, skin_names: Vec<String>, names: Vec<String>) -> Value {
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    // The names come from our own frontend list; refuse separators anyway
    // so this can never read outside the skin directory.
    let names: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| !name.contains('\\') && !name.contains('/') && !name.contains(".."))
        .collect();
    let found = skin_stack(&osu_path, &skin_names)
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

/// Import domain: .osz / .osk / .zip. Chart packs extract
/// into the app's own library directory (never osu!'s Songs) with an .osu
/// MD5 index; skin packs extract into the osu! Skins directory (the skin
/// list picks them up on the next scan). .7z is explicitly unsupported.
/// Entry points: the drawer's import button and dropping the file anywhere.
/// In lazer render mode a skin pack goes into the lazer-mode skin store
/// instead, imported by lazer's rules ([`lazer::skin::import`]).
#[tauri::command]
pub(crate) async fn import_package(app: AppHandle, osu_path: String, path: String, render_mode: Option<String>) -> Value {
    run_blocking(move || import_package_blocking(app, osu_path, path, render_mode)).await
}

fn import_package_blocking(app: AppHandle, osu_path: String, path: String, render_mode: Option<String>) -> Value {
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
    if kind == "skin" && render_mode.as_deref() == Some("lazer") {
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
    let result = match kind {
        // Only a stable skin pack needs the osu! folder; chart packs live in
        // the app's own library.
        "skin" => shell::import::stable_skins_root(&osu_path)
            .and_then(|root| shell::import::import_skin_pack(&bytes, &root, &stem))
            .map(|r| (r, Vec::new())),
        _ => {
            let Ok(_guard) = super::storage::WRITE_LOCK.lock() else {
                return wrap_err("library: io");
            };
            let library_root = match super::storage::import_root(&app) {
                Ok(root) => root,
                Err(e) => return wrap_err(&e),
            };
            shell::import::import_chart_pack(&bytes, &library_root, &stem)
        }
    };
    match result {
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
    if !osu_path.is_empty() {
        for skin in shell::skin_scanner::scan_skins(&osu_path) {
            skins.push(json!({ "id": format!("stable:{}", skin.name), "name": skin.name, "group": "stable" }));
        }
    }
    wrap_ok(json!({
        "skins": skins,
        "current": format!("lazer:{current}"),
        "installed": lazer::install::app_dir().is_some(),
    }))
}

/// Import one stable skin folder into the lazer-mode store, as lazer's
/// "import from stable" does; returns its `import:<id>`.
#[tauri::command]
pub(crate) fn lazer_skin_import_folder(app: AppHandle, osu_path: String, folder: String) -> Value {
    use lazer::skin::import;
    if folder.is_empty() || folder.contains(['/', '\\']) || folder == ".." {
        return wrap_err("invalid skin folder");
    }
    let dir = shell::osu_path::get_skin_path(&osu_path, &folder);
    match lazer_skin_store(&app).and_then(|store| import::import(&folder, import::folder_entries(&dir)?, &store)) {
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
