// osu!mania replay renderer — Tauri v2 library (native host) + WASM
// preview module (webview host). The judgement/rendering core (osr/osu/
// judge/score/skin/render) is host-agnostic. Desktop services in shell/
// and Tauri handlers in commands/ compile only for native targets.

// std's versions panic when the write fails. In the app they write to the
// diagnostic log (shell/log.rs), and a full disk must not stop an export.
// Defined before the modules, these replace std's in the whole crate.
macro_rules! eprintln {
    ($($arg:tt)*) => {{
        let _ = std::io::Write::write_fmt(&mut std::io::stderr(), format_args!("{}\n", format_args!($($arg)*)));
    }};
}
#[cfg(not(target_arch = "wasm32"))]
macro_rules! println {
    ($($arg:tt)*) => {{
        let _ = std::io::Write::write_fmt(&mut std::io::stdout(), format_args!("{}\n", format_args!($($arg)*)));
    }};
}

pub mod audio;
pub mod beatmap_resources;
pub mod columns;
pub mod content_cache;
pub mod framework;
pub mod gpu;
pub mod hub;
pub mod intro;
pub mod ini_reader;
pub mod judge;
pub mod lazer_play;
pub mod mods;
pub mod osu_db;
pub mod osr;
pub mod osu;
pub mod render;
pub mod score;
pub mod session;
pub mod scores_db;
pub mod skin;
pub mod text;

#[cfg(not(target_arch = "wasm32"))]
pub mod shell;

#[cfg(not(target_arch = "wasm32"))]
pub mod export;

#[cfg(not(target_arch = "wasm32"))]
pub mod fonts;

#[cfg(not(target_arch = "wasm32"))]
pub mod lazer;

#[cfg(not(target_arch = "wasm32"))]
pub mod recent;

#[cfg(not(target_arch = "wasm32"))]
pub mod songselect_data;

#[cfg(target_arch = "wasm32")]
pub mod wasm;

#[cfg(not(target_arch = "wasm32"))]
mod commands;
#[cfg(not(target_arch = "wasm32"))]
mod play_input;

#[cfg(not(target_arch = "wasm32"))]
use serde_json::{json, Value};
#[cfg(not(target_arch = "wasm32"))]
use tauri::Manager;

#[cfg(not(target_arch = "wasm32"))]
fn wrap_ok(data: Value) -> Value {
    json!({ "success": true, "data": data })
}

#[cfg(not(target_arch = "wasm32"))]
fn wrap_err(msg: &str) -> Value {
    json!({ "success": false, "error": msg })
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run() {
    let context = tauri::generate_context!();
    // Before the builder, so that a panic during start-up is already logged.
    shell::log::init(&context.config().identifier);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(std::sync::Mutex::new(commands::library::DbResident::default()))
        .manage(commands::export::ExportQueue::default())
        .manage(commands::temporary::Temporary::default())
        .manage(commands::recent::RecentState::default())
        // Closing mid-export cancels the queue first; its worker closes the
        // window once the running job's temporary files are gone.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<commands::export::ExportQueue>().close() {
                    api.prevent_close();
                }
            } else if matches!(event, tauri::WindowEvent::Destroyed) {
                commands::temporary::clear(window.app_handle());
            }
        })
        .setup(|app| {
            commands::temporary::init(app.handle());
            let config = shell::config_store::load(app.handle());
            lazer::install::set_data_override(config.lazer_data_path.map(Into::into));
            if let Some(p) = &config.osu_path {
                println!("config: osu path = {p}");
            } else if let Some(p) = shell::osu_path::auto_detect() {
                println!("config: osu path auto-detected = {p}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::settings::osu_detect_path,
            commands::settings::osu_resolve_path,
            commands::settings::lazer_resolve_path,
            commands::settings::lazer_installed,
            commands::settings::osu_global_offset,
            commands::settings::game_aspect_ratio,
            commands::skins::skins_list,
            commands::skins::skin_ini_read,
            commands::skins::skin_sound_read,
            commands::preview::game_volumes,
            commands::preview::stable_hits_read,
            commands::skins::lazer_sample_read,
            commands::library::songs_list,
            commands::library::song_diffs,
            commands::library::song_thumb,
            commands::storage::library_info,
            commands::storage::library_change,
            commands::library::scores_list,
            commands::skins::inspect_skin_import,
            commands::skins::install_skin_import,
            commands::skins::import_package,
            commands::skins::lazer_skins_list,
            commands::skins::lazer_skin_import_folder,
            commands::preview::lazer_play_scene,
            commands::settings::config_load,
            commands::settings::config_save,
            commands::settings::log_write,
            commands::settings::diagnostics_text,
            commands::settings::open_log_folder,
            commands::settings::fonts_list,
            commands::settings::fonts_import,
            commands::preview::prepare_replay,
            commands::temporary::save_beatmap,
            commands::temporary::release_beatmap,
            commands::preview::preview_load_bytes,
            commands::preview::preview_load_chart,
            commands::preview::scene_fonts,
            commands::export::export_start,
            commands::export::export_cancel,
            commands::recent::recent_replays_poll,
            commands::skins::lazer_ui_samples,
            commands::recent::recent_replays_list,
            commands::recent::recent_replay_thumb,
        ])
        .run(context)
        .expect("error while running tauri application");
}
