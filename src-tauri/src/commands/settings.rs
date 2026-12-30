//! Client detection, display preferences, fonts and diagnostics.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::{fonts, lazer, shell, wrap_err, wrap_ok};

#[tauri::command]
pub(crate) async fn osu_detect_path() -> Value {
    super::run_blocking(|| wrap_ok(json!({ "path": shell::osu_path::auto_detect() }))).await
}

#[tauri::command]
pub(crate) async fn lazer_resolve_path(path: Option<PathBuf>) -> Value {
    super::run_blocking(move || {
        let Some(picked) = path else {
            let dir = lazer::install::detect_data_root().filter(|p| p.join("client.realm").is_file());
            return wrap_ok(json!({ "path": dir }));
        };
        match lazer::install::resolve_data_dir(&picked) {
            Some(dir) => wrap_ok(json!({ "path": dir, "adjusted": dir != picked })),
            None => wrap_err(&format!("not a lazer data folder: {}", picked.display())),
        }
    }).await
}

/// Check a manually picked osu! folder (osu!.exe or osu!.db inside; a
/// subfolder such as Songs or Skins resolves to the install root above it).
/// Nothing is saved here: the caller stores the returned `path`.
#[tauri::command]
pub(crate) fn osu_resolve_path(path: String) -> Value {
    match shell::osu_path::resolve_osu_dir(Path::new(&path)) {
        Ok(root) => wrap_ok(json!({
            "path": root.to_string_lossy(),
            "adjusted": root != Path::new(&path),
        })),
        Err(e) => wrap_err(&e),
    }
}

/// Whether an osu!lazer install was found (render-mode dropdown).
#[tauri::command]
pub(crate) fn lazer_installed() -> Value {
    wrap_ok(json!({ "installed": lazer::install::app_dir().is_some() }))
}

#[tauri::command]
pub(crate) fn osu_global_offset(osu_path: String) -> Value {
    wrap_ok(json!({ "offset_ms": shell::osu_path::global_offset_ms(Path::new(&osu_path)) }))
}

#[tauri::command]
pub(crate) async fn game_aspect_ratio(app: AppHandle, osu_path: Option<String>, render_mode: String) -> Value {
    let display = shell::aspect::detect(&render_mode, osu_path.as_deref().map(Path::new), |index| {
        let primary = app.primary_monitor().ok()??;
        let monitor = if index == 0 {
            primary
        } else {
            app.available_monitors().ok()?.into_iter()
                .filter(|m| m.position() != primary.position())
                .nth(index - 1)?
        };
        Some((monitor.size().width, monitor.size().height))
    });
    wrap_ok(json!(display))
}

/// The scene font from settings, with the app's imported-font folder.
pub(super) fn font_choice(app: &AppHandle, config: &shell::config_store::Config) -> fonts::Choice {
    fonts::Choice { family: config.scene_font.clone(), dir: fonts_dir(app) }
}

fn fonts_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_local_data_dir().ok().map(|dir| dir.join("fonts"))
}

/// Font families for the settings list (system + imported).
#[tauri::command]
pub(crate) async fn fonts_list(app: AppHandle) -> Value {
    super::run_blocking(move || {
        let path = shell::config_store::load(&app).osu_path.or_else(shell::osu_path::auto_detect);
        let faces = fonts::scan(&fonts::font_dirs(fonts_dir(&app).as_deref()));
        let auto = fonts::resolve(&faces, None, path.as_deref().and_then(super::skins::stable_root));
        wrap_ok(json!({
            "families": fonts::families(&faces),
            "default": auto.as_ref().map(|font| &font.family),
            "stable": auto.is_some_and(|font| font.stable),
        }))
    }).await
}

/// Copy font files the user picked into the app's font folder.
#[tauri::command]
pub(crate) fn fonts_import(app: AppHandle, paths: Vec<String>) -> Value {
    let Some(dir) = fonts_dir(&app) else { return wrap_err("app data folder unavailable") };
    let mut imported = Vec::new();
    for path in paths {
        match fonts::import(Path::new(&path), &dir) {
            Ok(info) => imported.push(info),
            Err(e) => return wrap_err(&e),
        }
    }
    wrap_ok(json!({ "imported": imported }))
}

#[tauri::command]
pub(crate) fn config_load(app: AppHandle) -> Value {
    wrap_ok(serde_json::to_value(shell::config_store::load(&app)).unwrap_or_default())
}

#[tauri::command]
pub(crate) fn config_save(app: AppHandle, patch: serde_json::Map<String, Value>) -> Value {
    let update_lazer = patch.contains_key("lazer_data_path");
    match shell::config_store::save_patch(&app, patch) {
        Ok(()) => {
            if update_lazer {
                let config = shell::config_store::load(&app);
                lazer::install::set_data_override(config.lazer_data_path.map(PathBuf::from));
            }
            wrap_ok(json!({}))
        }
        Err(e) => wrap_err(&e),
    }
}

/// An error or warning from the page, for the diagnostic log.
#[tauri::command]
pub(crate) fn log_write(level: String, message: String) -> Value {
    shell::log::frontend(&level, &message);
    wrap_ok(json!({}))
}

#[tauri::command]
pub(crate) async fn open_log_folder() -> Value {
    let Some(path) = shell::log::current_path() else { return wrap_err("no active log") };
    match tauri_plugin_opener::reveal_item_in_dir(path) {
        Ok(()) => wrap_ok(json!({})),
        Err(e) => wrap_err(&e.to_string()),
    }
}

/// Text for the "copy diagnostics" button. Async: looking for osu! may scan
/// the drives.
#[tauri::command]
pub(crate) async fn diagnostics_text(app: AppHandle) -> Value {
    let config = shell::config_store::load(&app);
    let stable = match &config.osu_path {
        Some(path) => shell::osu_path::resolve_osu_dir(Path::new(path)).is_ok(),
        None => shell::osu_path::auto_detect().is_some(),
    };
    let lazer = lazer::install::app_dir().is_some();
    let render_mode = config.render_mode.as_deref().unwrap_or("stable");
    wrap_ok(json!({ "text": shell::log::diagnostics(stable, lazer, render_mode) }))
}
