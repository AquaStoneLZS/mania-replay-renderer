// osu!mania replay renderer — Tauri v2 library (native host) + WASM
// preview module (webview host). The judgement/rendering core (osr/osu/
// judge/score/skin/render) is host-agnostic; the native shell (skin.ini,
// osu! discovery, config, Tauri commands) lives under shell/ and is
// compiled only for non-wasm targets.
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
use std::path::{Path, PathBuf};

#[cfg(not(target_arch = "wasm32"))]
use serde_json::{json, Value};
#[cfg(not(target_arch = "wasm32"))]
use tauri::{AppHandle, Manager};

#[cfg(not(target_arch = "wasm32"))]
fn wrap_ok(data: Value) -> Value {
    json!({ "success": true, "data": data })
}

#[cfg(not(target_arch = "wasm32"))]
fn wrap_err(msg: &str) -> Value {
    json!({ "success": false, "error": msg })
}

#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn osu_detect_path() -> Value {
    wrap_ok(json!({ "path": shell::osu_path::auto_detect() }))
}

/// Check a manually picked osu! folder (osu!.exe or osu!.db inside; a
/// subfolder such as Songs or Skins resolves to the install root above it).
/// Nothing is saved here: the caller stores the returned `path`.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn osu_resolve_path(path: String) -> Value {
    match shell::osu_path::resolve_osu_dir(Path::new(&path)) {
        Ok(root) => wrap_ok(json!({
            "path": root.to_string_lossy(),
            "adjusted": root != Path::new(&path),
        })),
        Err(e) => wrap_err(&e),
    }
}

/// Whether an osu!lazer install was found (render-mode dropdown).
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn lazer_installed() -> Value {
    wrap_ok(json!({ "installed": lazer::install::app_dir().is_some() }))
}

#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn osu_global_offset(osu_path: String) -> Value {
    wrap_ok(json!({ "offset_ms": shell::osu_path::global_offset_ms(Path::new(&osu_path)) }))
}

#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn game_aspect_ratio(app: AppHandle, osu_path: Option<String>, render_mode: String) -> Value {
    let aspect = shell::aspect::detect(&render_mode, osu_path.as_deref().map(Path::new), |index| {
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
    wrap_ok(json!({ "aspect": aspect }))
}

#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn skins_list(osu_path: String) -> Value {
    wrap_ok(json!({ "skins": shell::skin_scanner::scan_skins(&osu_path) }))
}

/// Song-select library: mania difficulty sets grouped from osu!.db,
/// merged with the imported library ("library::" folder keys). One row
/// per set folder — the per-difficulty detail (stars/keys/stats) loads on
/// demand via [`song_diffs`], keeping this payload (~10⁴ sets) small enough
/// for one IPC round trip.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn songs_list(app: AppHandle, osu_path: String) -> Value {
    let entries = {
        let resident = app.state::<std::sync::Mutex<DbResident>>();
        let mut guard = match resident.lock() {
            Ok(g) => g,
            Err(_) => return wrap_err("db cache lock poisoned"),
        };
        match cached_osu_entries(&mut guard, Path::new(&osu_path)) {
            Ok(e) => e,
            Err(e) => return wrap_err(&e),
        }
    };
    let mut sets: indexmap::IndexMap<String, serde_json::Value> = indexmap::IndexMap::new();
    for e in entries.iter().filter(|e| e.mode == 3) {
        // A set without a folder (bare .osu in Songs) falls back to its own
        // file name as the grouping key.
        let key = if e.folder_name.is_empty() { e.filename.clone() } else { e.folder_name.clone() };
        let keys = e.cs.round().max(1.0) as i64;
        sets.entry(key.clone()).and_modify(|set| {
            set["count"] = json!(set["count"].as_i64().unwrap_or(0) + 1);
            if let Some(arr) = set["keys"].as_array_mut() {
                if !arr.iter().any(|k| k.as_i64() == Some(keys)) {
                    arr.push(json!(keys));
                }
            }
        }).or_insert_with(|| {
            json!({
                "folder": key,
                "title": e.title,
                "artist": e.artist,
                "creator": e.creator,
                "count": 1,
                "keys": [keys],
            })
        });
    }
    // 导入库合并：后追加，键数筛选与详情走同构字段。
    if let Ok(data_dir) = app.path().app_local_data_dir() {
        for e in shell::import::read_index(&data_dir.join("library")) {
            let key = format!("library::{}", e.folder);
            let keys = e.keys.max(1) as i64;
            sets.entry(key.clone()).and_modify(|set| {
                set["count"] = json!(set["count"].as_i64().unwrap_or(0) + 1);
                if let Some(arr) = set["keys"].as_array_mut() {
                    if !arr.iter().any(|k| k.as_i64() == Some(keys)) {
                        arr.push(json!(keys));
                    }
                }
            }).or_insert_with(|| {
                json!({
                    "folder": key,
                    "title": e.title,
                    "artist": e.artist,
                    "creator": "",
                    "count": 1,
                    "keys": [keys],
                })
            });
        }
    }
    wrap_ok(json!({ "sets": sets.values().collect::<Vec<_>>() }))
}

/// Per-difficulty detail for one set folder (谱面信息栏 + 难度列表):
/// stable's recorded stats, no re-computation. Chart paths resolve against
/// Songs for the Auto entry. "library::" folders (imported packs) read
/// the .osu files directly — same shape, stats from a fresh parse, no
/// stars (this app does not compute them).
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn song_diffs(app: AppHandle, osu_path: String, folder: String) -> Value {
    if let Some(lib_folder) = folder.strip_prefix("library::") {
        let Some(data_dir) = app.path().app_local_data_dir().ok() else {
            return wrap_err("no app data dir");
        };
        let library_root = data_dir.join("library");
        let diffs: Vec<serde_json::Value> = shell::import::read_index(&library_root)
            .into_iter()
            .filter(|e| e.folder == lib_folder)
            .filter_map(|e| {
                let chart_path = library_root.join(&e.path);
                let text = std::fs::read_to_string(&chart_path).ok()?;
                let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                let chart = osu::Beatmap::parse(text).ok()?;
                let bpm = chart
                    .timing_points
                    .iter()
                    .find_map(|tp| match tp {
                        crate::osu::TimingPoint::Uninherited { beat_length, .. } => {
                            Some(60_000.0 / *beat_length)
                        }
                        _ => None,
                    })
                    .unwrap_or(0.0);
                // mania 物件普查：tap / LN（库谱面不走 db 的圈滑转语义）。
                let mut taps = 0i64;
                let mut holds = 0i64;
                for o in &chart.hit_objects {
                    match o.kind {
                        crate::osu::ObjectKind::Circle { .. } => taps += 1,
                        crate::osu::ObjectKind::Hold { .. } => holds += 1,
                        _ => {}
                    }
                }
                Some(json!({
                    "md5": e.md5,
                    "version": e.version,
                    "keys": e.keys.max(1),
                    "stars": serde_json::Value::Null,
                    "ar": chart.approach_rate,
                    "od": chart.overall_difficulty,
                    "hp": chart.hp_drain,
                    "bpm": bpm,
                    "drain_s": serde_json::Value::Null,
                    "total_ms": chart.hit_objects.last().map(|o| o.time_ms as i64).unwrap_or(0),
                    "circles": taps,
                    "sliders": holds,
                    "spinners": 0,
                    "chart_path": chart_path.to_string_lossy(),
                }))
            })
            .collect();
        return wrap_ok(json!({ "diffs": diffs }));
    }
    let entries = {
        let resident = app.state::<std::sync::Mutex<DbResident>>();
        let mut guard = match resident.lock() {
            Ok(g) => g,
            Err(_) => return wrap_err("db cache lock poisoned"),
        };
        match cached_osu_entries(&mut guard, Path::new(&osu_path)) {
            Ok(e) => e,
            Err(e) => return wrap_err(&e),
        }
    };
    let songs_dir = Path::new(&osu_path).join("Songs");
    let diffs: Vec<serde_json::Value> = entries
        .iter()
        .filter(|e| e.mode == 3)
        .filter(|e| {
            if e.folder_name.is_empty() { e.filename == folder } else { e.folder_name == folder }
        })
        // 脏库条目（db 残留已删谱）不进难度列表——点了开始只会报错。
        .filter(|e| {
            let dir = if e.folder_name.is_empty() { songs_dir.clone() } else { songs_dir.join(&e.folder_name) };
            dir.join(&e.filename).exists()
        })
        .map(|e| {
            let chart_dir = if e.folder_name.is_empty() {
                songs_dir.clone()
            } else {
                songs_dir.join(&e.folder_name)
            };
            json!({
                "md5": e.md5,
                "version": e.version,
                "keys": e.cs.round().max(1.0) as i64,
                "stars": e.stars,
                "ar": e.ar,
                "od": e.od,
                "hp": e.hp,
                "bpm": e.bpm,
                "drain_s": e.drain_time,
                "total_ms": e.total_time,
                "circles": e.hitcircles,
                "sliders": e.sliders,
                "spinners": e.spinners,
                "chart_path": chart_dir.join(&e.filename).to_string_lossy(),
            })
        })
        .collect();
    wrap_ok(json!({ "diffs": diffs }))
}

/// Local leaderboard for one beatmap MD5 (read-only scores.db).
/// Raw counts ship as recorded; acc/rank presentation computes in the UI.

/// db 常驻缓存（stable 同款"读一次常驻进程、永不淘汰"）：键 = 文件
/// 身份（mtime+大小），失配才重读。Tauri State 持有（Mutex 包裹）。
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct DbResident {
    osu: Option<(
        PathBuf,
        std::time::SystemTime,
        u64,
        std::sync::Arc<Vec<osu_db::BeatmapEntry>>,
    )>,
    scores: Option<(
        PathBuf,
        std::time::SystemTime,
        u64,
        std::sync::Arc<Vec<(String, Vec<scores_db::ScoreEntry>)>>,
    )>,
}

#[cfg(not(target_arch = "wasm32"))]
fn file_stamp(p: &Path) -> Result<(std::time::SystemTime, u64), String> {
    let m = std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok((
        m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
        m.len(),
    ))
}

/// osu!.db 条目（常驻缓存优先，mtime/大小失配才重读）。
#[cfg(not(target_arch = "wasm32"))]
fn cached_osu_entries(
    resident: &mut DbResident,
    osu_path: &Path,
) -> Result<std::sync::Arc<Vec<osu_db::BeatmapEntry>>, String> {
    let db_path = osu_path.join("osu!.db");
    let (mtime, len) = file_stamp(&db_path)?;
    let fresh = resident
        .osu
        .as_ref()
        .is_some_and(|(path, m, l, _)| *path == db_path && *m == mtime && *l == len);
    if !fresh {
        let entries = osu_db::read_file(osu_path)?;
        resident.osu = Some((db_path, mtime, len, std::sync::Arc::new(entries)));
    }
    Ok(std::sync::Arc::clone(
        &resident.osu.as_ref().expect("just refreshed").3,
    ))
}

/// scores.db 组表（同上）。
#[cfg(not(target_arch = "wasm32"))]
fn cached_scores(
    resident: &mut DbResident,
    osu_path: &Path,
) -> Result<std::sync::Arc<Vec<(String, Vec<scores_db::ScoreEntry>)>>, String> {
    let db_path = osu_path.join("scores.db");
    let (mtime, len) = file_stamp(&db_path)?;
    let fresh = resident
        .scores
        .as_ref()
        .is_some_and(|(path, m, l, _)| *path == db_path && *m == mtime && *l == len);
    if !fresh {
        let entries = scores_db::read_file(osu_path)?;
        resident.scores = Some((db_path, mtime, len, std::sync::Arc::new(entries)));
    }
    Ok(std::sync::Arc::clone(
        &resident.scores.as_ref().expect("just refreshed").3,
    ))
}

/// 本地成绩（选曲榜单 + 游玩内排行榜）：常驻缓存读 scores.db 取该谱面的
/// 条目；读不到 = 空榜。
#[cfg(not(target_arch = "wasm32"))]
fn local_scores(app: &AppHandle, osu_path: &Path, md5: &str) -> Vec<scores_db::ScoreEntry> {
    let resident = app.state::<std::sync::Mutex<DbResident>>();
    let Ok(mut guard) = resident.lock() else { return Vec::new() };
    cached_scores(&mut guard, osu_path).ok()
        .and_then(|all| scores_db::find(&all, md5).map(<[_]>::to_vec))
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn scores_list(
    app: tauri::AppHandle,
    osu_path: String,
    md5: String,
) -> Value {
    let entries = {
        let resident = app.state::<std::sync::Mutex<DbResident>>();
        let mut guard = match resident.lock() {
            Ok(g) => g,
            Err(_) => return wrap_err("db cache lock poisoned"),
        };
        match cached_scores(&mut guard, Path::new(&osu_path)) {
            Ok(e) => e,
            Err(e) => return wrap_err(&e),
        }
    };
    let scores = scores_db::find(&entries, &md5).unwrap_or(&[]);
    let rows: Vec<serde_json::Value> = scores
        .iter()
        .map(|s| {
            json!({
                "player": s.player_name,
                "mode": s.mode,
                "score": s.score,
                "combo": s.max_combo,
                "perfect": s.perfect,
                "mods": s.mods,
                "counts": [s.count_300, s.count_100, s.count_50, s.count_geki, s.count_katu, s.count_miss],
            })
        })
        .collect();
    wrap_ok(json!({ "scores": rows }))
}

#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn skin_ini_read(osu_path: String, skin_name: String) -> Value {
    let skin_dir = shell::osu_path::get_skin_path(&osu_path, &skin_name);
    let sections = shell::ini_reader::read_skin_ini(&skin_dir.to_string_lossy());
    wrap_ok(json!({ "sections": sections }))
}

/// One-shot byte handover for the WASM preview: the webview calls this ONCE
/// per open, receiving the replay/chart/skin files; every subsequent frame
/// renders inside the webview (zero cross-process latency). Skin images are
/// keyed by their path RELATIVE to the skin root (the wasm probe's key).
/// `cached`: content keys the preview still holds; those skin images and
/// scene fonts go as cache markers (`content_cache`). Runs off the main
/// thread, so the window keeps painting the loading card.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn preview_load_bytes(
    app: AppHandle,
    osr_path: String,
    skin_names: Vec<String>,
    cached: Option<Vec<String>>,
) -> Value {
    let held = held_keys(cached);
    run_blocking(move || preview_load_bytes_blocking(app, osr_path, skin_names, &held)).await
}

/// The content keys a load command was told the preview holds.
#[cfg(not(target_arch = "wasm32"))]
fn held_keys(cached: Option<Vec<String>>) -> std::collections::HashSet<String> {
    cached.unwrap_or_default().into_iter().collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn preview_load_bytes_blocking(
    app: AppHandle,
    osr_path: String,
    skin_names: Vec<String>,
    held: &std::collections::HashSet<String>,
) -> Value {
    use base64::Engine as _;
    let config = shell::config_store::load(&app);
    // Without a stable install (lazer-only users) there is no osu!.db and no
    // stable skin or score; charts still come from the imported or lazer
    // library.
    let osu_path = config.osu_path.clone().or_else(shell::osu_path::auto_detect);
    let engine = base64::engine::general_purpose::STANDARD;

    let Ok(osr_bytes) = std::fs::read(&osr_path) else {
        return wrap_err("cannot read .osr file");
    };
    let replay = match osr::Replay::parse(&osr_bytes) {
        Ok(r) => r,
        Err(e) => return wrap_err(&format!("replay parse failed: {e}")),
    };
    let entries = match &osu_path {
        Some(osu_path) => {
            let resident = app.state::<std::sync::Mutex<DbResident>>();
            let mut guard = match resident.lock() {
                Ok(g) => g,
                Err(_) => return wrap_err("db cache lock poisoned"),
            };
            // An unreadable osu!.db is "no stable library": the lookup goes
            // on to the imported packs and the lazer library.
            osu_db::or_no_stable(cached_osu_entries(&mut guard, Path::new(osu_path)))
        }
        None => std::sync::Arc::new(Vec::new()),
    };
    // Chart resolution: osu!.db first, then the imported library's MD5 index
    // (按 .osu 内容 MD5 入索引，.osr 自动配对), then the lazer
    // library (decision D14).
    const NOT_FOUND: &str =
        "beatmap MD5 not found (is the map in your Songs or lazer library, or imported as .osz?)";
    let mut ss_md5: Option<String> = None; // 查榜键 = db entry md5（权威）
    let mut lazer_files = None; // the set's files when the chart is lazer's
    let entry = osu_db::find(&entries, &replay.beatmap_md5);
    let chart_path = match (entry, &osu_path) {
        (Some(entry), Some(osu_path)) => {
            if entry.mode != 3 {
                return wrap_err("the beatmap is not an osu!mania chart");
            }
            if entry.folder_name.is_empty() {
                ss_md5 = Some(entry.md5.clone());
                Path::new(osu_path).join("Songs").join(&entry.filename)
            } else {
                ss_md5 = Some(entry.md5.clone());
                Path::new(osu_path)
                    .join("Songs")
                    .join(&entry.folder_name)
                    .join(&entry.filename)
            }
        }
        _ => {
            let library_root = match app.path().app_local_data_dir() {
                Ok(d) => d.join("library"),
                Err(e) => return wrap_err(&format!("no app data dir: {e}")),
            };
            let hit = shell::import::read_index(&library_root)
                .into_iter()
                .find(|e| e.md5.eq_ignore_ascii_case(&replay.beatmap_md5));
            match hit {
                Some(e) => library_root.join(&e.path),
                None => match lazer::library::lookup(&replay.beatmap_md5) {
                    Ok(Some(found)) => {
                        lazer_files = Some(found.files);
                        found.chart
                    }
                    Ok(None) => return wrap_err(NOT_FOUND),
                    Err(e) => return wrap_err(&format!("{NOT_FOUND}; lazer library: {e}")),
                },
            }
        }
    };
    let files = lazer_files.unwrap_or_else(|| {
        beatmap_resources::SetFiles::Folder(chart_path.parent().unwrap_or(Path::new(".")).to_path_buf())
    });
    let chart_text = match std::fs::read_to_string(&chart_path) {
        Ok(t) => t,
        Err(e) => return wrap_err(&format!("cannot read chart: {e}")),
    };
    let chart_text = chart_text
        .strip_prefix('\u{feff}')
        .unwrap_or(&chart_text)
        .to_string();
    let chart = match osu::Beatmap::parse(&chart_text) {
        Ok(c) => c,
        Err(e) => return wrap_err(&format!("chart parse failed: {e}")),
    };
    if let Err(e) = replay.column_order(chart.circle_size.round() as usize) {
        return wrap_err(&e);
    }
    // Audio (and later every chart sidecar) resolves through the shared
    // resource layer: the chart's own directory, or its lazer set.
    let resources = beatmap_resources::collect(&chart_text, &files);
    let audio_path = resources
        .audio_path
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    // 选曲场景数据：组难度 + 本地排行榜。查榜键优先 db entry
    // md5（osu!.db 落后于盘上文件时，文件重算键会查空）。
    let chart_md5 = ss_md5.unwrap_or_else(|| {
        use md5::{Digest, Md5};
        let mut h = Md5::new();
        if let Ok(bytes) = std::fs::read(&chart_path) {
            h.update(&bytes);
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
    });
    let (ss_entries, ss_folder) = replay_set(&entries, &chart_md5, &files);
    let songselect = songselect_data::build(
        &ss_entries,
        ss_folder.as_deref(),
        &chart_md5,
        &chart,
        &chart_path,
        &files,
        Path::new(osu_path.as_deref().unwrap_or(".")),
        &replay.player_name,
        &config.profile(),
        &osu_path
            .as_deref()
            .map(|osu_path| local_scores(&app, Path::new(osu_path), &chart_md5))
            .unwrap_or_default(),
        Some(&replay),
        replay.rate(),
    );
    let date_text = format_osr_date_unix(
        (replay.timestamp_ticks - 621_355_968_000_000_000) / 10_000,
    );

    // Ship ONLY the files the skin resolution actually picked. The naive
    // "read every image under the skin directory" walk pulled in ~959
    // files (multi-variant skin packs) — tens of MB of base64 over one
    // IPC call, which dies silently. Resolve first (native filesystem),
    // then hand over exactly those bytes; the wasm probe's candidate names
    // all match this list (found names carry the @2x marker).
    let stack = match &osu_path {
        Some(osu_path) => skin_stack(osu_path, &skin_names).with_stable_effects(Path::new(osu_path)),
        None => skin::SkinStack::new(&[]),
    };
    let (mut images, deferred, deferred_names) = match load_skin_payload(
        &stack,
        &chart,
        &resources,
        Some(&replay),
        held,
    ) {
        Ok(v) => v,
        Err(e) => return wrap_err(&e),
    };

    // 谱面 BG（静态背景，hub 域 L0）：伪键 __bg__.png 搭 images 货运，
    // wasm probe 同名取用（渲染器静态层底层绘制）。
    if let Some(bg_ref) = &resources.background {
        match std::fs::read(&bg_ref.path) {
            Ok(bytes) if bytes.len() <= 24 * 1024 * 1024 => {
                images.insert("__bg__.png".to_string(), json!(engine.encode(bytes)));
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

    inject_scene_fonts(&mut images, &font_choice(&app, &config), held);
    for (name, bytes) in songselect.images {
        images.insert(name, json!(engine.encode(bytes)));
    }

    wrap_ok(json!({
        "osr": engine.encode(osr_bytes),
        "chart": chart_text,
        "chart_path": chart_path.to_string_lossy(),
        "global_offset_ms": osu_path
            .as_deref()
            .and_then(|osu_path| shell::osu_path::global_offset_ms(Path::new(osu_path))),
        "local_offset_ms": entry.map(|e| e.local_offset_ms),
        "images": images,
        "deferred": deferred,
        "deferred_names": deferred_names,
        "audio_path": audio_path,
        "preview_time_ms": resources.preview_time_ms,
        "songselect": songselect.payload,
        "date_text": date_text,
        // 玩家名（前端谱面信息面板的来源行）。
        "player": replay.player_name.as_str(),
        // 打开回放时计分模式跟随回放本身（v1 / v2 / lazer）。
        "score_mode": replay.native_score_mode(),
        // 识别到的 mod 缩写（信息栏 mod 标签）。
        "mods": replay.display_mods(),
    }))
}

/// The skin stack for a list of skin folder names (top priority first);
/// the built-in default skin is always the bottom layer.
#[cfg(not(target_arch = "wasm32"))]
fn skin_stack(osu_path: &str, skin_names: &[String]) -> skin::SkinStack {
    let dirs: Vec<PathBuf> = skin_names
        .iter()
        .filter(|name| !name.is_empty() && !name.contains(['/', '\\']) && *name != "..")
        .map(|name| shell::osu_path::get_skin_path(osu_path, name))
        .collect();
    skin::SkinStack::new(&dirs)
}

/// Skin bytes for one wasm handover: every layer's skin.ini plus the
/// resolved element images, base64-keyed by their layer key
/// (`skin::layer_key`, the wasm probe's key). Shared by the replay and
/// the auto (chart-only) entry.
/// 分批：返回值第二项 = 结算/选曲家族的延迟货运（游玩首帧不需要）；
/// 第三项 = 延迟家族的 found 名单（仅名字不带字节——wasm ctor 以空字节
/// 占位播种，探针命中即记 found，真实字节随后经 loadSkinElement 热更新；
/// 占位名字为后续上传保留贴图槽位）。
#[cfg(not(target_arch = "wasm32"))]
fn load_skin_payload(
    stack: &skin::SkinStack,
    chart: &osu::Beatmap,
    resources: &beatmap_resources::BeatmapResources,
    replay: Option<&osr::Replay>,
    held: &std::collections::HashSet<String>,
) -> Result<(serde_json::Map<String, Value>, Value, Vec<String>), String> {
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    let mut images = serde_json::Map::new();
    let mut def_results = serde_json::Map::new();
    let mut def_select = serde_json::Map::new();
    let mut def_names = Vec::new();
    // Keep unused opening names visible to the resolver without sending
    // whole animations over IPC. A shared path can still carry real bytes
    // for another element; image_map never overwrites those with a placeholder.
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
    read_skin_files(stack, loaded, |kind, name, bytes| {
        // Element images may go as cache markers; skin.ini always ships.
        let bytes = if kind.is_some() { content_cache::ship(bytes, held) } else { bytes };
        let encoded = json!(engine.encode(bytes));
        match kind.as_ref().map(crate::skin::family_of) {
            Some(1) => {
                def_results.insert(name.clone(), encoded);
                def_names.push(name);
            }
            Some(2) => {
                def_select.insert(name.clone(), encoded);
                def_names.push(name);
            }
            _ => {
                images.insert(name.clone(), encoded);
            }
        };
    })?;
    Ok((
        images,
        json!({ "results": def_results, "select": def_select }),
        def_names,
    ))
}

/// Hand every file the stacked skin load needs to `consume`: each layer's
/// skin.ini (kind `None`) and every resolved element file.
#[cfg(not(target_arch = "wasm32"))]
fn read_skin_files(
    stack: &skin::SkinStack,
    loaded: skin::LoadedSkin,
    mut consume: impl FnMut(Option<skin::ElementKind>, String, Vec<u8>),
) -> Result<(), String> {
    for layer in 0..stack.layers() {
        let key = skin::layer_key(layer, "skin.ini");
        let bytes = stack.read(&key).unwrap_or_default();
        consume(None, key, bytes);
    }
    for (kind, name) in loaded.found {
        let name = name.to_string_lossy().to_string();
        let bytes = stack
            .read(&name)
            .ok_or_else(|| format!("skin file {name} unreadable"))?;
        consume(Some(kind), name, bytes);
    }
    Ok(())
}


/// Chart-only handover for the AUTO preview: same payload shape as
/// [`preview_load_bytes`] minus the `.osr` — the webview replaces the
/// replay with the synthetic autoplay stream; `rate` comes from the UI
/// (there are no .osr mods to read).
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn preview_load_chart(
    app: AppHandle,
    chart_path: String,
    skin_names: Vec<String>,
    rate: f32,
    cached: Option<Vec<String>>,
) -> Value {
    let held = held_keys(cached);
    run_blocking(move || preview_load_chart_blocking(app, chart_path, skin_names, rate, &held)).await
}

#[cfg(not(target_arch = "wasm32"))]
fn preview_load_chart_blocking(
    app: AppHandle,
    chart_path: String,
    skin_names: Vec<String>,
    rate: f32,
    held: &std::collections::HashSet<String>,
) -> Value {
    let config = shell::config_store::load(&app);
    // Optional, as for a replay: lazer-only users have no stable library.
    let osu_path = config.osu_path.clone().or_else(shell::osu_path::auto_detect);

    let chart_text = match std::fs::read_to_string(&chart_path) {
        Ok(t) => t,
        Err(_) => return wrap_err("cannot read chart file"),
    };
    let chart_text = chart_text
        .strip_prefix('\u{feff}')
        .unwrap_or(&chart_text)
        .to_string();
    let chart = match osu::Beatmap::parse(&chart_text) {
        Ok(c) => c,
        Err(e) => return wrap_err(&format!("chart parse failed: {e}")),
    };
    if chart.mode != 3 {
        return wrap_err("the beatmap is not an osu!mania chart");
    }
    if let Err(e) = judge::check_keys(chart.circle_size.round() as usize) {
        return wrap_err(&e);
    }
    let chart_md5 = {
        use md5::{Digest, Md5};
        let mut h = Md5::new();
        if let Ok(bytes) = std::fs::read(&chart_path) {
            h.update(&bytes);
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    // Audio (and later every chart sidecar) resolves through the shared
    // resource layer: the chart's own directory, or its lazer set.
    let files = match export::chart_files(Path::new(&chart_path), &chart_md5) {
        Ok(files) => files,
        Err(e) => return wrap_err(&e),
    };
    let resources = beatmap_resources::collect(&chart_text, &files);
    let audio_path = resources
        .audio_path
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    let stack = match &osu_path {
        Some(osu_path) => skin_stack(osu_path, &skin_names).with_stable_effects(Path::new(osu_path)),
        None => skin::SkinStack::new(&[]),
    };
    let (mut images, deferred, deferred_names) =
        match load_skin_payload(&stack, &chart, &resources, None, held) {
            Ok(v) => v,
            Err(e) => return wrap_err(&e),
        };

    // 谱面 BG（hub 域 L0）：与回放入口同款货运。
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    if let Some(bg_ref) = &resources.background {
        match std::fs::read(&bg_ref.path) {
            Ok(bytes) if bytes.len() <= 24 * 1024 * 1024 => {
                images.insert("__bg__.png".to_string(), json!(engine.encode(bytes)));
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

    inject_scene_fonts(&mut images, &font_choice(&app, &config), held);

    // 选曲场景数据（auto）：同包难度 + 按 .osu 文件 MD5 查榜。
    let songselect = {
        let osu_root = osu_path.as_deref().map(Path::new);
        let db = {
            let resident = app.state::<std::sync::Mutex<DbResident>>();
            osu_root
                .and_then(|root| cached_osu_entries(&mut *resident.lock().ok()?, root).ok())
                .unwrap_or_default()
        };
        let (entries, folder) = auto_set(&db, &chart_md5, Path::new(&chart_path), &files);
        songselect_data::build(
            &entries,
            folder.as_deref(),
            &chart_md5,
            &chart,
            Path::new(&chart_path),
            &files,
            osu_root.unwrap_or(Path::new(".")),
            // Autoplay has no player: the user panel shows only the name
            // set in the app settings.
            "",
            &config.profile(),
            &osu_root.map(|root| local_scores(&app, root, &chart_md5)).unwrap_or_default(),
            None,
            rate,
        )
    };
    for (name, bytes) in songselect.images {
        images.insert(name, json!(engine.encode(bytes)));
    }
    wrap_ok(json!({
        "chart": chart_text,
        "images": images,
        "deferred": deferred,
        "deferred_names": deferred_names,
        "audio_path": audio_path,
        "preview_time_ms": resources.preview_time_ms,
        "songselect": songselect.payload,
        "date_text": auto_date_text(),
    }))
}

/// Skin sound file for UI moments (results applause, osu! wiki
/// "Skinning/Sounds": played on the ranking screen). Sounds are NOT part of
/// the wasm skin payload (the renderer never draws them) — this rides its
/// own command and returns the first candidate found in the highest skin of
/// the stack that has one, as base64, or nulls when none does (silent
/// degradation; the built-in default skin ships no sounds).
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn skin_sound_read(osu_path: String, skin_names: Vec<String>, names: Vec<String>) -> Value {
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
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn lazer_sample_read(name: String) -> Value {
    use base64::Engine as _;
    match lazer::play::sample(&name) {
        Some(bytes) => wrap_ok(json!({ "b64": base64::engine::general_purpose::STANDARD.encode(bytes) })),
        None => wrap_ok(json!({ "b64": null })),
    }
}

/// lazer UI samples behind the interface's hover/click sounds
/// (`src/js/core/sfx.js`), names as lazer's `AudioManager.Samples` takes
/// them. The sample per control follows lazer source
/// `osu.Game/Graphics/UserInterface/HoverSampleSet.cs`,
/// `HoverClickSounds.cs` and the screens that play the rest.
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn lazer_ui_samples() -> Value {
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
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn import_package(app: AppHandle, osu_path: String, path: String, render_mode: Option<String>) -> Value {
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
            let library_root = match app.path().app_local_data_dir() {
                Ok(d) => d.join("library"),
                Err(e) => return wrap_err(&format!("no app data dir: {e}")),
            };
            shell::import::import_chart_pack(&bytes, &library_root, &stem)
        }
    };
    match result {
        Ok((report, _)) => wrap_ok(json!({
            "kind": kind,
            "charts": report.charts,
            "dest": report.dest.to_string_lossy(),
        })),
        Err(e) => wrap_err(&e),
    }
}

/// The lazer-mode skin store: this app's own copies of skins imported in
/// lazer mode (lazer's data folder is never written).
#[cfg(not(target_arch = "wasm32"))]
fn lazer_skin_store(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_local_data_dir().map(|d| d.join("lazer-skins")).map_err(|e| format!("no app data dir: {e}"))
}

/// Skins the lazer-mode stack can use, in lazer's dropdown order: the
/// built-ins and lazer's own skins (`lazer:<guid>`), then skins imported
/// here (`import:<id>`), then stable skin folders (`stable:<folder>`,
/// imported on first use). `current` is the skin lazer itself starts with.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn lazer_skins_list(app: AppHandle, osu_path: String) -> Value {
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
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn lazer_skin_import_folder(app: AppHandle, osu_path: String, folder: String) -> Value {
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

/// The lazer gameplay scene of a chart under a lazer-mode stack (none =
/// the skin lazer starts with): stage lookups, component providers and the
/// user's lazer settings, for the preview's `setLazerScene`.
/// `cached` as for [`preview_load_bytes`]: held texture files go as cache
/// markers (sounds and glyph tables always ship).
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn lazer_play_scene(
    app: AppHandle,
    chart_path: String,
    stack: Option<Vec<String>>,
    osr_path: Option<String>,
    auto_rate: f64,
    cached: Option<Vec<String>>,
) -> Value {
    let held = held_keys(cached);
    run_blocking(move || {
        let store = lazer_skin_store(&app).ok();
        let profile = shell::config_store::load(&app).profile();
        match lazer::play::scene_spec_with_profile(
            Path::new(&chart_path), stack.as_deref(), store.as_deref(), osr_path.as_deref().map(Path::new), auto_rate, &profile,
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
#[cfg(not(target_arch = "wasm32"))]
fn ship_lazer_textures(spec: &mut lazer_play::SceneSpec, held: &std::collections::HashSet<String>) {
    if held.is_empty() {
        return;
    }
    let textures: std::collections::HashSet<&str> = spec.textures.iter().map(|t| t.file.as_str()).collect();
    for (name, bytes) in &mut spec.files {
        if textures.contains(name.as_str()) && !spec.sounds.files.contains(name) {
            *bytes = content_cache::ship_lazer(std::mem::take(bytes), held);
        }
    }
}

/// The date an Auto play shows: now.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn auto_date_text() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    format_osr_date_unix(now.map_or(0, |d| d.as_millis() as i64))
}

/// Format the replay's UTC timestamp using the user's local date and time.
#[cfg(not(target_arch = "wasm32"))]
fn format_osr_date_unix(unix_ms: i64) -> String {
    #[cfg(windows)]
    if let Some(local) = windows_replay_date(unix_ms) {
        return local;
    }

    let secs = unix_ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (h, mi, sec) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y}/{m}/{d} {h}:{mi:02}:{sec:02}")
}

#[cfg(windows)]
fn windows_replay_date(unix_ms: i64) -> Option<String> {
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx},
    };

    const FILETIME_UNIX_EPOCH_MS: i64 = 11_644_473_600_000;
    let ticks = u64::try_from(unix_ms.checked_add(FILETIME_UNIX_EPOCH_MS)?.checked_mul(10_000)?).ok()?;
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // The conversion writes into initialized, independent buffers. A null
    // time zone and locale select the current user's Windows settings.
    unsafe {
        if FileTimeToSystemTime(&file_time, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTimeEx(null(), &utc, &mut local) == 0
        {
            return None;
        }
        let mut date = [0; 128];
        let mut time = [0; 128];
        let date_len = GetDateFormatEx(
            null(), DATE_SHORTDATE, &local, null(), date.as_mut_ptr(), date.len() as i32, null(),
        );
        let time_len = GetTimeFormatEx(null(), 0, &local, null(), time.as_mut_ptr(), time.len() as i32);
        if date_len <= 0 || time_len <= 0 {
            return None;
        }
        let date = String::from_utf16(&date[..date_len as usize - 1]).ok()?;
        let time = String::from_utf16(&time[..time_len as usize - 1]).ok()?;
        Some(format!("{date} {time}"))
    }
}

/// 同目录兄弟难度兜底扫描（拖 .osu 且 osu!.db 未命中时）：解析目录下每个
/// .osu 合成 `BeatmapEntry`（元数据 + 键数/OD/HP + 内容 MD5；星级与物件
/// 计数无来源 → None/0，渲染端自然降级：行星行不画）。目录可能不在 Songs 下，
/// `filename` 同 [`lazer_set_entries`] 记绝对路径。
#[cfg(not(target_arch = "wasm32"))]
fn scan_sibling_entries(chart_path: &Path) -> Vec<osu_db::BeatmapEntry> {
    let Ok(chart_path) = std::path::absolute(chart_path) else {
        return Vec::new();
    };
    let Some(dir) = chart_path.parent() else {
        return Vec::new();
    };
    let folder_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let charts = read.flatten().map(|entry| entry.path()).filter(|path| {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("osu"))
    });
    chart_entries(&folder_name, charts.map(|path| (path.to_string_lossy().into_owned(), path)))
}

/// 同包难度（lazer 谱面集）：取集内全部 .osu。存储库文件按哈希命名、散在
/// 不同子目录，`filename` 记绝对路径——选曲数据按目录拼接（`Path::join`）
/// 时绝对路径原样保留。
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn lazer_set_entries(files: &beatmap_resources::SetFiles) -> Vec<osu_db::BeatmapEntry> {
    let beatmap_resources::SetFiles::Stored(files) = files else {
        return Vec::new();
    };
    let charts = files
        .iter()
        .filter(|(name, _)| name.to_ascii_lowercase().ends_with(".osu"))
        .map(|(_, path)| (path.to_string_lossy().into_owned(), path.clone()));
    chart_entries(LAZER_SET_FOLDER, charts)
}

/// The song-select entries of a chart and the folder of its set: a lazer
/// chart lists its own set (it is not in osu!.db), any other the library.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn replay_set<'a>(
    library: &'a [osu_db::BeatmapEntry],
    chart_md5: &str,
    files: &beatmap_resources::SetFiles,
) -> (std::borrow::Cow<'a, [osu_db::BeatmapEntry]>, Option<String>) {
    let lazer = lazer_set_entries(files);
    if !lazer.is_empty() {
        return (lazer.into(), Some(LAZER_SET_FOLDER.to_string()));
    }
    let folder = osu_db::find(library, chart_md5).map(|e| e.folder_name.clone()).filter(|f| !f.is_empty());
    (library.into(), folder)
}

/// [`replay_set`] for Auto play, whose chart may be in no library: its set
/// is then the charts next to it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn auto_set<'a>(
    library: &'a [osu_db::BeatmapEntry],
    chart_md5: &str,
    chart_path: &Path,
    files: &beatmap_resources::SetFiles,
) -> (std::borrow::Cow<'a, [osu_db::BeatmapEntry]>, Option<String>) {
    let (entries, folder) = replay_set(library, chart_md5, files);
    if folder.is_some() {
        return (entries, folder);
    }
    let scanned = scan_sibling_entries(chart_path);
    let folder = scanned.first().map(|e| e.folder_name.clone());
    (scanned.into(), folder)
}

/// Group key of a lazer set's entries (the only set in their list).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const LAZER_SET_FOLDER: &str = "lazer";

/// `BeatmapEntry` per mania chart: (`filename` field, file to parse).
#[cfg(not(target_arch = "wasm32"))]
fn chart_entries(
    folder_name: &str,
    charts: impl Iterator<Item = (String, PathBuf)>,
) -> Vec<osu_db::BeatmapEntry> {
    use md5::{Digest, Md5};
    let folder_name = folder_name.to_string();
    let mut out = Vec::new();
    for (filename, path) in charts {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let Ok(chart) = osu::Beatmap::parse(text) else {
            continue;
        };
        if chart.mode != 3 {
            continue;
        }
        let md5 = {
            let mut h = Md5::new();
            h.update(&bytes);
            h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let bpm = chart
            .timing_points
            .iter()
            .find_map(|tp| match tp {
                osu::TimingPoint::Uninherited { beat_length, .. } if *beat_length > 0.0 => {
                    Some((60_000.0 / *beat_length) as f32)
                }
                _ => None,
            })
            .unwrap_or(120.0);
        out.push(osu_db::BeatmapEntry {
            md5,
            filename,
            folder_name: folder_name.clone(),
            mode: 3,
            local_offset_ms: 0,
            artist: chart.artist.clone(),
            title: chart.title.clone(),
            artist_unicode: chart.artist_unicode.clone(),
            title_unicode: chart.title_unicode.clone(),
            creator: chart.creator.clone(),
            version: chart.version.clone(),
            cs: chart.circle_size,
            ar: chart.approach_rate,
            od: chart.overall_difficulty,
            hp: chart.hp_drain,
            hitcircles: 0,
            sliders: 0,
            spinners: 0,
            drain_time: 0,
            total_time: 0,
            bpm,
            stars: None,
            stars_dt: None,
            stars_ht: None,
            modified: 0,
            last_played: 0,
            status: 0,
        });
    }
    // 目录序不稳定（写入/索引顺序）：按文件名排序保确定性。
    out.sort_by(|a, b| a.filename.cmp(&b.filename));
    out
}

/// Scene fonts for the preview: the family chosen in settings (system or
/// imported) plus the CJK face; see `fonts::scene_fonts`. Missing fonts
/// leave the scene text absent, like missing skin elements.
#[cfg(not(target_arch = "wasm32"))]
fn inject_scene_fonts(
    images: &mut serde_json::Map<String, Value>,
    choice: &fonts::Choice,
    held: &std::collections::HashSet<String>,
) {
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    for (key, bytes) in fonts::scene_fonts(choice.family.as_deref(), choice.dir.as_deref()) {
        // Font files may go as cache markers; the family name always ships.
        let bytes = if key == "__font_family__" { bytes } else { content_cache::ship(bytes, held) };
        images.insert(key.to_string(), json!(engine.encode(bytes)));
    }
}

/// The scene fonts alone (same keys as a session byte map), for the
/// preview to parse once at start-up (`warmSceneFonts`) instead of in the
/// first session it builds. `cached` as for [`preview_load_bytes`].
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn scene_fonts(app: AppHandle, cached: Option<Vec<String>>) -> Value {
    let held = held_keys(cached);
    run_blocking(move || {
        let config = shell::config_store::load(&app);
        let mut images = serde_json::Map::new();
        inject_scene_fonts(&mut images, &font_choice(&app, &config), &held);
        wrap_ok(json!({ "images": images }))
    })
    .await
}

/// The scene font from settings, with the app's imported-font folder.
#[cfg(not(target_arch = "wasm32"))]
fn font_choice(app: &AppHandle, config: &shell::config_store::Config) -> fonts::Choice {
    fonts::Choice { family: config.scene_font.clone(), dir: fonts_dir(app) }
}

#[cfg(not(target_arch = "wasm32"))]
fn fonts_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_local_data_dir().ok().map(|dir| dir.join("fonts"))
}

/// Font families for the settings list (system + imported).
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn fonts_list(app: AppHandle) -> Value {
    let faces = fonts::scan(&fonts::font_dirs(fonts_dir(&app).as_deref()));
    wrap_ok(json!({ "families": fonts::families(&faces), "default": fonts::DEFAULT_FAMILY }))
}

/// Copy font files the user picked into the app's font folder.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn fonts_import(app: AppHandle, paths: Vec<String>) -> Value {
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

#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn config_load(app: AppHandle) -> Value {
    wrap_ok(serde_json::to_value(shell::config_store::load(&app)).unwrap_or_default())
}

#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn config_save(app: AppHandle, patch: serde_json::Map<String, Value>) -> Value {
    match shell::config_store::save_patch(&app, patch) {
        Ok(()) => wrap_ok(json!({})),
        Err(e) => wrap_err(&e),
    }
}

/// An error or warning from the page, for the diagnostic log.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn log_write(level: String, message: String) -> Value {
    shell::log::frontend(&level, &message);
    wrap_ok(json!({}))
}

/// Text for the "copy diagnostics" button. Async: looking for osu! may scan
/// the drives.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn diagnostics_text(app: AppHandle) -> Value {
    let config = shell::config_store::load(&app);
    let stable = match &config.osu_path {
        Some(path) => shell::osu_path::resolve_osu_dir(Path::new(path)).is_ok(),
        None => shell::osu_path::auto_detect().is_some(),
    };
    let lazer = lazer::install::app_dir().is_some();
    let render_mode = config.render_mode.as_deref().unwrap_or("stable");
    wrap_ok(json!({ "text": shell::log::diagnostics(stable, lazer, render_mode) }))
}

/// A queued export and the channel its card listens on.
#[cfg(not(target_arch = "wasm32"))]
struct QueuedExport {
    job: export::job::ExportJob,
    on_event: tauri::ipc::Channel<Value>,
}

#[cfg(not(target_arch = "wasm32"))]
type ExportQueue = export::queue::Queue<QueuedExport>;

/// Queue an export of the open session with the preview's settings (the
/// same job the export-replay CLI runs); every app setting is fixed here, not
/// when the job's turn comes. Returns at once; progress and the outcome
/// arrive on `on_event`, starting with "preparing" when the job starts.
/// `chart_path` is the chart the preview matched, so imported-library maps
/// export too; without `osr_path` its Auto play is exported at `auto_rate`,
/// dated `auto_date` like the preview.
/// The save dialog already confirmed any overwrite, and the old file is
/// replaced only by a finished MP4.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn export_start(
    app: AppHandle,
    queue: tauri::State<'_, ExportQueue>,
    job_id: u32,
    osr_path: Option<String>,
    chart_path: Option<String>,
    auto_rate: f32,
    auto_date: Option<String>,
    skin_names: Vec<String>,
    out_path: String,
    render_mode: String,
    lazer_stack: Option<Vec<String>>,
    score_mode: String,
    score_meter: crate::gpu::score_meter::Mode,
    score_meter_size: f32,
    progress_bar: crate::hub::ProgressBar,
    scoreboard: bool,
    intro_actions: Vec<crate::intro::Action>,
    lazer_intro_actions: Option<Vec<crate::intro::Action>>,
    lazer_clock_start: Option<u32>,
    bg_brightness: f64,
    stage_follow_skin: bool,
    stage_pan_x: f32,
    lane_colours: Option<render::LaneColours>,
    global_offset_ms: i16,
    local_offset_ms: i16,
    scroll_setting: Option<f64>,
    skip_mode: String,
    skip_at_ms: f64,
    video_width: u32,
    video_height: u32,
    fps: u32,
    bitrate_mbps: u32,
    full_power: Option<bool>,
    on_event: tauri::ipc::Channel<Value>,
) -> Value {
    use export::{job, Source};

    let source = match (osr_path, chart_path) {
        (Some(osr), chart) => Source::Replay { osr: osr.into(), chart: chart.map(PathBuf::from) },
        (None, Some(chart)) => Source::Auto { chart: chart.into(), rate: auto_rate, date_text: auto_date },
        (None, None) => return wrap_err("nothing to export"),
    };
    let mut video = match export::VideoSettings::from_size(video_width, video_height, fps, bitrate_mbps) {
        Ok(video) => video,
        Err(e) => return wrap_err(&e),
    };
    video.full_power = full_power.unwrap_or(false);
    let skip = match crate::intro::SkipMode::parse(&skip_mode, skip_at_ms) {
        Ok(skip) => skip,
        Err(e) => return wrap_err(&e),
    };
    let render_mode = match crate::session::RenderMode::parse(&render_mode) {
        Ok(mode) => mode,
        Err(e) => return wrap_err(&e),
    };
    let config = shell::config_store::load(&app);
    // Optional: lazer-only users export with the built-in skin.
    let osu_path = config.osu_path.clone().or_else(shell::osu_path::auto_detect);
    let export = job::ExportJob {
        source,
        skin_dirs: osu_path.as_ref().map_or_else(Vec::new, |osu_path| {
            skin_names
                .iter()
                .filter(|name| !name.is_empty())
                .map(|name| shell::osu_path::get_skin_path(osu_path, name))
                .collect()
        }),
        output: PathBuf::from(out_path),
        osu_root: osu_path.as_ref().map(PathBuf::from),
        ffmpeg: None,
        render_mode,
        lazer_stack,
        lazer_store: lazer_skin_store(&app).ok(),
        score_mode,
        score_meter,
        score_meter_size,
        progress_bar,
        scoreboard,
        intro_actions,
        lazer_intro_actions,
        lazer_clock_start,
        include_music_edges: false,
        video,
        bg_brightness: Some(bg_brightness),
        lane_colours,
        stage: Some(job::StageLayout { follow_skin: stage_follow_skin, pan_x: stage_pan_x }),
        global_offset_ms,
        local_offset_ms,
        scroll_setting,
        replace_existing: true,
        profile: config.profile(),
        skip,
        font: font_choice(&app, &config),
    };
    let item = export::queue::Item { id: job_id, output: export.output.clone(), job: QueuedExport { job: export, on_event } };
    match queue.push(item) {
        Ok(true) => {
            let handle = app.clone();
            let worker = std::thread::Builder::new().spawn(move || export_worker(&handle));
            if let Err(e) = worker {
                let (jobs, closing) = queue.abandon();
                for item in jobs {
                    let message = format!("start the export thread: {e}");
                    let _ = item.job.on_event.send(json!({ "kind": "error", "message": message, "cancelled": false }));
                }
                if closing {
                    close_main_window(&app);
                }
            }
        }
        Ok(false) => {}
        Err(e) => return wrap_err(&e),
    }
    wrap_ok(json!({}))
}

/// Runs the queued exports one after another; ends with the queue. A window
/// close waits for this, so the cancelled job can clean up its files.
#[cfg(not(target_arch = "wasm32"))]
fn export_worker(app: &AppHandle) {
    use export::queue::Next;

    let queue = app.state::<ExportQueue>();
    loop {
        match queue.next() {
            Next::Job(item, cancel) => run_export(&item.job, &cancel),
            Next::End { closing: true } => return close_main_window(app),
            Next::End { closing: false } => return,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn close_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.destroy();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run_export(export: &QueuedExport, cancel: &std::sync::atomic::AtomicBool) {
    use export::Progress;

    let QueuedExport { job, on_event } = export;
    shell::log::export_started(job);
    let clock = std::time::Instant::now();
    let mut last_sent: Option<std::time::Instant> = None;
    let mut progress = |progress| {
        let event = match progress {
            Progress::Preparing => json!({ "kind": "preparing" }),
            Progress::Mixing => json!({ "kind": "mixing" }),
            Progress::Rendering { done, total } => {
                // ~10 updates a second is plenty for a progress bar.
                if done != 0 && done != total
                    && last_sent.is_some_and(|t| t.elapsed().as_millis() < 100)
                {
                    return;
                }
                last_sent = Some(std::time::Instant::now());
                json!({ "kind": "rendering", "done": done, "total": total })
            }
            Progress::Finalizing => json!({ "kind": "finalizing" }),
        };
        let _ = on_event.send(event);
    };
    // A panic fails this job only: the rest of the queue still runs, and a
    // closing window is not left waiting.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        export::job::run(job, cancel, &mut progress)
    }))
    .unwrap_or_else(|_| Err("export stopped by an internal error".into()));
    shell::log::export_ended(&result, cancel.load(std::sync::atomic::Ordering::Relaxed), clock.elapsed());
    let _ = on_event.send(match result {
        Ok(finished) => json!({
            "kind": "done",
            "path": job.output.to_string_lossy(),
            "wall_s": clock.elapsed().as_secs_f64(),
            "song_s": finished.song_ms / 1000.0,
        }),
        Err(e) => json!({
            "kind": "error",
            "message": e,
            "cancelled": cancel.load(std::sync::atomic::Ordering::Relaxed),
        }),
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
fn export_cancel(queue: tauri::State<'_, ExportQueue>, job_id: u32) -> Value {
    // A waiting job has no worker to report its end.
    if let Some(item) = queue.cancel(job_id) {
        let _ = item.job.on_event.send(json!({ "kind": "error", "message": "export cancelled", "cancelled": true }));
    }
    wrap_ok(json!({}))
}

// Recent replays on the start screen (see `recent`). All three commands
// are async and do their work on the blocking pool: a plain sync command
// runs on the main thread, and a Data/r scan or a background decode there
// would freeze the window.

/// File stamps the recent-replay list depends on; a change bumps the
/// generation the frontend polls.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Default, PartialEq)]
struct RecentStamps {
    osu_dir: Option<PathBuf>,
    /// `<osu>/Data/r` mtime (NTFS updates a directory's mtime when an
    /// entry is added or removed).
    replay_dir: Option<std::time::SystemTime>,
    osu_db: Option<(std::time::SystemTime, u64)>,
    lazer_dir: Option<PathBuf>,
    realm: Option<(std::time::SystemTime, u64)>,
}

#[cfg(not(target_arch = "wasm32"))]
fn recent_stamps(osu_dir: Option<&Path>, lazer_dir: Option<&Path>) -> RecentStamps {
    RecentStamps {
        osu_dir: osu_dir.map(Path::to_path_buf),
        replay_dir: osu_dir
            .and_then(|dir| std::fs::metadata(dir.join("Data").join("r")).ok())
            .and_then(|m| m.modified().ok()),
        osu_db: osu_dir.and_then(|dir| file_stamp(&dir.join("osu!.db")).ok()),
        lazer_dir: lazer_dir.map(Path::to_path_buf),
        realm: lazer_dir.and_then(|dir| file_stamp(&dir.join("client.realm")).ok()),
    }
}

/// Record `current` as the last seen stamps, bumping `generation` when they
/// differ; returns the generation.
#[cfg(not(target_arch = "wasm32"))]
fn note_stamps(generation: &mut u64, seen: &mut RecentStamps, current: RecentStamps) -> u64 {
    if *seen != current {
        *generation += 1;
        *seen = current;
    }
    *generation
}

/// Both sources merged newest first and cut to `limit`, plus whether older
/// replays remain.
#[cfg(not(target_arch = "wasm32"))]
fn merge_recent(
    mut stable: Vec<recent::RecentReplay>,
    stable_has_more: bool,
    lazer: Vec<recent::RecentReplay>,
    limit: usize,
) -> (Vec<recent::RecentReplay>, bool) {
    stable.extend(lazer);
    recent::sort_newest_first(&mut stable);
    let has_more = stable_has_more || stable.len() > limit;
    stable.truncate(limit);
    (stable, has_more)
}

/// The lazer list with the realm it came from, valid while the realm's
/// stamp is unchanged (the realm also resolves lazer charts for thumbnails).
#[cfg(not(target_arch = "wasm32"))]
struct RecentLazer {
    data_dir: PathBuf,
    stamp: (std::time::SystemTime, u64),
    realm: std::sync::Arc<lazer::realm::Realm>,
    replays: Vec<recent::RecentReplay>,
}

/// Thumbnail data URLs by beatmap MD5 (`None` = no background), oldest
/// inserted evicted first.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct ThumbCache {
    urls: std::collections::HashMap<String, Option<String>>,
    order: std::collections::VecDeque<String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl ThumbCache {
    const CAP: usize = 300;

    fn get(&self, md5: &str) -> Option<&Option<String>> {
        self.urls.get(md5)
    }

    /// Drop the "no background" answers so they are asked again: the
    /// library or osu!.db may have changed since.
    fn forget_misses(&mut self) {
        self.urls.retain(|_, url| url.is_some());
        let urls = &self.urls;
        self.order.retain(|md5| urls.contains_key(md5));
    }

    fn insert(&mut self, md5: String, url: Option<String>) {
        if self.urls.insert(md5.clone(), url).is_none() {
            self.order.push_back(md5);
        }
        while self.order.len() > Self::CAP {
            if let Some(oldest) = self.order.pop_front() {
                self.urls.remove(&oldest);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct RecentInner {
    generation: u64,
    seen: RecentStamps,
    /// The last merged list and the last search result (thumbnail lookups
    /// go by their ids).
    replays: Vec<recent::RecentReplay>,
    found: Vec<recent::RecentReplay>,
    lazer: Option<RecentLazer>,
    thumbs: ThumbCache,
    /// When a failed or incomplete scan is due again (no stamp may change
    /// when it recovers), and the current back-off.
    retry_at: Option<std::time::Instant>,
    retry_delay: std::time::Duration,
}

#[cfg(not(target_arch = "wasm32"))]
impl RecentInner {
    const RETRY_MIN: std::time::Duration = std::time::Duration::from_secs(3);
    const RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(60);

    /// After a list: schedule a retry (doubling back-off) or clear it.
    fn schedule_retry(&mut self, needed: bool, now: std::time::Instant) {
        if needed {
            self.retry_delay = (self.retry_delay * 2).clamp(Self::RETRY_MIN, Self::RETRY_MAX);
            self.retry_at = Some(now + self.retry_delay);
        } else {
            self.retry_delay = std::time::Duration::ZERO;
            self.retry_at = None;
        }
    }

    /// A due retry moves the generation like a stamp change.
    fn take_due_retry(&mut self, now: std::time::Instant) {
        if self.retry_at.is_some_and(|at| now >= at) {
            self.retry_at = None;
            self.generation += 1;
            self.thumbs.forget_misses();
        }
    }

    /// `note_stamps`, forgetting cached thumbnail misses when the
    /// generation moves.
    fn note(&mut self, current: RecentStamps) -> u64 {
        let before = self.generation;
        let generation = note_stamps(&mut self.generation, &mut self.seen, current);
        if generation != before {
            self.thumbs.forget_misses();
        }
        generation
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct RecentState {
    inner: std::sync::Mutex<RecentInner>,
    /// Serialises list scans and owns stable's header cache; held for a
    /// whole scan so polls and thumbnails never wait on one.
    scan: std::sync::Mutex<recent::stable::HeaderCache>,
    /// The same for searches, kept apart so a long (cold-disk) search never
    /// holds up the plain list and its new-replay detection, and never
    /// touches the plain list's retry flag.
    search_scan: std::sync::Mutex<recent::stable::HeaderCache>,
    /// `shell::osu_path::auto_detect` once per run (it may walk every
    /// drive, too slow for a 3 s poll).
    detected_osu: std::sync::OnceLock<Option<String>>,
}

#[cfg(not(target_arch = "wasm32"))]
fn recent_osu_dir(app: &AppHandle, state: &RecentState) -> Option<PathBuf> {
    shell::config_store::load(app)
        .osu_path
        .or_else(|| state.detected_osu.get_or_init(shell::osu_path::auto_detect).clone())
        .map(PathBuf::from)
}

#[cfg(not(target_arch = "wasm32"))]
async fn run_blocking(job: impl FnOnce() -> Value + Send + 'static) -> Value {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .unwrap_or_else(|e| wrap_err(&format!("background task failed: {e}")))
}

/// Cheap change check for the start screen's 3 s poll: file stamps only.
/// Returns `{ generation }`; re-list when it moves.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn recent_replays_poll(app: AppHandle) -> Value {
    run_blocking(move || {
        let state = app.state::<RecentState>();
        let current = recent_stamps(
            recent_osu_dir(&app, &state).as_deref(),
            lazer::install::data_dir().as_deref(),
        );
        let Ok(mut inner) = state.inner.lock() else { return wrap_err("recent state lock poisoned") };
        inner.note(current);
        inner.take_due_retry(std::time::Instant::now());
        wrap_ok(json!({ "generation": inner.generation }))
    })
    .await
}

/// The newest `limit` stored replays of stable and lazer merged (only those
/// matching `query` when it is not blank, see `recent::Query`):
/// `{ generation, replays, hasMore, stable, lazer }`, where the last two
/// are each source's `{ found, error }`.
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn recent_replays_list(app: AppHandle, limit: usize, query: Option<String>) -> Value {
    let query = query.as_deref().and_then(recent::Query::parse);
    run_blocking(move || recent_list(&app, limit.clamp(1, 100_000), query.as_ref())).await
}

#[cfg(not(target_arch = "wasm32"))]
fn recent_list(app: &AppHandle, limit: usize, query: Option<&recent::Query>) -> Value {
    let state = app.state::<RecentState>();
    let lock = if query.is_some() { &state.search_scan } else { &state.scan };
    let Ok(mut header_cache) = lock.lock() else { return wrap_err("recent scan lock poisoned") };
    let osu_dir = recent_osu_dir(app, &state);
    let lazer_dir = lazer::install::data_dir();
    // Stamps taken before scanning: a replay saved mid-scan moves the next
    // poll's generation.
    let stamps = recent_stamps(osu_dir.as_deref(), lazer_dir.as_deref());
    let (generation, cached_lazer) = {
        let Ok(mut inner) = state.inner.lock() else { return wrap_err("recent state lock poisoned") };
        let generation = inner.note(stamps.clone());
        let cached = inner
            .lazer
            .as_ref()
            .filter(|c| Some(&c.data_dir) == lazer_dir.as_ref() && Some(c.stamp) == stamps.realm)
            .map(|c| c.replays.clone());
        (generation, cached)
    };

    let mut stable_status = recent::SourceStatus::default();
    let (stable_list, stable_has_more) = match &osu_dir {
        Some(dir) if dir.is_dir() => {
            stable_status.found = true;
            if dir.join("Data").join("r").is_dir() {
                // No readable osu!.db still lists the replays, without
                // metadata (which a search needs).
                let entries = match app.state::<std::sync::Mutex<DbResident>>().lock() {
                    Ok(mut guard) => osu_db::or_no_stable(cached_osu_entries(&mut guard, dir)),
                    Err(_) => Default::default(),
                };
                recent::stable::scan(dir, &entries, limit, query, &mut header_cache).unwrap_or_else(|e| {
                    stable_status.error = Some(e);
                    (Vec::new(), false)
                })
            } else {
                (Vec::new(), false)
            }
        }
        _ => (Vec::new(), false),
    };

    let mut lazer_status = recent::SourceStatus::default();
    let mut fresh_lazer = None;
    let lazer_list = match (&lazer_dir, stamps.realm) {
        (Some(_), _) if cached_lazer.is_some() => {
            lazer_status.found = true;
            cached_lazer.unwrap_or_default()
        }
        (Some(data_dir), Some(stamp)) => {
            lazer_status.found = true;
            let scanned = lazer::realm::Realm::open(&data_dir.join("client.realm"))
                .and_then(|realm| recent::lazer::scan(&realm, data_dir).map(|list| (realm, list)));
            match scanned {
                Ok((realm, replays)) => {
                    fresh_lazer = Some(RecentLazer {
                        data_dir: data_dir.clone(),
                        stamp,
                        realm: std::sync::Arc::new(realm),
                        replays: replays.clone(),
                    });
                    replays
                }
                Err(e) => {
                    lazer_status.error = Some(e);
                    Vec::new()
                }
            }
        }
        (Some(data_dir), None) => {
            lazer_status.found = true;
            lazer_status.error = Some(format!("cannot read {}", data_dir.join("client.realm").display()));
            Vec::new()
        }
        (None, _) => Vec::new(),
    };

    let lazer_list = match query {
        Some(q) => lazer_list.into_iter().filter(|r| q.matches(r)).collect(),
        None => lazer_list,
    };
    let (replays, has_more) = merge_recent(stable_list, stable_has_more, lazer_list, limit);
    let payload = json!({
        "generation": generation,
        "replays": replays,
        "hasMore": has_more,
        "stable": &stable_status,
        "lazer": &lazer_status,
    });
    if let Ok(mut inner) = state.inner.lock() {
        if query.is_some() {
            inner.found = replays;
        } else {
            inner.replays = replays;
        }
        if fresh_lazer.is_some() {
            inner.lazer = fresh_lazer;
        }
        // A failed scan (a locked realm, an unlistable folder) or a replay
        // stable is still writing may recover without any stamp changing:
        // a later poll moves the generation again, backing off while it
        // keeps failing. Only the plain list drives this: a search scan
        // neither schedules nor cancels it.
        if query.is_none() {
            let retry = stable_status.error.is_some() || lazer_status.error.is_some() || header_cache.retry_soon;
            inner.schedule_retry(retry, std::time::Instant::now());
        }
    }
    wrap_ok(payload)
}

/// A listed replay's chart background as a small JPEG:
/// `{ dataUrl: "data:image/jpeg;base64,..." | null }` (null for an unknown
/// id, a chart not found, or no readable background).
#[cfg(not(target_arch = "wasm32"))]
#[tauri::command]
async fn recent_replay_thumb(app: AppHandle, id: String) -> Value {
    run_blocking(move || recent_thumb(&app, &id)).await
}

#[cfg(not(target_arch = "wasm32"))]
fn recent_thumb(app: &AppHandle, id: &str) -> Value {
    use base64::Engine as _;
    const MAX_WIDTH: u32 = 480;
    let state = app.state::<RecentState>();
    let (replay, realm, generation) = {
        let Ok(inner) = state.inner.lock() else { return wrap_err("recent state lock poisoned") };
        let Some(replay) = inner.replays.iter().chain(&inner.found).find(|r| r.id == id).cloned() else {
            return wrap_ok(json!({ "dataUrl": null }));
        };
        if let Some(url) = inner.thumbs.get(&replay.beatmap_md5) {
            return wrap_ok(json!({ "dataUrl": url }));
        }
        let realm = inner.lazer.as_ref().map(|c| (c.data_dir.clone(), std::sync::Arc::clone(&c.realm)));
        (replay, realm, inner.generation)
    };
    let url = match recent_chart(app, &state, &replay, realm) {
        Some((chart, files)) => match recent::thumb::render(&chart, &files, MAX_WIDTH) {
            Ok(jpeg) => jpeg.map(|jpeg| {
                format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg))
            }),
            // e.g. osu!.db still names a deleted chart: no thumbnail, and
            // not cached, so a re-added map shows up later.
            Err(e) => {
                eprintln!("warning: recent thumbnail for {}: {e}", replay.beatmap_md5);
                return wrap_ok(json!({ "dataUrl": null }));
            }
        },
        None => None,
    };
    // Cached only if the list has not moved on meanwhile (a newer
    // generation may have forgotten this miss on purpose).
    if let Ok(mut inner) = state.inner.lock() {
        if inner.generation == generation {
            inner.thumbs.insert(replay.beatmap_md5.clone(), url.clone());
        }
    }
    wrap_ok(json!({ "dataUrl": url }))
}

/// A replay's chart and its set's files: lazer replays look in the lazer
/// library first; otherwise osu!.db (Songs), then the imported library,
/// then lazer (the cached realm only). Lookup failures count as "not found".
#[cfg(not(target_arch = "wasm32"))]
fn recent_chart(
    app: &AppHandle,
    state: &RecentState,
    replay: &recent::RecentReplay,
    realm: Option<(PathBuf, std::sync::Arc<lazer::realm::Realm>)>,
) -> Option<(PathBuf, beatmap_resources::SetFiles)> {
    let md5 = replay.beatmap_md5.as_str();
    // Only the realm the last list was read from: reopening it here would
    // read the whole file once per visible card.
    let from_lazer = || {
        let (data_dir, realm) = realm.as_ref()?;
        match lazer::library::find_beatmap(realm, data_dir, md5) {
            Ok(hit) => hit.map(|b| (b.chart, b.files)),
            Err(e) => {
                eprintln!("warning: lazer library lookup for {md5}: {e}");
                None
            }
        }
    };
    if replay.source == recent::Source::Lazer {
        if let Some(hit) = from_lazer() {
            return Some(hit);
        }
    }
    let folder = |chart: PathBuf| {
        let dir = chart.parent().unwrap_or(Path::new(".")).to_path_buf();
        (chart, beatmap_resources::SetFiles::Folder(dir))
    };
    if let Some(osu_dir) = recent_osu_dir(app, state) {
        let entries = app
            .state::<std::sync::Mutex<DbResident>>()
            .lock()
            .ok()
            .and_then(|mut guard| cached_osu_entries(&mut guard, &osu_dir).ok());
        if let Some(entry) = entries.as_deref().and_then(|entries| osu_db::find(entries, md5)) {
            let songs = osu_dir.join("Songs");
            let set_dir = if entry.folder_name.is_empty() { songs } else { songs.join(&entry.folder_name) };
            return Some(folder(set_dir.join(&entry.filename)));
        }
    }
    if let Ok(data) = app.path().app_local_data_dir() {
        let library_root = data.join("library");
        if let Some(hit) = shell::import::read_index(&library_root)
            .into_iter()
            .find(|e| e.md5.eq_ignore_ascii_case(md5))
        {
            return Some(folder(library_root.join(&hit.path)));
        }
    }
    if replay.source == recent::Source::Stable {
        return from_lazer();
    }
    None
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod auto_set_tests {
    use super::*;

    #[test]
    fn opening_payload_keeps_names_and_sends_only_visible_images() {
        let stack = skin::SkinStack::new(&[]);
        for (first, visible) in [(1000, false), (9602, true)] {
            let (chart, text) = intro::tests::chart(first, 1);
            let resources = beatmap_resources::collect(&text, &beatmap_resources::SetFiles::Folder(PathBuf::new()));
            let (images, _, names) = load_skin_payload(&stack, &chart, &resources, None, &Default::default()).unwrap();
            for file in ["skin0/play-skip@2x.png", "skin0/ready@2x.png"] {
                assert_eq!(images.contains_key(file), visible);
                assert_eq!(names.iter().any(|name| name == file), !visible);
            }
        }
    }

    /// A chart dropped from outside every library: song select lists the
    /// charts next to it and finds their background there.
    #[test]
    fn a_chart_outside_the_library_lists_and_draws_its_own_folder() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../temp/auto-set-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 40, 255])).save(dir.join("bg.png")).unwrap();
        let text = |version: &str| format!(
            "osu file format v14\n\n[General]\nMode: 3\n\n[Metadata]\nTitle:T\nArtist:A\nCreator:C\nVersion:{version}\n\n\
             [Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\n[Events]\n0,0,\"bg.png\",0,0\n\n\
             [TimingPoints]\n0,500,4,1,0,50,1,0\n\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n"
        );
        for version in ["Easy", "Hard"] {
            std::fs::write(dir.join(format!("{version}.osu")), text(version)).unwrap();
        }
        let chart_path = dir.join("Hard.osu");
        let md5 = {
            use md5::{Digest, Md5};
            Md5::digest(text("Hard")).iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let files = export::chart_files(&chart_path, &md5).unwrap();
        let (entries, folder) = auto_set(&[], &md5, &chart_path, &files);
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| Path::new(&e.filename).is_file()), "absolute paths");
        let select = songselect_data::build(
            &entries, folder.as_deref(), &md5, &osu::Beatmap::parse(&text("Hard")).unwrap(), &chart_path, &files,
            Path::new("."), "", &Default::default(), &[], None, 1.0,
        );
        assert!(select.images.iter().any(|(name, _)| name == "__ss_thumb0__.png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod recent_command_tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn replay(id: &str, played_at_ms: i64) -> recent::RecentReplay {
        recent::RecentReplay {
            id: id.into(),
            source: if id.starts_with("lazer:") { recent::Source::Lazer } else { recent::Source::Stable },
            replay_path: PathBuf::from(id),
            played_at_ms,
            beatmap_md5: "0".repeat(32),
            player: "p".into(),
            score: 0,
            accuracy: 1.0,
            max_combo: 0,
            rank: "X".into(),
            mods: Vec::new(),
            counts: [0; 6],
            beatmap: None,
        }
    }

    fn ids(list: &[recent::RecentReplay]) -> Vec<&str> {
        list.iter().map(|r| r.id.as_str()).collect()
    }

    #[test]
    fn stamps_bump_generation_only_on_change() {
        let (mut generation, mut seen) = (0, RecentStamps::default());
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let a = RecentStamps { replay_dir: Some(t), ..Default::default() };
        assert_eq!(note_stamps(&mut generation, &mut seen, a.clone()), 1);
        assert_eq!(note_stamps(&mut generation, &mut seen, a.clone()), 1);
        let b = RecentStamps { realm: Some((t, 42)), ..a.clone() };
        assert_eq!(note_stamps(&mut generation, &mut seen, b.clone()), 2);
        let c = RecentStamps { realm: Some((t, 43)), ..b };
        assert_eq!(note_stamps(&mut generation, &mut seen, c), 3);
        assert_eq!(note_stamps(&mut generation, &mut seen, a), 4);
    }

    #[test]
    fn merge_sorts_truncates_and_reports_more() {
        let stable = vec![replay("stable:b", 300), replay("stable:a", 100)];
        let lazer = vec![replay("lazer:2", 400), replay("lazer:1", 200)];
        let (list, more) = merge_recent(stable.clone(), false, lazer.clone(), 10);
        assert_eq!(ids(&list), ["lazer:2", "stable:b", "lazer:1", "stable:a"]);
        assert!(!more);
        let (list, more) = merge_recent(stable.clone(), false, lazer.clone(), 3);
        assert_eq!(ids(&list), ["lazer:2", "stable:b", "lazer:1"]);
        assert!(more);
        // Older stable replays beyond the scan limit still count.
        let (list, more) = merge_recent(stable, true, Vec::new(), 10);
        assert_eq!(list.len(), 2);
        assert!(more);
    }

    #[test]
    fn thumb_cache_evicts_oldest_and_keeps_none() {
        let mut cache = ThumbCache::default();
        cache.insert("none".into(), None);
        for i in 0..ThumbCache::CAP {
            cache.insert(format!("m{i}"), Some(format!("u{i}")));
        }
        assert_eq!(cache.get("none"), None, "oldest evicted at the cap");
        assert_eq!(cache.get("m0"), Some(&Some("u0".into())));
        cache.insert("m0".into(), None); // re-insert keeps one slot
        assert_eq!(cache.urls.len(), ThumbCache::CAP);
        assert_eq!(cache.order.len(), ThumbCache::CAP);
        assert_eq!(cache.get("m0"), Some(&None));
        cache.forget_misses();
        assert_eq!(cache.get("m0"), None);
        assert_eq!(cache.get("m1"), Some(&Some("u1".into())));
        assert_eq!(cache.urls.len(), cache.order.len());
    }

    #[test]
    fn failed_scans_retry_with_back_off() {
        let mut inner = RecentInner::default();
        let t0 = std::time::Instant::now();
        inner.schedule_retry(true, t0);
        assert_eq!(inner.retry_delay, Duration::from_secs(3));
        inner.take_due_retry(t0 + Duration::from_secs(2));
        assert_eq!(inner.generation, 0, "not due yet");
        inner.thumbs.insert("miss".into(), None);
        inner.take_due_retry(t0 + Duration::from_secs(3));
        assert_eq!(inner.generation, 1);
        assert_eq!(inner.thumbs.get("miss"), None);
        inner.take_due_retry(t0 + Duration::from_secs(9));
        assert_eq!(inner.generation, 1, "a retry fires once");
        for want in [6, 12, 24, 48, 60, 60] {
            inner.schedule_retry(true, t0);
            assert_eq!(inner.retry_delay, Duration::from_secs(want));
        }
        inner.schedule_retry(false, t0);
        assert_eq!((inner.retry_at, inner.retry_delay), (None, Duration::ZERO));
    }

    #[test]
    fn generation_move_forgets_thumbnail_misses() {
        let mut inner = RecentInner::default();
        inner.thumbs.insert("miss".into(), None);
        inner.thumbs.insert("hit".into(), Some("u".into()));
        let stamps = RecentStamps { replay_dir: Some(SystemTime::UNIX_EPOCH), ..Default::default() };
        assert_eq!(inner.note(stamps.clone()), 1);
        assert_eq!(inner.thumbs.get("miss"), None);
        assert!(inner.thumbs.get("hit").is_some());
        inner.thumbs.insert("miss".into(), None);
        assert_eq!(inner.note(stamps), 1, "unchanged stamps keep the generation");
        assert_eq!(inner.thumbs.get("miss"), Some(&None));
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run() {
    let context = tauri::generate_context!();
    // Before the builder, so that a panic during start-up is already logged.
    shell::log::init(&context.config().identifier);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(std::sync::Mutex::new(DbResident::default()))
        .manage(ExportQueue::default())
        .manage(RecentState::default())
        // Closing mid-export cancels the queue first; its worker closes the
        // window once the running job's temporary files are gone.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<ExportQueue>().close() {
                    api.prevent_close();
                }
            }
        })
        .setup(|app| {
            let config = shell::config_store::load(app.handle());
            if let Some(p) = &config.osu_path {
                println!("config: osu path = {p}");
            } else if let Some(p) = shell::osu_path::auto_detect() {
                println!("config: osu path auto-detected = {p}");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            osu_detect_path,
            osu_resolve_path,
            lazer_installed,
            osu_global_offset,
            game_aspect_ratio,
            skins_list,
            skin_ini_read,
            skin_sound_read,
            lazer_sample_read,
            songs_list,
            song_diffs,
            scores_list,
            import_package,
            lazer_skins_list,
            lazer_skin_import_folder,
            lazer_play_scene,
            config_load,
            config_save,
            log_write,
            diagnostics_text,
            fonts_list,
            fonts_import,
            preview_load_bytes,
            preview_load_chart,
            scene_fonts,
            export_start,
            export_cancel,
            recent_replays_poll,
            lazer_ui_samples,
            recent_replays_list,
            recent_replay_thumb,
        ])
        .run(context)
        .expect("error while running tauri application");
}
