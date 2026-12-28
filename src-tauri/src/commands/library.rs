//! Song selection and scores. The library snapshot is built on first browse,
//! independently of the stable score and chart caches used during playback.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::SystemTime,
};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::run_blocking;
use crate::{osu_db, scores_db, wrap_err, wrap_ok};

mod catalog;
mod sources;

use catalog::SongQuery;
pub(super) use sources::{cached_external, find_external};

#[tauri::command]
pub(crate) async fn songs_list(app: AppHandle, query: SongQuery) -> Value {
    run_blocking(move || match sources::load(&app, &query) {
        Ok(catalog) => wrap_ok(catalog.page(&query)),
        Err(e) => wrap_err(&e),
    }).await
}

/// A folder is an opaque snapshot key, never a path supplied by the webview.
#[tauri::command]
pub(crate) async fn song_diffs(app: AppHandle, folder: String, query: SongQuery) -> Value {
    run_blocking(move || match sources::current(&app) {
        Ok(catalog) => wrap_ok(catalog.diffs(&folder, &query)),
        Err(e) => wrap_err(&e),
    }).await
}

#[tauri::command]
pub(crate) async fn song_thumb(app: AppHandle, folder: String) -> Value {
    run_blocking(move || {
        let url = sources::current(&app).ok().and_then(|catalog| catalog.thumbnail(&folder));
        wrap_ok(json!({ "dataUrl": url }))
    }).await
}

/// All readers share snapshots and release the state lock before consuming them.
#[derive(Default)]
pub(crate) struct DbResident {
    osu: Option<Cached<Vec<osu_db::BeatmapEntry>>>,
    scores: Option<Cached<ScoreGroups>>,
    catalog: Arc<Mutex<sources::Cache>>,
    external: Arc<Mutex<sources::External>>,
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
