//! Native-to-WASM handover for replays, Auto play and deferred scene assets.

use std::{collections::HashSet, path::{Path, PathBuf}};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{json, Value};
use tauri::AppHandle;

use super::{library, run_blocking, settings::font_choice, skins::{Folders, lazer_skin_store, stable_root}, temporary};
use crate::{
    beatmap_resources::{self, BeatmapResources},
    content_cache, fonts, intro, judge, lazer, lazer_play, osr, osu,
    osu_db, play_input, shell, skin, songselect_data, wrap_err, wrap_ok,
};

mod matching;

/// Resolve once, before texture preferences can trigger a preview retry.
#[tauri::command]
pub(crate) async fn prepare_replay(app: AppHandle, osr_path: String, paths: Vec<String>) -> Value {
    run_blocking(move || {
        let (md5, score_mode) = match matching::read_replay(&osr_path) {
            Ok((_, replay)) => (replay.beatmap_md5.clone(), replay.native_score_mode()),
            Err(e) => return wrap_err(&e),
        };
        let result = if paths.is_empty() {
            matching::in_libraries(&app, &md5).map(|path| (path, None))
        } else {
            matching::in_supplied(paths.into_iter().map(PathBuf::from).collect(), &md5, |path| {
                temporary::prepare_pack(&app, path, &md5)
            })
        };
        match result {
            Ok((path, id)) => wrap_ok(json!({ "chartPath": path.to_string_lossy(), "tempId": id, "scoreMode": score_mode })),
            Err(error) => error,
        }
    }).await
}

/// One-shot byte handover for the WASM preview: the webview calls this ONCE
/// per open, receiving the replay/chart/skin files; every subsequent frame
/// renders inside the webview (zero cross-process latency). Skin images are
/// keyed by their path RELATIVE to the skin root (the wasm probe's key).
/// `cached`: content keys the preview still holds; those skin images and
/// scene fonts go as cache markers (`content_cache`). Runs off the main
/// thread, so the window keeps painting the loading card.
#[tauri::command]
pub(crate) async fn preview_load_bytes(
    app: AppHandle,
    osr_path: String,
    replay_chart_path: Option<String>,
    temp_id: Option<String>,
    skin_names: Vec<String>,
    texture_mode: Option<skin::TextureMode>,
    stable_skin_source: Option<skin::StableSkinSource>,
    cached: Option<Vec<String>>,
) -> Value {
    let held = held_keys(cached);
    run_blocking(move || preview_load_bytes_blocking(
        app, osr_path, replay_chart_path, temp_id, skin_names, texture_mode.unwrap_or_default(),
        stable_skin_source.unwrap_or_default(), &held,
    )).await
}

/// The content keys a load command was told the preview holds.
fn held_keys(cached: Option<Vec<String>>) -> HashSet<String> {
    cached.unwrap_or_default().into_iter().collect()
}

fn preview_load_bytes_blocking(
    app: AppHandle,
    osr_path: String,
    replay_chart_path: Option<String>,
    temp_id: Option<String>,
    skin_names: Vec<String>,
    texture_mode: skin::TextureMode,
    stable_skin_source: skin::StableSkinSource,
    held: &HashSet<String>,
) -> Value {
    let config = shell::config_store::load(&app);
    // Without a stable install (lazer-only users) there is no osu!.db and no
    // stable skin or score; charts still come from the imported or lazer
    // library.
    let osu_path = config.osu_path.clone().or_else(shell::osu_path::auto_detect);

    let (osr_bytes, replay) = match matching::read_replay(&osr_path) {
        Ok(data) => data,
        Err(e) => return wrap_err(&e),
    };
    let chart_md5 = &replay.beatmap_md5;
    let chart_path = match replay_chart_path {
        Some(path) => PathBuf::from(path),
        None => match matching::in_libraries(&app, chart_md5) {
            Ok(path) => path,
            Err(error) => return error,
        },
    };
    let _pack = match temporary::hold(&app, temp_id.as_deref(), &chart_path) {
        Ok(pack) => pack,
        Err(e) => return wrap_err(&e),
    };
    let chart_text = match std::fs::read_to_string(&chart_path) {
        Ok(t) => t,
        Err(e) => return wrap_err(&format!("cannot read chart: {e}")),
    };
    // Check the exact bytes handed over, including the BOM and line endings.
    if shell::import::md5_hex(chart_text.as_bytes()) != *chart_md5 {
        return wrap_err("beatmap contents do not match the replay");
    }
    let files = match play_input::chart_files(&chart_path, chart_md5) {
        Ok(files) => files,
        Err(e) => return wrap_err(&e),
    };
    let chart_text = chart_text.strip_prefix('\u{feff}').unwrap_or(&chart_text);
    let chart = match osu::Beatmap::parse(chart_text) {
        Ok(c) => c,
        Err(e) => return wrap_err(&format!("chart parse failed: {e}")),
    };
    if chart.mode != 3 {
        return wrap_err("the beatmap is not an osu!mania chart");
    }
    if let Err(e) = replay.column_order(chart.circle_size.round() as usize) {
        return wrap_err(&e);
    }
    let resources = beatmap_resources::collect(chart_text, &files);

    let osu_root = osu_path.as_deref().and_then(stable_root);
    let entries = osu_root.and_then(|root| library::charts(&app, root).ok()).unwrap_or_default();
    let entry = osu_db::find(&entries, chart_md5);
    let (ss_entries, ss_folder) = play_input::chart_set(&entries, chart_md5, &chart_path, &files, osu_root);
    let songselect = songselect_data::build(
        &ss_entries,
        ss_folder.as_deref(),
        chart_md5,
        &chart,
        &files,
        osu_root.unwrap_or(Path::new(".")),
        &replay.player_name,
        &config.profile(),
        &osu_root.map(|root| library::local_scores(&app, root, chart_md5)).unwrap_or_default(),
        Some(&replay),
        replay.rate(),
    );
    let date_text = play_input::replay_date_text(&replay);
    let assets = match load_assets(
        &app, osu_root, &skin_names, texture_mode, stable_skin_source,
        &chart, &resources, Some(&replay), held, &font_choice(&app, &config), &songselect,
    ) {
        Ok(assets) => assets,
        Err(e) => return wrap_err(&e),
    };
    let mut data = assets.into_payload(chart_text, &resources, songselect, date_text);
    data["osr"] = Value::String(STANDARD.encode(osr_bytes));
    data["chart_path"] = json!(chart_path.to_string_lossy());
    data["global_offset_ms"] = json!(osu_root.and_then(shell::osu_path::global_offset_ms));
    data["local_offset_ms"] = json!(entry.map(|e| e.local_offset_ms));
    data["player"] = json!(replay.player_name);
    data["score_mode"] = json!(replay.native_score_mode());
    data["mods"] = json!(replay.display_mods());
    wrap_ok(data)
}

/// Chart-only handover for the AUTO preview: same payload shape as
/// [`preview_load_bytes`] minus the `.osr` — the webview replaces the
/// replay with the synthetic autoplay stream; `rate` comes from the UI
/// (there are no .osr mods to read).
#[tauri::command]
pub(crate) async fn preview_load_chart(
    app: AppHandle,
    chart_path: String,
    temp_id: Option<String>,
    skin_names: Vec<String>,
    rate: f32,
    texture_mode: Option<skin::TextureMode>,
    stable_skin_source: Option<skin::StableSkinSource>,
    cached: Option<Vec<String>>,
) -> Value {
    let held = held_keys(cached);
    run_blocking(move || preview_load_chart_blocking(
        app, chart_path, temp_id, skin_names, rate, texture_mode.unwrap_or_default(),
        stable_skin_source.unwrap_or_default(), &held,
    )).await
}

fn preview_load_chart_blocking(
    app: AppHandle,
    chart_path: String,
    temp_id: Option<String>,
    skin_names: Vec<String>,
    rate: f32,
    texture_mode: skin::TextureMode,
    stable_skin_source: skin::StableSkinSource,
    held: &HashSet<String>,
) -> Value {
    let config = shell::config_store::load(&app);
    // Optional, as for a replay: lazer-only users have no stable library.
    let osu_path = config.osu_path.clone().or_else(shell::osu_path::auto_detect);

    let chart_path = Path::new(&chart_path);
    let _pack = match temporary::hold(&app, temp_id.as_deref(), chart_path) {
        Ok(pack) => pack,
        Err(e) => return wrap_err(&e),
    };
    let chart_text = match std::fs::read_to_string(chart_path) {
        Ok(t) => t,
        Err(_) => return wrap_err("cannot read chart file"),
    };
    let chart_md5 = shell::import::md5_hex(chart_text.as_bytes());
    let chart_text = chart_text.strip_prefix('\u{feff}').unwrap_or(&chart_text);
    let chart = match osu::Beatmap::parse(chart_text) {
        Ok(c) => c,
        Err(e) => return wrap_err(&format!("chart parse failed: {e}")),
    };
    if chart.mode != 3 {
        return wrap_err("the beatmap is not an osu!mania chart");
    }
    if let Err(e) = judge::check_keys(chart.circle_size.round() as usize) {
        return wrap_err(&e);
    }
    let files = match play_input::chart_files(chart_path, &chart_md5) {
        Ok(files) => files,
        Err(e) => return wrap_err(&e),
    };
    let resources = beatmap_resources::collect(chart_text, &files);
    let osu_root = osu_path.as_deref().and_then(stable_root);
    let db = osu_root.and_then(|root| library::charts(&app, root).ok()).unwrap_or_default();
    let (entries, folder) = play_input::chart_set(&db, &chart_md5, chart_path, &files, osu_root);
    let songselect = songselect_data::build(
        &entries,
        folder.as_deref(),
        &chart_md5,
        &chart,
        &files,
        osu_root.unwrap_or(Path::new(".")),
        // Auto play has no player. The profile can supply a custom name.
        "",
        &config.profile(),
        &osu_root.map(|root| library::local_scores(&app, root, &chart_md5)).unwrap_or_default(),
        None,
        rate,
    );
    let assets = match load_assets(
        &app, osu_root, &skin_names, texture_mode, stable_skin_source,
        &chart, &resources, None, held, &font_choice(&app, &config), &songselect,
    ) {
        Ok(assets) => assets,
        Err(e) => return wrap_err(&e),
    };
    wrap_ok(assets.into_payload(chart_text, &resources, songselect, play_input::auto_date_text()))
}

struct PreviewAssets {
    stable_defaults: bool,
    images: serde_json::Map<String, Value>,
    deferred: Value,
    deferred_names: Vec<String>,
}

impl PreviewAssets {
    fn into_payload(
        mut self,
        chart_text: &str,
        resources: &BeatmapResources,
        songselect: songselect_data::SongSelect,
        date_text: String,
    ) -> Value {
        for (name, bytes) in songselect.images {
            self.images.insert(name, Value::String(STANDARD.encode(bytes)));
        }
        let audio_path = resources.audio_path.as_deref().map(Path::to_string_lossy).unwrap_or_default();
        let mut data = json!({
            "chart": chart_text,
            "stable_defaults": self.stable_defaults,
            "audio_path": audio_path,
            "audio_missing": !resources.audio_path.as_deref().is_some_and(Path::is_file),
            "preview_time_ms": resources.preview_time_ms,
            "date_text": date_text,
            "deferred_names": self.deferred_names,
        });
        // Move the largest values into the handover without cloning the encoded images.
        data["images"] = Value::Object(self.images);
        data["deferred"] = self.deferred;
        data["songselect"] = songselect.payload;
        data
    }
}

/// Resolve the stack first. Shipping every image from large skins can
/// exceed the IPC limit, so only selected files travel to WASM.
fn load_assets(
    app: &AppHandle,
    osu_root: Option<&Path>,
    skin_names: &[String],
    texture_mode: skin::TextureMode,
    stable_skin_source: skin::StableSkinSource,
    chart: &osu::Beatmap,
    resources: &BeatmapResources,
    replay: Option<&osr::Replay>,
    held: &HashSet<String>,
    fonts: &fonts::Choice,
    songselect: &songselect_data::SongSelect,
) -> Result<PreviewAssets, String> {
    let dirs = Folders::new(app, osu_root).stack(skin_names)?;
    let mut stack = skin::SkinStack::new(&dirs).with_texture_mode(texture_mode);
    if let Some(root) = osu_root {
        stack = stack.with_stable_effects(root).with_default_source(root, stable_skin_source);
    }
    let mut assets = load_skin_payload(&stack, chart, resources, replay, held, songselect)?;
    if let Some(bg_ref) = &resources.background {
        match std::fs::read(&bg_ref.path) {
            Ok(bytes) if bytes.len() <= 24 * 1024 * 1024 => {
                assets.images.insert("__bg__.png".to_string(), Value::String(STANDARD.encode(bytes)));
            }
            Ok(bytes) => {
                eprintln!(
                    "warning: background {} too large ({} bytes), skipped",
                    bg_ref.path.display(),
                    bytes.len()
                );
            }
            Err(e) => eprintln!("warning: background unreadable: {e}"),
        }
    }
    inject_scene_fonts(&mut assets.images, fonts, osu_root, held);
    Ok(assets)
}

/// Keep the names of deferred images in the first payload. The session
/// reserves their slots before the results and song-select bytes arrive.
fn load_skin_payload(
    stack: &skin::SkinStack,
    chart: &osu::Beatmap,
    resources: &BeatmapResources,
    replay: Option<&osr::Replay>,
    held: &HashSet<String>,
    songselect: &songselect_data::SongSelect,
) -> Result<PreviewAssets, String> {
    let mut images = serde_json::Map::new();
    let mut def_results = serde_json::Map::new();
    let mut def_select = serde_json::Map::new();
    let mut def_names = Vec::new();
    // Unused opening images need no bytes. A shared path may still carry
    // real bytes for another element, which take priority over placeholders.
    let mut loaded = stack.load(chart.circle_size.round().max(1.0) as usize);
    // The first row of judge::note_data, without building a second note table
    // (converted maps can start with a non-mania object).
    let first = chart.hit_objects.iter().filter_map(|obj| match obj.kind {
        osu::ObjectKind::Circle { .. } => Some(obj.time_ms),
        osu::ObjectKind::Hold { end_ms, .. } => Some(obj.time_ms.min(end_ms)),
        _ => None,
    }).min().unwrap_or(0);
    let opening = intro::Opening::new(
        chart, resources, first as f32, f64::from(loaded.layout.hit_position), replay,
    );
    loaded.found.retain(|(kind, name)| {
        if opening.needs(kind) {
            return true;
        }
        def_names.push(name.to_string_lossy().into_owned());
        false
    });
    loaded.anims.retain(|(kind, _)| opening.needs(kind));
    play_input::read_skin_files(stack, loaded, songselect, |kind, name, bytes| {
        // Element images may go as cache markers; the selection always ships.
        let bytes = if kind.is_some() { content_cache::ship(bytes, held) } else { bytes };
        let encoded = Value::String(STANDARD.encode(bytes));
        match kind.as_ref().map(crate::skin::family_of) {
            Some(1) => {
                def_results.insert(name, encoded);
            }
            Some(2) => {
                def_select.insert(name, encoded);
            }
            _ => {
                images.insert(name, encoded);
            }
        };
    })?;
    // A single file can supply several kinds. Resolve every slot in the
    // earliest batch only, avoiding duplicate transfers and replacements.
    def_select.retain(|name, _| !images.contains_key(name));
    def_results.retain(|name, _| !images.contains_key(name) && !def_select.contains_key(name));
    def_names.extend(def_select.keys().chain(def_results.keys()).cloned());
    Ok(PreviewAssets {
        stable_defaults: stack.has_stable_defaults(),
        images,
        deferred: json!({ "results": def_results, "select": def_select }),
        deferred_names: def_names,
    })
}

/// The lazer gameplay scene of a chart under a lazer-mode stack (none =
/// the skin lazer starts with): stage lookups, component providers and the
/// user's lazer settings, for the preview's `setLazerScene`.
/// `cached` as for [`preview_load_bytes`]: held texture files go as cache
/// markers (sounds and glyph tables always ship).
#[tauri::command]
pub(crate) async fn lazer_play_scene(
    app: AppHandle,
    chart_path: String,
    temp_id: Option<String>,
    stack: Option<Vec<String>>,
    osr_path: Option<String>,
    auto_rate: f64,
    texture_mode: Option<skin::TextureMode>,
    cached: Option<Vec<String>>,
) -> Value {
    let held = held_keys(cached);
    run_blocking(move || {
        let _pack = match temporary::hold(&app, temp_id.as_deref(), Path::new(&chart_path)) {
            Ok(pack) => pack,
            Err(e) => return wrap_err(&e),
        };
        let store = lazer_skin_store(&app).ok();
        let profile = shell::config_store::load(&app).profile();
        match lazer::play::scene_spec_with_profile(
            Path::new(&chart_path), stack.as_deref(), store.as_deref(), osr_path.as_deref().map(Path::new), auto_rate, &profile,
            texture_mode.unwrap_or_default(),
        ) {
            Ok(mut spec) => {
                ship_lazer_textures(&mut spec, &held);
                wrap_ok(json!(spec))
            }
            Err(e) => wrap_err(&e),
        }
    })
    .await
}

/// Replaces the held texture files of a lazer scene with cache markers.
fn ship_lazer_textures(spec: &mut lazer_play::SceneSpec, held: &HashSet<String>) {
    if held.is_empty() {
        return;
    }
    let textures: HashSet<&str> = spec.textures.iter().map(|t| t.file.as_str()).collect();
    for (name, bytes) in &mut spec.files {
        if textures.contains(name.as_str()) && !spec.sounds.files.contains(name) {
            *bytes = content_cache::ship_lazer(std::mem::take(bytes), held);
        }
    }
}

/// Use the same installation and font selection as the export session.
fn inject_scene_fonts(
    images: &mut serde_json::Map<String, Value>,
    choice: &fonts::Choice,
    osu_root: Option<&Path>,
    held: &HashSet<String>,
) {
    for (key, bytes) in fonts::scene_fonts(choice, osu_root) {
        // Font files may go as cache markers; the family name always ships.
        let bytes = if key == "__font_family__" { bytes } else { content_cache::ship(bytes, held) };
        images.insert(key.to_string(), Value::String(STANDARD.encode(bytes)));
    }
}

/// The scene fonts alone (same keys as a session byte map), for the
/// preview to parse once at start-up (`warmSceneFonts`) instead of in the
/// first session it builds. `cached` as for [`preview_load_bytes`].
#[tauri::command]
pub(crate) async fn scene_fonts(app: AppHandle, cached: Option<Vec<String>>) -> Value {
    let held = held_keys(cached);
    run_blocking(move || {
        let config = shell::config_store::load(&app);
        let mut images = serde_json::Map::new();
        let path = config.osu_path.clone().or_else(shell::osu_path::auto_detect);
        inject_scene_fonts(&mut images, &font_choice(&app, &config), path.as_deref().and_then(stable_root), &held);
        wrap_ok(json!({ "images": images }))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beatmap_resources::SetFiles;

    fn preview_selection(assets: &PreviewAssets) -> skin::LoadedSkin {
        let probe = |name: &str| {
            assert_eq!(name, skin::SELECTION);
            Some(STANDARD.decode(assets.images[name].as_str().unwrap()).unwrap())
        };
        skin::load_selection(&probe, 4).unwrap()
    }

    #[test]
    fn preview_handover_preserves_shared_fields_and_deferred_images() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let resources = beatmap_resources::collect(
            "[General]\nAudioFilename: missing-audio.mp3\nPreviewTime: 1200\n",
            &SetFiles::Folder(root.clone()),
        );
        let assets = PreviewAssets {
            stable_defaults: true,
            images: serde_json::Map::from_iter([(skin::SELECTION.into(), json!("selection"))]),
            deferred: json!({ "results": { "grade": "bytes" }, "select": {} }),
            deferred_names: vec!["grade".into()],
        };
        let songselect = songselect_data::SongSelect {
            payload: json!({ "title": "title" }),
            images: vec![("cover".into(), vec![0, 1, 2])],
        };
        let data = assets.into_payload("text", &resources, songselect, "date".into());
        assert_eq!(data, json!({
            "chart": "text",
            "stable_defaults": true,
            "audio_path": root.join("missing-audio.mp3"),
            "audio_missing": true,
            "preview_time_ms": 1200,
            "date_text": "date",
            "images": { (skin::SELECTION): "selection", "cover": "AAEC" },
            "deferred": { "results": { "grade": "bytes" }, "select": {} },
            "deferred_names": ["grade"],
            "songselect": { "title": "title" },
        }));
    }

    #[test]
    fn shared_result_frame_preserves_gameplay_animation_selection() {
        use skin::ElementKind::{Hit300g, RankingHit};
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(format!("hit-animation-{}.resources", std::process::id()));
        let (chart, text) = intro::tests::chart(1000, 0);
        let resources = beatmap_resources::collect(&text, &SetFiles::Folder(PathBuf::new()));
        let select = songselect_data::SongSelect::default();
        let first = Path::new("skin0/mania-hit300g-0.png");
        let second = Path::new("skin0/mania-hit300g-1.png");
        let fallback = Path::new("skin1/mania-hit300g@2x.png");
        let label = RankingHit { judgement: 0 };
        for broken in [false, true] {
            let stack = skin::SkinStack::test_hit_animation(&path, broken);
            let initial = stack.load(4);
            let assets = load_skin_payload(&stack, &chart, &resources, None, &Default::default(), &select).unwrap();
            let mut files = std::collections::HashMap::new();
            play_input::read_skin_files(&stack, initial.clone(), &select, |_, name, bytes| {
                files.insert(name, bytes);
            }).unwrap();
            std::fs::remove_file(&path).unwrap();

            for key in [first, second] {
                assert_eq!(assets.images.contains_key(key.to_str().unwrap()), !broken);
            }
            assert_eq!(assets.images.contains_key(fallback.to_str().unwrap()), broken);
            assert_eq!(assets.deferred["results"].get(first.to_str().unwrap()).is_some(), broken);
            assert_eq!(files.contains_key(second.to_str().unwrap()), !broken);
            let preview = preview_selection(&assets);
            let export = skin::load_selection(&|name| files.get(name).cloned(), 4).unwrap();
            let expected = if broken { vec![fallback] } else { vec![first, second] };
            let selection = |skin: &skin::LoadedSkin| {
                skin.found.iter().filter(|(k, _)| *k == Hit300g)
                    .map(|(_, path)| path.clone()).collect::<Vec<_>>()
            };
            assert_eq!(
                [selection(&initial), selection(&preview), selection(&export)],
                [expected.clone(), expected.clone(), expected],
                "initial, preview, export (broken = {broken})"
            );
            for loaded in [&initial, &preview, &export] {
                assert_eq!(loaded.path_of(&label), Some(first));
                assert!(loaded.from_stable.contains(&label));
                assert_eq!(loaded.from_stable.contains(&Hit300g), !broken);
                // With no user skin, the built-in layer triggers no missing-skin hint.
                assert!(!loaded.from_base.contains(&Hit300g));
                assert_eq!(loaded.rejected_stable.contains(&(Hit300g, second.to_owned())), broken);
                let frames = loaded.anims.iter().find(|(k, _)| *k == Hit300g);
                assert_eq!(frames.map(|(_, paths)| paths.len()), (!broken).then_some(2));
            }
        }
    }

    #[test]
    fn texture_selection_survives_the_preview_handover_and_deferred_loading() {
        use skin::TextureMode::{Hd, Sd, SdStrict};
        use std::fs;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp")
            .join(format!("texture-handover-{}", std::process::id()));
        let dirs = [root.join("top"), root.join("lower")];
        for dir in &dirs {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(dirs[0].join("skin.ini"), "[Mania]\nKeys: 4\nNoteImage0: custom\n").unwrap();
        for name in ["custom-0", "custom-1", "ranking-panel", "songselect-top"] {
            fs::write(dirs[0].join(format!("{name}.png")), b"sd").unwrap();
            fs::write(dirs[0].join(format!("{name}@2x.PNG")), b"hd").unwrap();
        }
        fs::write(dirs[0].join("mania-note2@2x.png"), b"top").unwrap();
        fs::write(dirs[1].join("mania-note2.png"), b"lower").unwrap();
        let (chart, text) = intro::tests::chart(1000, 0);
        let resources = beatmap_resources::collect(&text, &SetFiles::Folder(PathBuf::new()));
        for mode in [Hd, Sd, SdStrict] {
            let stack = skin::SkinStack::new(&dirs).with_texture_mode(mode);
            let assets = load_skin_payload(&stack, &chart, &resources, None, &Default::default(), &Default::default()).unwrap();
            assert!(!assets.stable_defaults);
            let suffix = if mode == Hd { "@2x.png" } else { ".png" };
            for frame in 0..2 {
                assert!(assets.images.contains_key(&format!("skin0/custom-{frame}{suffix}")));
            }
            for (group, name) in [("results", "ranking-panel"), ("select", "songselect-top")] {
                let key = format!("skin0/{name}{suffix}");
                assert!(assets.deferred_names.contains(&key));
                assert!(assets.deferred[group].get(&key).is_some());
            }
            let note = if mode == SdStrict { "skin1/mania-note2.png" } else { "skin0/mania-note2@2x.png" };
            assert!(assets.images.contains_key(note));
            assert!(assets.images.contains_key("skin2/mania-stage-left@2x.png"));
            let skin = preview_selection(&assets);
            assert_eq!(skin.path_of(&skin::ElementKind::Note { column: 1 }), Some(Path::new(note)));
            let panel = format!("skin0/ranking-panel{suffix}");
            assert_eq!(skin.path_of(&skin::ElementKind::RankingPanel), Some(Path::new(&panel)));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unused_small_badges_stay_out_of_preview_and_export_even_when_a_note_shares_the_file() {
        use skin::ElementKind::{Note, RankingGradeSmall};
        use std::{collections::HashMap, fs};

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp")
            .join(format!("badge-handover-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("skin.ini"), "[Mania]\nKeys: 4\nNoteImage0: ranking-x-small\n").unwrap();
        let shared = "skin0/ranking-x-small.png";
        let png = tiny_skia::Pixmap::new(4, 1).unwrap().encode_png().unwrap();
        fs::write(root.join("ranking-x-small.png"), &png).unwrap();
        let stack = skin::SkinStack::new(std::slice::from_ref(&root));
        let select = songselect_data::SongSelect {
            payload: json!({ "diffs": [{ "rank": 1, "silver": true }], "scores": [{ "grade": 2 }] }),
            ..Default::default()
        };
        let (chart, text) = intro::tests::chart(1000, 0);
        let resources = beatmap_resources::collect(&text, &SetFiles::Folder(PathBuf::new()));
        let assets = load_skin_payload(&stack, &chart, &resources, None, &Default::default(), &select).unwrap();
        let mut export = HashMap::new();
        play_input::read_skin_files(&stack, stack.load(4), &select, |_, name, bytes| {
            export.insert(name, bytes);
        }).unwrap();
        fs::remove_dir_all(root).unwrap();

        assert_eq!(export[shared], png);
        for name in assets.images.keys() {
            assert!(assets.deferred["select"].get(name).is_none());
            assert!(assets.deferred["results"].get(name).is_none());
        }
        assert!(assets.images.contains_key(shared));
        assert!(assets.deferred["select"].get(shared).is_none());
        let preview = preview_selection(&assets);
        for resolved in [preview, skin::load_selection(&|name| export.get(name).cloned(), 4).unwrap()] {
            assert_eq!(resolved.path_of(&Note { column: 0 }), Some(Path::new(shared)));
            for grade in 0..6 {
                let badge = RankingGradeSmall { grade };
                let needed = matches!(grade, 1 | 2);
                assert_eq!(resolved.path_of(&badge).is_some(), needed);
                assert_eq!(resolved.from_base.contains(&badge), needed);
                assert!(!resolved.missing.iter().any(|(kind, _)| *kind == badge));
            }
        }
        for (grade, needed) in [("s", true), ("a", true), ("b", false), ("c", false), ("d", false)] {
            let file = format!("skin1/ranking-{grade}-small@2x.png");
            assert_eq!(assets.deferred["select"].get(&file).is_some(), needed);
            assert_eq!(export.contains_key(&file), needed);
        }
    }

    #[test]
    fn silver_badges_sharing_notes_follow_the_selected_difficulty_in_both_handovers() {
        use skin::{ElementKind::{Note, SelectExtra}, SelectExtra::{SilverX, SilverS}};
        use std::{collections::HashMap, fs};

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp")
            .join(format!("silver-handover-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("skin.ini"),
            "[Mania]\nKeys: 4\nNoteImage0: ranking-xh-small\nNoteImage1: ranking-sh-small\n").unwrap();
        let badges = [(SilverX, "ranking-xh-small.png"), (SilverS, "ranking-sh-small.png")];
        let png = tiny_skia::Pixmap::new(4, 1).unwrap().encode_png().unwrap();
        for (_, name) in badges {
            fs::write(root.join(name), &png).unwrap();
        }
        let stack = skin::SkinStack::new(std::slice::from_ref(&root));
        let (chart, text) = intro::tests::chart(1000, 0);
        let resources = beatmap_resources::collect(&text, &SetFiles::Folder(PathBuf::new()));
        for rank in 0..2 {
            let select = songselect_data::SongSelect {
                payload: json!({ "diffs": [{ "rank": rank, "silver": true }] }),
                ..Default::default()
            };
            let assets = load_skin_payload(&stack, &chart, &resources, None, &Default::default(), &select).unwrap();
            let mut export = HashMap::new();
            play_input::read_skin_files(&stack, stack.load(4), &select, |_, name, bytes| {
                export.insert(name, bytes);
            }).unwrap();
            let preview = preview_selection(&assets);
            let native = skin::load_selection(&|name| export.get(name).cloned(), 4).unwrap();
            for (column, (extra, name)) in badges.into_iter().enumerate() {
                let key = skin::layer_key(0, name);
                assert_eq!(export[&key], png);
                assert_eq!(assets.images[&key], STANDARD.encode(&png));
                assert!(assets.deferred["select"].get(&key).is_none());
                let path = Path::new(&key);
                for resolved in [&preview, &native] {
                    assert_eq!(resolved.path_of(&Note { column }), Some(path));
                    assert_eq!(resolved.path_of(&SelectExtra(extra)), (rank == column).then_some(path));
                }
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opening_payload_keeps_names_and_sends_only_visible_images() {
        let stack = skin::SkinStack::new(&[]);
        for (first, visible) in [(1000, false), (9602, true)] {
            let (chart, text) = intro::tests::chart(first, 1);
            let resources = beatmap_resources::collect(&text, &beatmap_resources::SetFiles::Folder(PathBuf::new()));
            let PreviewAssets { images, deferred_names: names, .. } =
                load_skin_payload(&stack, &chart, &resources, None, &Default::default(), &Default::default()).unwrap();
            for file in ["skin0/play-skip@2x.png", "skin0/ready@2x.png"] {
                assert_eq!(images.contains_key(file), visible);
                assert_eq!(names.iter().any(|name| name == file), !visible);
            }
        }
    }
}
