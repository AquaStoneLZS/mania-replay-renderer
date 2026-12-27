//! Song selection and scores, backed by the process-wide stable database cache.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::SystemTime,
};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::{osu, osu_db, scores_db, shell, wrap_err, wrap_ok};

/// Song-select library: mania difficulty sets grouped from osu!.db,
/// merged with the imported library ("library::" folder keys). One row
/// per set folder — the per-difficulty detail (stars/keys/stats) loads on
/// demand via [`song_diffs`], keeping this payload (~10⁴ sets) small enough
/// for one IPC round trip.
#[tauri::command]
pub(crate) fn songs_list(app: AppHandle, osu_path: String) -> Value {
    let entries = match charts(&app, Path::new(&osu_path)) {
        Ok(entries) => entries,
        Err(e) => return wrap_err(&e),
    };
    let mut sets = indexmap::IndexMap::<String, Value>::new();
    let mut add = |key: String, title: &str, artist: &str, creator: &str, keys: i64| {
        let set = sets.entry(key.clone()).or_insert_with(|| json!({
            "folder": key,
            "title": title,
            "artist": artist,
            "creator": creator,
            "count": 0,
            "keys": [],
        }));
        set["count"] = json!(set["count"].as_i64().unwrap_or(0) + 1);
        if let Some(values) = set["keys"].as_array_mut() {
            if !values.iter().any(|k| k.as_i64() == Some(keys)) {
                values.push(json!(keys));
            }
        }
    };
    for e in entries.iter().filter(|e| e.mode == 3) {
        // A bare .osu in Songs forms a set under its filename.
        let key = if e.folder_name.is_empty() { &e.filename } else { &e.folder_name };
        add(key.clone(), &e.title, &e.artist, &e.creator, e.cs.round().max(1.0) as i64);
    }
    if let Ok(data_dir) = app.path().app_local_data_dir() {
        for e in shell::import::read_index(&data_dir.join("library")) {
            add(format!("library::{}", e.folder), &e.title, &e.artist, "", e.keys.max(1) as i64);
        }
    }
    wrap_ok(json!({ "sets": sets.values().collect::<Vec<_>>() }))
}

/// Per-difficulty detail for one set folder (谱面信息栏 + 难度列表):
/// stable's recorded stats, no re-computation. Chart paths resolve against
/// Songs for the Auto entry. "library::" folders (imported packs) read
/// the .osu files directly — same shape, stats from a fresh parse, no
/// stars (this app does not compute them).
#[tauri::command]
pub(crate) fn song_diffs(app: AppHandle, osu_path: String, folder: String) -> Value {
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
    let entries = match charts(&app, Path::new(&osu_path)) {
        Ok(entries) => entries,
        Err(e) => return wrap_err(&e),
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

/// All readers share snapshots and release the state lock before consuming them.
#[derive(Default)]
pub(crate) struct DbResident {
    osu: Option<Cached<Vec<osu_db::BeatmapEntry>>>,
    scores: Option<Cached<ScoreGroups>>,
}

type ScoreGroups = Vec<(String, Vec<scores_db::ScoreEntry>)>;

struct Cached<T> {
    path: PathBuf,
    stamp: (SystemTime, u64),
    data: Arc<T>,
}

pub(super) fn file_stamp(path: &Path) -> Result<(SystemTime, u64), String> {
    let m = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
}

fn snapshot<T>(
    cache: &mut Option<Cached<T>>,
    path: PathBuf,
    read: impl FnOnce() -> Result<T, String>,
) -> Result<Arc<T>, String> {
    let stamp = file_stamp(&path)?;
    if let Some(fresh) = cache.as_ref().filter(|entry| entry.path == path && entry.stamp == stamp) {
        return Ok(Arc::clone(&fresh.data));
    }
    let data = Arc::new(read()?);
    *cache = Some(Cached { path, stamp, data: Arc::clone(&data) });
    Ok(data)
}

fn database(app: &AppHandle) -> Result<MutexGuard<'_, DbResident>, String> {
    app.state::<Mutex<DbResident>>().inner().lock().map_err(|_| "db cache lock poisoned".to_string())
}

impl DbResident {
    fn charts(&mut self, root: &Path) -> Result<Arc<Vec<osu_db::BeatmapEntry>>, String> {
        snapshot(&mut self.osu, root.join("osu!.db"), || osu_db::read_file(root))
    }
}

pub(super) fn charts(app: &AppHandle, root: &Path) -> Result<Arc<Vec<osu_db::BeatmapEntry>>, String> {
    database(app)?.charts(root)
}

/// A replay lookup can continue in another library when osu!.db cannot
/// be read. A poisoned state lock is still an error for the caller.
pub(super) fn replay_charts(app: &AppHandle, root: &Path) -> Result<Arc<Vec<osu_db::BeatmapEntry>>, String> {
    Ok(osu_db::or_no_stable(database(app)?.charts(root)))
}

fn scores(app: &AppHandle, root: &Path) -> Result<Arc<ScoreGroups>, String> {
    snapshot(&mut database(app)?.scores, root.join("scores.db"), || scores_db::read_file(root))
}

pub(super) fn local_scores(app: &AppHandle, root: &Path, md5: &str) -> Vec<scores_db::ScoreEntry> {
    scores(app, root).ok()
        .and_then(|all| scores_db::find(&all, md5).map(<[_]>::to_vec))
        .unwrap_or_default()
}

/// Local leaderboard for one beatmap MD5 (read-only scores.db).
/// Raw counts ship as recorded; acc/rank presentation computes in the UI.
#[tauri::command]
pub(crate) fn scores_list(
    app: AppHandle,
    osu_path: String,
    md5: String,
) -> Value {
    let entries = match scores(&app, Path::new(&osu_path)) {
        Ok(entries) => entries,
        Err(e) => return wrap_err(&e),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_share_reads_and_only_replace_on_success() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let mut cache = None;
        let first = snapshot(&mut cache, path.clone(), || Ok(1)).unwrap();
        let same = snapshot(&mut cache, path.clone(), || panic!("cache hit should not read")).unwrap();
        assert!(Arc::ptr_eq(&first, &same));

        cache.as_mut().unwrap().stamp.1 += 1;
        assert!(snapshot(&mut cache, path.clone(), || Err("read failed".into())).is_err());
        assert!(Arc::ptr_eq(&first, &cache.as_ref().unwrap().data));
        let updated = snapshot(&mut cache, path, || Ok(2)).unwrap();
        assert_eq!((*first, *updated), (1, 2));
    }
}
