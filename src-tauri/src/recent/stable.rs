//! stable's stored replays: `<osu>/Data/r/{beatmap MD5}-{FileTime}.osr`.
//!
//! The number in the name is a Windows FILETIME (100 ns since 1601 UTC):
//! on real files it equals the header's `timestamp_ticks` (.NET ticks since
//! 0001) minus 504_911_232_000_000_000, so the directory can be ordered
//! newest first without opening a file. `.osg` files beside them and the
//! exported copies in `Replays/` are not read.

use super::{BeatmapMeta, Query, RecentReplay, Source};
use crate::mods::bits::{FADE_IN, FLASHLIGHT, HIDDEN, SCORE_V2};
use crate::osr::Replay;
use crate::osu_db::BeatmapEntry;
use crate::scores_db::ScoreEntry;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Parsed headers kept across scans, keyed by full path (so another osu!
/// folder never reuses them) with the file size and modification time they
/// were read at: a changed file is read again. The header is `None` for a
/// parsed non-mania replay; read or parse failures are not cached, so a
/// file still being written is retried on the next scan.
#[derive(Default)]
pub struct HeaderCache {
    pub entries: HashMap<PathBuf, CachedHeader>,
    /// Set by the last scan when a recently modified file could not be read:
    /// probably stable is still writing it, and finishing it need not touch
    /// the folder's modification time, so the caller should scan again soon.
    pub retry_soon: bool,
}

/// How recent an unreadable file's modification time must be for a retry.
const WRITING_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

/// .NET ticks at the FILETIME epoch (1601-01-01): name number + this =
/// header `timestamp_ticks`.
const FILETIME_TO_TICKS: i64 = 504_911_232_000_000_000;

/// One cached file: size, modification time, header.
pub type CachedHeader = (u64, Option<SystemTime>, Option<RecentReplay>);

/// The newest `limit` mania replays in `<osu_dir>/Data/r` (only those
/// matching `query`, when given), newest first, plus whether older ones
/// remain. Metadata from `osu_entries` (osu!.db); files on charts osu!.db
/// lists under another mode are skipped unopened. A search takes a file's
/// player name from `scores` (scores.db, matched by beatmap MD5 and
/// timestamp) so non-matching files stay unopened; only files it does not
/// list are opened to check (the cache keeps them).
pub fn scan(
    osu_dir: &Path,
    osu_entries: &[BeatmapEntry],
    scores: &[(String, Vec<ScoreEntry>)],
    limit: usize,
    query: Option<&Query>,
    cache: &mut HeaderCache,
) -> Result<(Vec<RecentReplay>, bool), String> {
    let dir = osu_dir.join("Data").join("r");
    let read_dir = std::fs::read_dir(&dir).map_err(|e| format!("cannot list {}: {e}", dir.display()))?;
    let mut candidates: Vec<(u64, String, u64, Option<SystemTime>)> = read_dir
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let time = parse_name(&name)?.1;
            let meta = entry.metadata().ok()?;
            Some((time, name, meta.len(), meta.modified().ok()))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    // Files no longer listed (deleted, or another folder's) leave the cache.
    let listed: HashSet<PathBuf> = candidates.iter().map(|c| dir.join(&c.1)).collect();
    cache.entries.retain(|path, _| listed.contains(path));

    // osu!.db is re-applied on every scan (it may change between scans);
    // only the header-derived part is cached.
    let db: HashMap<String, &BeatmapEntry> =
        osu_entries.iter().map(|e| (e.md5.to_ascii_lowercase(), e)).collect();

    // (beatmap MD5, name FileTime) -> (mode, player), for a search only:
    // stable writes the stored replay and its scores.db record from the
    // same score, so the record stands for the file. A key with more than
    // one record (`None`) settles nothing: the file is opened.
    let mut players: HashMap<(String, u64), Option<(u8, &str)>> = HashMap::new();
    if query.is_some() {
        for s in scores.iter().flat_map(|(_, list)| list) {
            let Some(time) = s.timestamp_ticks.checked_sub(FILETIME_TO_TICKS).and_then(|t| u64::try_from(t).ok()) else {
                continue;
            };
            players
                .entry((s.beatmap_md5.to_ascii_lowercase(), time))
                .and_modify(|v| *v = None)
                .or_insert(Some((s.mode, s.player_name.as_str())));
        }
    }

    cache.retry_soon = false;
    let mut list = Vec::new();
    for (time, name, len, modified) in &candidates {
        let md5 = parse_name(name).map(|(md5, _)| md5.to_ascii_lowercase()).unwrap_or_default();
        let entry = db.get(&md5).copied();
        // A convert (osu!.db says another mode) cannot be opened here.
        if entry.is_some_and(|e| e.mode != 3) {
            continue;
        }
        let path = dir.join(name);
        let cached = cache
            .entries
            .get(&path)
            .filter(|(l, m, _)| l == len && m == modified)
            .map(|(_, _, header)| header);
        if list.len() == limit && query.is_none() {
            // Stop opening files; has_more unless an older candidate is a
            // known non-mania replay. (A search reads on until one more
            // match turns up.)
            if !matches!(cached, Some(None)) {
                return Ok((list, true));
            }
            continue;
        }
        if let (Some(q), None) = (query, cached) {
            // Settle a search from scores.db when it lists the file.
            if let Some(&Some((mode, player))) = players.get(&(md5.clone(), *time)) {
                if mode != 3 || !q.matches_fields(player, entry.map(meta).as_ref()) {
                    continue;
                }
            }
        }
        let header = match cached {
            Some(header) => header.clone(),
            None => match read_replay(&path, name) {
                Ok(header) => {
                    cache.entries.insert(path.clone(), (*len, *modified, header.clone()));
                    header
                }
                Err(_) => {
                    cache.entries.remove(&path);
                    let age = modified.and_then(|m| SystemTime::now().duration_since(m).ok());
                    cache.retry_soon |= age.is_none_or(|age| age < WRITING_WINDOW);
                    continue;
                }
            },
        };
        let Some(mut replay) = header else { continue };
        replay.beatmap = entry.map(meta);
        if query.is_some_and(|q| !q.matches(&replay)) {
            continue;
        }
        if list.len() == limit {
            return Ok((list, true));
        }
        list.push(replay);
    }
    Ok((list, false))
}

/// `{32-hex MD5}-{FileTime}.osr` → (MD5, FileTime); anything else is `None`.
fn parse_name(name: &str) -> Option<(&str, u64)> {
    let stem = name.strip_suffix(".osr")?;
    let (md5, time) = stem.split_once('-')?;
    if md5.len() != 32 || !md5.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if time.is_empty() || !time.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((md5, time.parse().ok()?))
}

/// Header of one stored replay: `Ok(None)` when it is not mania, `Err` when
/// it cannot be read or parsed (yet).
fn read_replay(path: &Path, name: &str) -> Result<Option<RecentReplay>, String> {
    let header = read_header(path)?;
    Ok((header.mode == 3).then(|| to_recent(&header, path.to_path_buf(), name)))
}

/// Parse the header from an 8 KiB prefix; reread the whole file when the
/// header (its lifebar string) runs past the prefix.
fn read_header(path: &Path) -> Result<Replay, String> {
    const PREFIX: u64 = 8 * 1024;
    let mut buf = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(PREFIX).read_to_end(&mut buf))
        .map_err(|e| e.to_string())?;
    match Replay::parse_header(&buf) {
        Ok(replay) => Ok(replay),
        Err(_) if buf.len() as u64 == PREFIX => {
            let all = std::fs::read(path).map_err(|e| e.to_string())?;
            Replay::parse_header(&all).map_err(|e| e.to_string())
        }
        Err(e) => Err(e.to_string()),
    }
}

fn to_recent(r: &Replay, replay_path: PathBuf, name: &str) -> RecentReplay {
    let counts = [r.count_geki, r.count_300, r.count_katu, r.count_100, r.count_50, r.count_miss].map(u32::from);
    let accuracy = accuracy(&counts, r.mods);
    RecentReplay {
        id: format!("stable:{name}"),
        source: Source::Stable,
        replay_path,
        played_at_ms: super::ticks_to_unix_ms(r.timestamp_ticks),
        beatmap_md5: r.beatmap_md5.clone(),
        player: r.player_name.clone(),
        score: i64::from(r.total_score),
        accuracy,
        max_combo: u32::from(r.max_combo),
        rank: rank(accuracy, r.mods).to_string(),
        mods: r.display_mods(),
        counts,
        beatmap: None,
    }
}

/// mania accuracy, same formula as the song-select local board
/// (`songselect_data::local_board`): MAX weighs 305 under ScoreV2, else 300.
fn accuracy(counts: &[u32; 6], mods: u32) -> f64 {
    let [max, great, good, ok, meh, miss] = counts.map(f64::from);
    let max_weight = if mods & SCORE_V2 != 0 { 305.0 } else { 300.0 };
    let total = max + great + good + ok + meh + miss;
    if total > 0.0 {
        (max_weight * max + 300.0 * great + 200.0 * good + 100.0 * ok + 50.0 * meh) / (max_weight * total)
    } else {
        0.0
    }
}

/// Grade via `hub::rank_of`, silver SS/S (XH/SH) under HD/FL/FadeIn
/// (osu 官方 wiki).
fn rank(accuracy: f64, mods: u32) -> &'static str {
    let silver = mods & (HIDDEN | FLASHLIGHT | FADE_IN) != 0;
    match (crate::hub::rank_of(accuracy), silver) {
        ("SS", true) => "XH",
        ("SS", false) => "X",
        ("S", true) => "SH",
        (grade, _) => grade,
    }
}

fn meta(e: &BeatmapEntry) -> BeatmapMeta {
    BeatmapMeta {
        artist: e.artist.clone(),
        title: e.title.clone(),
        artist_unicode: e.artist_unicode.clone(),
        title_unicode: e.title_unicode.clone(),
        version: e.version.clone(),
        creator: e.creator.clone(),
        keys: e.cs.round() as u32,
        stars: e.stars,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    /// Real replays: the committed fixtures plus whatever sits in the
    /// (gitignored) testdata folder.
    fn real_replays() -> Vec<PathBuf> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut out = Vec::new();
        for dir in [root.join("tests/fixtures"), root.join("../testdata")] {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            out.extend(rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "osr")));
        }
        out.sort();
        out
    }

    fn temp_osu_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("recent-stable-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Data/r")).unwrap();
        dir
    }

    #[test]
    fn parses_stored_replay_names() {
        let md5 = "0009c9465107e7885b6d498eac046573";
        assert_eq!(parse_name(&format!("{md5}-133950512075003059.osr")), Some((md5, 133_950_512_075_003_059)));
        assert_eq!(parse_name(&format!("{}-1.osr", md5.to_uppercase())).map(|n| n.1), Some(1));
        for bad in [
            format!("{md5}-133950512075003059.osg"),
            format!("{md5}-133950512075003059"),
            format!("{md5}-.osr"),
            format!("{md5}-12a.osr"),
            format!("{md5}-99999999999999999999999.osr"),
            format!("{md5}133950512075003059.osr"),
            "0009c9465107e7885b6d498eac04657-1.osr".to_string(),
            "0009c9465107e7885b6d498eac04657g-1.osr".to_string(),
            "Player - Artist - Title [Diff] (2026-01-01) OsuMania.osr".to_string(),
        ] {
            assert_eq!(parse_name(&bad), None, "{bad}");
        }
    }

    #[test]
    fn header_parse_matches_full_parse_on_real_replays() {
        let files = real_replays();
        assert!(!files.is_empty(), "no real replays found");
        for path in &files {
            let data = std::fs::read(path).unwrap();
            let full = Replay::parse(&data).unwrap();
            let header = Replay::parse_header(&data).unwrap();
            let blank_tail = Replay { frames: Vec::new(), score_id: 0, score_info_json: None, ..full.clone() };
            assert_eq!(header, blank_tail, "{}", path.display());
            // The prefix path gives the same header.
            assert_eq!(read_header(path).unwrap(), header, "{}", path.display());
        }
        // A prefix that stops inside the header fails instead of guessing.
        let data = std::fs::read(&files[0]).unwrap();
        assert!(Replay::parse_header(&data[..40]).is_err());
    }

    #[test]
    fn grade_and_accuracy_follow_the_local_board() {
        // [geki, 300, katu, 100, 50, miss]
        assert_eq!(accuracy(&[10, 0, 0, 0, 0, 0], 0), 1.0);
        assert_eq!(rank(1.0, 0), "X");
        assert_eq!(rank(1.0, HIDDEN), "XH");
        assert_eq!(rank(0.96, FADE_IN), "SH");
        assert_eq!(rank(0.96, 0), "S");
        assert_eq!(rank(0.91, FLASHLIGHT), "A");
        assert_eq!(rank(0.5, 0), "D");
        // ScoreV2: 300 no longer counts as perfect.
        assert_eq!(accuracy(&[1, 1, 0, 0, 0, 0], 0), 1.0);
        assert!((accuracy(&[1, 1, 0, 0, 0, 0], SCORE_V2) - 605.0 / 610.0).abs() < 1e-12);
        assert_eq!(accuracy(&[0; 6], 0), 0.0);
    }

    #[test]
    fn scan_orders_limits_and_reuses_the_cache() {
        let files = real_replays();
        let mania: Vec<(PathBuf, Replay)> = files
            .iter()
            .map(|p| (p.clone(), Replay::parse_header(&std::fs::read(p).unwrap()).unwrap()))
            .filter(|(_, r)| r.mode == 3)
            .take(3)
            .collect();
        assert!(mania.len() >= 3, "need 3 real mania replays");
        let dir = temp_osu_dir("scan");
        let r = dir.join("Data/r");
        // Name each copy by its own timestamp, as stable does.
        let mut names = Vec::new();
        for (path, header) in &mania {
            let name = format!("{}-{}.osr", header.beatmap_md5, header.timestamp_ticks - FILETIME_TO_TICKS);
            std::fs::copy(path, r.join(&name)).unwrap();
            names.push((header.timestamp_ticks, name));
        }
        names.sort_by(|a, b| b.0.cmp(&a.0));
        // Noise that must be ignored, and a non-mania "replay" newest of all.
        std::fs::write(r.join(format!("{}.osg", names[0].1.trim_end_matches(".osr"))), b"x").unwrap();
        std::fs::write(r.join("readme.txt"), b"x").unwrap();
        let mut not_mania = std::fs::read(&mania[0].0).unwrap();
        not_mania[0] = 0;
        let junk = format!("{}-{}.osr", "f".repeat(32), u64::MAX / 2);
        std::fs::write(r.join(&junk), &not_mania).unwrap();

        let ids = |list: &[RecentReplay]| list.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
        let want: Vec<String> = names.iter().map(|n| format!("stable:{}", n.1)).collect();

        let mut cache = HeaderCache::default();
        let (all, more) = scan(&dir, &[], &[], 10, None, &mut cache).unwrap();
        assert_eq!((ids(&all), more), (want.clone(), false));
        assert_eq!(cache.entries.len(), 4);
        assert_eq!(cache.entries[&r.join(&junk)].2, None);
        let first = &all[0];
        let (_, h) = mania.iter().find(|(_, h)| h.timestamp_ticks == names[0].0).unwrap();
        assert_eq!(first.played_at_ms, super::super::ticks_to_unix_ms(h.timestamp_ticks));
        assert_eq!(first.beatmap_md5, h.beatmap_md5);
        assert_eq!(first.counts, [h.count_geki, h.count_300, h.count_katu, h.count_100, h.count_50, h.count_miss].map(u32::from));
        assert_eq!(first.mods, h.display_mods());
        assert_eq!(first.replay_path, r.join(&names[0].1));
        assert!(first.beatmap.is_none());

        // Limit: has_more while an older mania candidate remains.
        let (two, more) = scan(&dir, &[], &[], 2, None, &mut cache).unwrap();
        assert_eq!((ids(&two), more), (want[..2].to_vec(), true));
        let (zero, more) = scan(&dir, &[], &[], 0, None, &mut cache).unwrap();
        assert!(zero.is_empty() && more);

        // An exhausted list whose remainder is known non-mania: no more.
        let old_junk = format!("{}-1.osr", "e".repeat(32));
        std::fs::write(r.join(&old_junk), &not_mania).unwrap();
        let (_, more) = scan(&dir, &[], &[], 3, None, &mut cache).unwrap();
        assert!(more, "unexamined old file counts as more");
        let _ = scan(&dir, &[], &[], 10, None, &mut cache).unwrap();
        let (three, more) = scan(&dir, &[], &[], 3, None, &mut cache).unwrap();
        assert_eq!((three.len(), more), (3, false));

        // Cache reuse: a rescan does not reopen a file whose size and
        // modification time are unchanged (same-length garbage, time restored).
        for (_, name) in &names {
            let path = r.join(name);
            let meta = std::fs::metadata(&path).unwrap();
            std::fs::write(&path, vec![0u8; meta.len() as usize]).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(meta.modified().unwrap()).unwrap();
        }
        let (again, _) = scan(&dir, &[], &[], 10, None, &mut cache).unwrap();
        assert_eq!(again, all);

        // A changed file is read again; an unreadable one is skipped and
        // not cached, so it comes back once it parses.
        let newest = r.join(&names[0].1);
        std::fs::write(&newest, b"garbage").unwrap();
        let (changed, _) = scan(&dir, &[], &[], 10, None, &mut cache).unwrap();
        assert_eq!(ids(&changed), want[1..].to_vec());
        assert!(!cache.entries.contains_key(&newest));
        assert!(cache.retry_soon, "a just-written unreadable file asks for a retry");
        let (newest_src, _) = mania.iter().find(|(_, h)| h.timestamp_ticks == names[0].0).unwrap();
        std::fs::copy(newest_src, &newest).unwrap();
        let (restored, _) = scan(&dir, &[], &[], 10, None, &mut cache).unwrap();
        assert_eq!(ids(&restored), want.clone());
        assert!(!cache.retry_soon);

        // A deleted file leaves the cache.
        std::fs::remove_file(r.join(&old_junk)).unwrap();
        let _ = scan(&dir, &[], &[], 10, None, &mut cache).unwrap();
        assert!(!cache.entries.contains_key(&r.join(&old_junk)));

        // Restore the originals for the osu!.db checks below.
        for (path, header) in &mania {
            let name = format!("{}-{}.osr", header.beatmap_md5, header.timestamp_ticks - FILETIME_TO_TICKS);
            std::fs::copy(path, r.join(name)).unwrap();
        }

        // osu!.db: metadata filled, converts dropped.
        let entry = |md5: &str, mode: u8| BeatmapEntry {
            md5: md5.to_uppercase(),
            filename: String::new(),
            folder_name: String::new(),
            mode,
            local_offset_ms: 0,
            artist: "A".into(),
            title: "T".into(),
            artist_unicode: String::new(),
            title_unicode: String::new(),
            creator: "C".into(),
            version: "V".into(),
            cs: 7.0,
            ar: 0.0,
            od: 0.0,
            hp: 0.0,
            hitcircles: 0,
            sliders: 0,
            spinners: 0,
            drain_time: 0,
            total_time: 0,
            bpm: 0.0,
            stars: Some(4.5),
            modified: 0,
            last_played: 0,
            status: 0,
        };
        let md5_of = |i: usize| all[i].beatmap_md5.clone();
        let db = [entry(&md5_of(0), 3), entry(&md5_of(1), 0)];
        let (with_db, _) = scan(&dir, &db, &[], 10, None, &mut cache).unwrap();
        let expect_ids: Vec<String> = all.iter().filter(|x| x.beatmap_md5 != md5_of(1)).map(|x| x.id.clone()).collect();
        assert_eq!(ids(&with_db), expect_ids);
        let m = with_db[0].beatmap.as_ref().unwrap();
        assert_eq!((m.title.as_str(), m.keys, m.stars), ("T", 7, Some(4.5)));

        // Search: only the replays whose metadata or player matches.
        let mut named = entry(&md5_of(0), 3);
        named.title_unicode = "Zyxwv Song".into();
        let db = [named, entry(&md5_of(1), 0)];
        let query = Query::parse("zyxwv").unwrap();
        let (found, more) = scan(&dir, &db, &[], 10, Some(&query), &mut cache).unwrap();
        let expect: Vec<String> = all.iter().filter(|x| x.beatmap_md5 == md5_of(0)).map(|x| x.id.clone()).collect();
        assert_eq!((ids(&found), more), (expect.clone(), false));
        let (first, more) = scan(&dir, &db, &[], 1, Some(&query), &mut cache).unwrap();
        assert_eq!((ids(&first), more), (expect[..1].to_vec(), expect.len() > 1));
        let player = Query::parse(&all[0].player).unwrap();
        let (by_player, _) = scan(&dir, &db, &[], 10, Some(&player), &mut cache).unwrap();
        assert!(by_player.iter().any(|x| x.id == all[0].id));
        let none = Query::parse("no-such-map-qqq").unwrap();
        assert_eq!(scan(&dir, &db, &[], 10, Some(&none), &mut cache).unwrap(), (Vec::new(), false));

        // scores.db settles a search without opening the file: it names
        // another player for the newest replay, so a fresh cache searching
        // that replay's real player skips it unread; a non-mania record
        // skips it too.
        let ticks = |x: &RecentReplay| parse_name(x.id.strip_prefix("stable:").unwrap()).unwrap().1 as i64 + FILETIME_TO_TICKS;
        let record = |mode: u8, player: &str| ScoreEntry {
            mode,
            beatmap_md5: all[0].beatmap_md5.clone(),
            player_name: player.into(),
            count_300: 0,
            count_100: 0,
            count_50: 0,
            count_geki: 0,
            count_katu: 0,
            count_miss: 0,
            score: 0,
            max_combo: 0,
            perfect: false,
            mods: 0,
            timestamp_ticks: ticks(&all[0]),
            online_id: 0,
            replay_md5: String::new(),
        };
        for scores in [vec![(String::new(), vec![record(3, "Nobody")])], vec![(String::new(), vec![record(0, &all[0].player)])]] {
            let mut fresh = HeaderCache::default();
            let (hits, _) = scan(&dir, &db, &scores, 10, Some(&player), &mut fresh).unwrap();
            assert!(hits.iter().all(|x| x.id != all[0].id));
            assert!(!fresh.entries.contains_key(&all[0].replay_path));
        }
        let scores = vec![(String::new(), vec![record(3, &all[0].player)])];
        let (hits, _) = scan(&dir, &db, &scores, 10, Some(&player), &mut HeaderCache::default()).unwrap();
        assert!(hits.iter().any(|x| x.id == all[0].id));
        // Two records under one key settle nothing: the header decides, in
        // either order.
        for pair in [[record(3, "Nobody"), record(3, &all[0].player)], [record(3, &all[0].player), record(3, "Nobody")]] {
            let scores = vec![(String::new(), pair.to_vec())];
            let mut fresh = HeaderCache::default();
            let (hits, _) = scan(&dir, &db, &scores, 10, Some(&player), &mut fresh).unwrap();
            assert!(hits.iter().any(|x| x.id == all[0].id));
            assert!(fresh.entries.contains_key(&all[0].replay_path));
        }

        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Real-data timing (dev machine): OSU_ROOT=<osu! install> cargo test
    // recent::stable -- --ignored --nocapture.
    #[test]
    #[ignore = "real-data check: set OSU_ROOT to an osu! install and run with --ignored"]
    fn scans_real_data_r() {
        let Some(root) = std::env::var_os("OSU_ROOT") else {
            eprintln!("OSU_ROOT not set — skipped");
            return;
        };
        let root = Path::new(&root);
        let entries = crate::osu_db::or_no_stable(crate::osu_db::read_file(root));
        let scores = crate::scores_db::read_file(root).unwrap_or_default();
        let mut cache = HeaderCache::default();
        let t = Instant::now();
        let (list, more) = scan(root, &entries, &[], 200, None, &mut cache).unwrap();
        let cold = t.elapsed();
        let t = Instant::now();
        let (again, _) = scan(root, &entries, &[], 200, None, &mut cache).unwrap();
        let warm = t.elapsed();
        assert_eq!(again, list);
        // The FILETIME in each name equals the header ticks.
        for x in &list {
            let name = x.id.strip_prefix("stable:").unwrap();
            let ft = parse_name(name).unwrap().1 as i64;
            assert_eq!(super::super::ticks_to_unix_ms(ft + FILETIME_TO_TICKS), x.played_at_ms, "{name}");
        }
        assert!(list.windows(2).all(|w| w[0].played_at_ms >= w[1].played_at_ms));
        let opened = cache.entries.len();
        let skipped = cache.entries.values().filter(|v| v.2.is_none()).count();
        let with_meta = list.iter().filter(|x| x.beatmap.is_some()).count();
        eprintln!(
            "db entries={} listed={} has_more={more} opened={opened} non-mania/unreadable={skipped} with_meta={with_meta} cold={cold:?} warm={warm:?}",
            entries.len(),
            list.len()
        );
        if let Some(x) = list.first() {
            eprintln!("newest: {} {} {:.4} {} {:?} {:?}", x.player, x.score, x.accuracy, x.rank, x.mods, x.beatmap.as_ref().map(|m| &m.title));
        }

        // Worst-case search: no match, so every file scores.db does not
        // settle is opened (cold), then the same from the cache; and the
        // oldest listed title and the newest replay's player must be found.
        let none = Query::parse("no-such-map-qqq").unwrap();
        let mut cache = HeaderCache::default();
        let t = Instant::now();
        let (found, more) = scan(root, &entries, &scores, 200, Some(&none), &mut cache).unwrap();
        let cold = t.elapsed();
        assert_eq!((found.len(), more), (0, false));
        let t = Instant::now();
        let _ = scan(root, &entries, &scores, 200, Some(&none), &mut cache).unwrap();
        let warm = t.elapsed();
        eprintln!("search (no match): opened={} cold={cold:?} warm={warm:?}", cache.entries.len());
        if let Some(title) = list.last().and_then(|x| x.beatmap.as_ref()).map(|m| m.title.clone()) {
            let q = Query::parse(&title).unwrap();
            let (hits, _) = scan(root, &entries, &scores, 200, Some(&q), &mut cache).unwrap();
            assert!(hits.iter().any(|x| Some(x) == list.last()), "{title}");
        }
        // A replay far past the first page (the oldest one opened above):
        // found by its title with a large limit.
        let first_page: HashSet<&str> = list.iter().map(|x| x.id.as_str()).collect();
        let oldest = cache
            .entries
            .values()
            .filter_map(|v| v.2.as_ref())
            .filter(|r| !first_page.contains(r.id.as_str()))
            .min_by_key(|r| r.played_at_ms)
            .cloned();
        let old_title = oldest.as_ref().and_then(|r| {
            let md5 = r.beatmap_md5.to_ascii_lowercase();
            entries.iter().find(|e| e.md5.to_ascii_lowercase() == md5 && e.mode == 3).map(|e| e.title.clone())
        });
        if let (Some(old), Some(title)) = (oldest, old_title) {
            let q = Query::parse(&title).unwrap();
            let (hits, _) = scan(root, &entries, &scores, 100_000, Some(&q), &mut cache).unwrap();
            assert!(hits.iter().any(|x| x.id == old.id), "{title}");
            eprintln!("old replay found by title: {title} ({} hits)", hits.len());
        }
        if let Some(newest) = list.first() {
            let q = Query::parse(&newest.player).unwrap();
            let t = Instant::now();
            let (hits, _) = scan(root, &entries, &scores, 200, Some(&q), &mut HeaderCache::default()).unwrap();
            eprintln!("search by player (cold): hits={} took={:?}", hits.len(), t.elapsed());
            assert_eq!(hits.first(), Some(newest));
        }
    }
}
