//! Recent replays on the start screen (see `recent`). All three commands
//! are async and do their work on the blocking pool: a plain sync command
//! runs on the main thread, and a Data/r scan or a background decode there
//! would freeze the window.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use super::{library::{self, file_stamp}, run_blocking};
use crate::{beatmap_resources, lazer, osu_db, recent, shell, wrap_err, wrap_ok};

/// File stamps the recent-replay list depends on; a change bumps the
/// generation the frontend polls.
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
fn note_stamps(generation: &mut u64, seen: &mut RecentStamps, current: RecentStamps) -> u64 {
    if *seen != current {
        *generation += 1;
        *seen = current;
    }
    *generation
}

/// Both sources merged newest first and cut to `limit`, plus whether older
/// replays remain.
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
struct RecentLazer {
    data_dir: PathBuf,
    stamp: (std::time::SystemTime, u64),
    realm: std::sync::Arc<lazer::realm::Realm>,
    replays: Vec<recent::RecentReplay>,
}

/// Thumbnail data URLs by beatmap MD5 (`None` = no background), oldest
/// inserted evicted first.
#[derive(Default)]
struct ThumbCache {
    urls: std::collections::HashMap<String, Option<String>>,
    order: std::collections::VecDeque<String>,
}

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

#[derive(Default)]
pub(crate) struct RecentState {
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

fn recent_osu_dir(app: &AppHandle, state: &RecentState) -> Option<PathBuf> {
    shell::config_store::load(app)
        .osu_path
        .or_else(|| state.detected_osu.get_or_init(shell::osu_path::auto_detect).clone())
        .map(PathBuf::from)
}

/// Cheap change check for the start screen's 3 s poll: file stamps only.
/// Returns `{ generation }`; re-list when it moves.
#[tauri::command]
pub(crate) async fn recent_replays_poll(app: AppHandle) -> Value {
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
#[tauri::command]
pub(crate) async fn recent_replays_list(app: AppHandle, limit: usize, query: Option<String>) -> Value {
    let query = query.as_deref().and_then(recent::Query::parse);
    run_blocking(move || recent_list(&app, limit.clamp(1, 100_000), query.as_ref())).await
}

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
        Some(dir) if shell::osu_path::is_osu_root(dir) => {
            stable_status.found = true;
            if dir.join("Data").join("r").is_dir() {
                // No readable osu!.db still lists the replays, without
                // metadata (which a search needs).
                let entries = library::replay_charts(app, dir).unwrap_or_default();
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
#[tauri::command]
pub(crate) async fn recent_replay_thumb(app: AppHandle, id: String) -> Value {
    run_blocking(move || recent_thumb(&app, &id)).await
}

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
        let entries = library::charts(app, &osu_dir).ok();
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

#[cfg(test)]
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
