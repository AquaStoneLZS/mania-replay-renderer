// Global app config (osu path, last skin, locale). Stored as config.json in
// the OS *local* app-data dir — on Windows that's %LOCALAPPDATA%, next to the
// WebView2 EBWebView folder.
//
// Ported from Sisurtic/osu-skin-configurator `config_store.rs` (MIT);
// trimmed to this app's fields (their shortcut/preset/color fields removed).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub osu_path: Option<String>,
    #[serde(default)]
    pub lazer_data_path: Option<String>,
    /// None keeps the original app-local library.
    #[serde(default)]
    pub library_path: Option<String>,
    // First-run detection treats any non-null collection as prior setup.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub library_external: Vec<String>,
    /// Old single-skin pick; the front end migrates it to `skin_stack`.
    #[serde(default)]
    pub last_skin: Option<String>,
    /// Enabled skins, top priority first. Default layers are not listed.
    #[serde(default)]
    pub skin_stack: Option<Vec<String>>,
    /// auto | builtin. Only affects the defaults below stable skins.
    #[serde(default)]
    pub stable_skin_source: Option<String>,
    /// The lazer-mode stack (`lazer:<guid>` / `import:<id>`), top first;
    /// None follows the skin lazer itself uses.
    #[serde(default)]
    pub lazer_skin_stack: Option<Vec<String>>,
    #[serde(default)]
    pub locale: Option<String>,
    /// None follows the osu! installation's universal offset.
    #[serde(default)]
    pub global_offset_ms: Option<i16>,
    /// 轨道布局（播放页开关）：None/Some(true) = 跟随 skin.ini
    /// ColumnStart；Some(false) = 手动（居中 + `stage_pan_x`）。
    #[serde(default)]
    pub stage_follow_skin: Option<bool>,
    /// 手动轨道平移量（osu units；仅手动模式生效，缺省 0 = 居中）。
    #[serde(default)]
    pub stage_pan_x: Option<f32>,
    #[serde(default)]
    pub aspect_ratio: Option<String>,
    /// Preview resolution is independent of the export presets.
    #[serde(default)]
    pub preview_height: Option<u32>,
    /// auto | hd | sd. Per-export overrides never enter the saved skin choice.
    #[serde(default)]
    pub texture_mode: Option<String>,
    #[serde(default, deserialize_with = "deserialize_lane_colours")]
    pub lane_colours: Option<crate::render::LaneColours>,
    #[serde(default, deserialize_with = "deserialize_bg_brightness")]
    pub bg_brightness: Option<f32>,
    /// None follows the current lazer scene's DimLevel.
    #[serde(default, deserialize_with = "deserialize_bg_brightness")]
    pub lazer_bg_brightness: Option<f32>,
    #[serde(default)]
    pub score_meter: Option<String>,
    #[serde(default)]
    pub score_meter_size: Option<f32>,
    /// stable progress bar style: pie | topright | bottomright | bottom.
    #[serde(default)]
    pub progress_bar: Option<String>,
    /// None follows the local stable installation and font fallbacks.
    #[serde(default)]
    pub scene_font: Option<String>,
    /// 渲染模式（高级页）：None = "stable"；"lazer" 为开发中的 lazer 画面。
    #[serde(default)]
    pub render_mode: Option<String>,
    /// 上次导出视频的目录（保存对话框的默认位置；缺省 = 系统「视频」文件夹）。
    #[serde(default)]
    pub export_dir: Option<String>,
    /// The GUI defaults to 1080p60 and the standard bitrate preset.
    #[serde(default)]
    pub export_height: Option<u32>,
    #[serde(default)]
    pub export_height_4_3: Option<u32>,
    #[serde(default)]
    pub export_height_16_10: Option<u32>,
    #[serde(default)]
    pub export_fps: Option<u32>,
    /// Keep the preset separate from Mbps, even if a custom value matches a preset.
    #[serde(default)]
    pub export_bitrate_preset: Option<String>,
    #[serde(default)]
    pub export_bitrate_mbps: Option<u32>,
    #[serde(default)]
    pub export_full_power: bool,
    /// 选曲片头用户面板（设置里自填；名字留空 = 回放里的玩家名，其余留空 = 不画）。
    #[serde(default)]
    pub profile_name: Option<String>,
    #[serde(default)]
    pub profile_pp: Option<f64>,
    #[serde(default)]
    pub profile_accuracy: Option<f64>,
    #[serde(default)]
    pub profile_level: Option<f64>,
    #[serde(default)]
    pub profile_rank: Option<u32>,
    /// 头像图片文件路径。
    #[serde(default)]
    pub profile_avatar: Option<String>,
    /// 界面音效（高级页；读本机 lazer 的 UI 音效）：None = 开。
    #[serde(default)]
    pub ui_sounds: Option<bool>,
    /// 界面音效音量 0..=1：None = 0.25。
    #[serde(default)]
    pub ui_volume: Option<f32>,
    /// 新手引导（features/guide）：None = 从没安排过，Some(false) = 等第一次
    /// 打开回放，Some(true) = 已看完或跳过。
    #[serde(default)]
    pub guide_done: Option<bool>,
}

impl Config {
    /// The song-select user panel overrides (non-finite numbers dropped).
    pub fn profile(&self) -> crate::songselect_data::Profile {
        let finite = |v: Option<f64>| v.filter(|v| v.is_finite() && *v >= 0.0);
        crate::songselect_data::Profile {
            name: self.profile_name.clone().filter(|n| !n.trim().is_empty()),
            pp: finite(self.profile_pp),
            accuracy: finite(self.profile_accuracy),
            level: finite(self.profile_level),
            rank: self.profile_rank.filter(|&rank| rank > 0),
            avatar: self.profile_avatar.as_ref().filter(|p| !p.is_empty()).map(PathBuf::from),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            osu_path: None,
            lazer_data_path: None,
            library_path: None,
            library_external: Vec::new(),
            last_skin: None,
            skin_stack: None,
            stable_skin_source: None,
            lazer_skin_stack: None,
            locale: None,
            global_offset_ms: None,
            stage_follow_skin: None,
            stage_pan_x: None,
            aspect_ratio: None,
            preview_height: None,
            texture_mode: None,
            lane_colours: None,
            bg_brightness: None,
            lazer_bg_brightness: None,
            score_meter: None,
            score_meter_size: None,
            progress_bar: None,
            scene_font: None,
            render_mode: None,
            export_dir: None,
            export_height: None,
            export_height_4_3: None,
            export_height_16_10: None,
            export_fps: None,
            export_bitrate_preset: None,
            export_bitrate_mbps: None,
            export_full_power: false,
            profile_name: None,
            profile_pp: None,
            profile_accuracy: None,
            profile_level: None,
            profile_rank: None,
            profile_avatar: None,
            ui_sounds: None,
            ui_volume: None,
            guide_done: None,
        }
    }
}

// A malformed hand-edited palette must not reset the rest of the config.
fn deserialize_lane_colours<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<crate::render::LaneColours>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(deserializer)?).ok())
}

fn deserialize_bg_brightness<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<f32>, D::Error> {
    Ok(Option::<f64>::deserialize(deserializer)?.map(crate::render::normalize_bg_brightness))
}

static CONFIG_WRITE_LOCK: Mutex<()> = Mutex::new(());

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map(|dir| dir.join("config.json"))
        .map_err(|e| format!("config directory: {e}"))
}

pub fn load(app: &AppHandle) -> Config {
    load_checked(app).unwrap_or_default()
}

/// A failed read must not silently redirect a library write.
pub(crate) fn load_checked(app: &AppHandle) -> Result<Config, String> {
    read(&config_path(app)?)
}

fn read(path: &Path) -> Result<Config, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("config parse: {e}")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("config read: {e}")),
    }
}

pub fn save_patch(app: &AppHandle, patch: Map<String, Value>) -> Result<(), String> {
    if patch.contains_key("library_path") || patch.contains_key("library_external") {
        return Err("use library_change to update library locations".into());
    }
    write_patch(&config_path(app)?, patch)
}

pub(crate) fn save_library(app: &AppHandle, root: Option<&Path>, external: &[PathBuf]) -> Result<(), String> {
    let mut patch = Map::new();
    patch.insert("library_path".into(), serde_json::to_value(root).map_err(|e| e.to_string())?);
    patch.insert("library_external".into(), serde_json::to_value(external).map_err(|e| e.to_string())?);
    write_patch(&config_path(app)?, patch)
}

fn write_patch(path: &Path, patch: Map<String, Value>) -> Result<(), String> {
    let _guard = CONFIG_WRITE_LOCK.lock().map_err(|e| format!("config lock: {e}"))?;
    let mut value = serde_json::to_value(read(path)?).map_err(|e| format!("config serialize: {e}"))?;
    value.as_object_mut().expect("Config serializes to an object").extend(patch);
    let merged: Config = serde_json::from_value(value).map_err(|e| format!("config patch: {e}"))?;
    let bytes = serde_json::to_vec_pretty(&merged).map_err(|e| format!("config serialize: {e}"))?;

    let dir = path.parent().expect("config path has a directory");
    fs::create_dir_all(dir).map_err(|e| format!("config directory: {e}"))?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(|e| format!("config write: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn old_configs_default_to_the_app_library_and_patches_keep_custom_locations() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("config-library-test-{}", std::process::id()));
        let path = dir.join("config.json");
        write_patch(&path, json!({ "locale": "en-US" }).as_object().unwrap().clone()).unwrap();
        let original = read(&path).unwrap();
        assert!(original.library_path.is_none() && original.library_external.is_empty());
        assert!(serde_json::to_value(&original).unwrap().get("library_external").is_none());
        let library = json!({ "library_path": "active", "library_external": ["readonly"] });
        write_patch(&path, library.as_object().unwrap().clone()).unwrap();
        write_patch(&path, json!({ "guide_done": true }).as_object().unwrap().clone()).unwrap();
        let saved = read(&path).unwrap();
        assert_eq!(saved.library_path.as_deref(), Some("active"));
        assert_eq!(saved.library_external, ["readonly"]);
        assert_eq!(saved.locale, original.locale);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn profile_rank_is_optional_and_positive() {
        for (input, expected) in [(json!({}), None), (json!({"profile_rank":0}), None), (json!({"profile_rank":42}), Some(42))] {
            let cfg: Config = serde_json::from_value(input).unwrap();
            assert_eq!(cfg.profile().rank, expected);
        }
    }

    #[test]
    fn preview_preferences_are_independent_of_export_resolution() {
        let old: Config = serde_json::from_str(r#"{"export_height":720}"#).unwrap();
        assert_eq!((old.preview_height, old.texture_mode), (None, None));
        assert!(old.stable_skin_source.is_none());
        let cfg: Config = serde_json::from_value(json!({
            "texture_mode": "hd", "preview_height": 540, "export_height": 720, "stable_skin_source": "builtin",
        })).unwrap();
        let saved = serde_json::to_value(cfg).unwrap();
        assert_eq!(saved["texture_mode"], "hd");
        assert_eq!(saved["stable_skin_source"], "builtin");
        assert_eq!(saved["preview_height"], 540);
        assert_eq!(saved["export_height"], 720);
    }

    #[test]
    fn bitrate_preset_survives_patches_and_is_absent_in_legacy_configs() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("config-bitrate-test-{}", std::process::id()));
        let path = dir.join("config.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, br#"{"export_bitrate_mbps":8}"#).unwrap();
        let old = read(&path).unwrap();
        assert!(old.export_bitrate_preset.is_none());
        assert_eq!(old.export_bitrate_mbps, Some(8));
        let save = |patch: Value| write_patch(&path, patch.as_object().unwrap().clone()).unwrap();
        for preset in ["standard", "custom"] {
            save(json!({ "export_bitrate_preset": preset, "export_bitrate_mbps": 8 }));
            save(json!({ "export_full_power": true }));
            let config = read(&path).unwrap();
            assert_eq!(config.export_bitrate_preset.as_deref(), Some(preset));
            assert_eq!(config.export_bitrate_mbps, Some(8));
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn full_power_is_opt_in_and_survives_other_export_changes() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("config-export-test-{}", std::process::id()));
        let path = dir.join("config.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, br#"{"export_fps":120}"#).unwrap();
        assert!(!read(&path).unwrap().export_full_power);
        let save = |patch: Value| write_patch(&path, patch.as_object().unwrap().clone()).unwrap();
        save(json!({ "export_full_power": true }));
        save(json!({ "export_bitrate_mbps": 20 }));
        assert!(read(&path).unwrap().export_full_power);
        save(json!({ "export_full_power": false }));
        assert!(!read(&path).unwrap().export_full_power);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lane_colours_restore_partial_overrides_and_tolerate_invalid_values() {
        let config: Config = serde_json::from_str("{}").unwrap();
        assert!(config.lane_colours.is_none());
        let mut palette = json!({
            "mode": "individual", "uniform": [40, 50, 60, 128],
            "individual": {"4": [null, [0, 0, 0, 0], null, [1, 2, 3, 255]]}
        });
        let read_palette = |p: &Value| -> Config {
            serde_json::from_value(json!({"lane_colours": p, "stage_pan_x": 32})).unwrap()
        };
        let parsed = read_palette(&palette);
        assert_eq!(serde_json::to_value(parsed.lane_colours).unwrap(), palette);
        palette["individual"]["4"][1][3] = json!(256);
        let invalid = read_palette(&palette);
        assert!(invalid.lane_colours.is_none());
        assert_eq!(invalid.stage_pan_x, Some(32.0));
    }

    #[test]
    fn background_brightness_accepts_old_configs_and_clamps_saved_values() {
        for (value, expected) in [
            ("{}", None),
            (r#"{"bg_brightness":null}"#, None),
            (r#"{"bg_brightness":0.25}"#, Some(0.25)),
            (r#"{"bg_brightness":-1e40}"#, Some(0.0)),
            (r#"{"bg_brightness":1e40}"#, Some(1.0)),
        ] {
            let config: Config = serde_json::from_str(value).unwrap();
            assert_eq!(config.bg_brightness, expected);
        }
    }

    #[test]
    fn lazer_brightness_override_is_independent_and_nullable() {
        let old: Config = serde_json::from_value(json!({"bg_brightness": 0.25})).unwrap();
        assert_eq!(old.lazer_bg_brightness, None);
        let mut value = serde_json::to_value(old).unwrap();
        for (input, expected) in [(json!(-1), Some(0.0)), (json!(2), Some(1.0)), (Value::Null, None)] {
            value["lazer_bg_brightness"] = input;
            let config: Config = serde_json::from_value(value).unwrap();
            assert_eq!(config.bg_brightness, Some(0.25));
            assert_eq!(config.lazer_bg_brightness, expected);
            value = serde_json::to_value(config).unwrap();
        }
    }

    #[test]
    fn render_mode_patch_is_kept() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("config-render-mode-test-{}", std::process::id()));
        let path = dir.join("config.json");
        assert!(read(&path).unwrap().render_mode.is_none());
        write_patch(&path, json!({ "render_mode": "stable" }).as_object().unwrap().clone()).unwrap();
        assert_eq!(read(&path).unwrap().render_mode.as_deref(), Some("stable"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn guide_state_survives_other_patches_and_is_unset_in_old_configs() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("config-guide-test-{}", std::process::id()));
        let path = dir.join("config.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, br#"{"skin_stack":[]}"#).unwrap();
        assert!(read(&path).unwrap().guide_done.is_none());
        let save = |patch: Value| write_patch(&path, patch.as_object().unwrap().clone()).unwrap();
        save(json!({ "guide_done": false }));
        save(json!({ "skin_stack": ["My Skin"] }));
        assert_eq!(read(&path).unwrap().guide_done, Some(false));
        save(json!({ "guide_done": true }));
        assert_eq!(read(&path).unwrap().guide_done, Some(true));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_config_patches_preserve_other_fields_and_surface_errors() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("config-patch-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let save = |patch: Value| write_patch(&path, patch.as_object().unwrap().clone());
        std::thread::scope(|scope| {
            let locale = scope.spawn(|| save(json!({ "locale": "en-US" })));
            let skin = scope.spawn(|| save(json!({ "last_skin": "My Skin" })));
            locale.join().unwrap().unwrap();
            skin.join().unwrap().unwrap();
        });
        let config = read(&path).unwrap();
        assert_eq!(config.locale.as_deref(), Some("en-US"));
        assert_eq!(config.last_skin.as_deref(), Some("My Skin"));
        save(json!({ "last_skin": null })).unwrap();
        assert!(save(json!({ "locale": 123 })).is_err());
        let config = read(&path).unwrap();
        assert_eq!(config.locale.as_deref(), Some("en-US"));
        assert!(config.last_skin.is_none());

        let bad_parent = dir.join("not-a-folder");
        fs::write(&bad_parent, b"file").unwrap();
        assert!(write_patch(&bad_parent.join("config.json"), Map::new()).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
