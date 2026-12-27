//! Song-select scene data (native, shared by preview and export): the
//! carousel group the replayed beatmap sits in, its neighbours in the
//! player's own osu! sort order, panel thumbnails and the user panel.
//!
//! Carousel rules (stable 实机录像反推, sort "Date"): beatmaps are sorted
//! one by one and adjacent beatmaps of the same set merge into one panel —
//! four diffs of a set sharing one last-modification date form a group,
//! a diff of the same set added later does not; "Date" orders by osu!.db's
//! last-modification time, ascending. Inside a group the diffs run by
//! star rating (Normal < Advanced < Hard < Hyper on screen, not db order).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::beatmap_resources::SetFiles;
use crate::osu_db::BeatmapEntry;

/// Collapsed panels kept above and below the selected group (the screen
/// fits about five 76.8-unit set panels on each side of centre).
const NEIGHBOURS: usize = 6;
/// Upper bound on expanded rows (Dan packs carry ~20 diffs).
const MAX_ROWS: usize = 64;
/// Thumbnail raster in 1080p pixels: 115×85 units (osu 官方 wiki) × 1080/768.
const THUMB_PX: (u32, u32) = (162, 120);
/// Avatar raster in 1080p pixels: 72.3×75.7 units (stable 实机录像反推).
const AVATAR_PX: (u32, u32) = (102, 106);

/// User-panel overrides from the app settings; empty fields fall back to
/// the replay's player name and omit the rest.
#[derive(Debug, Clone, Default)]
pub struct Profile {
    pub name: Option<String>,
    pub pp: Option<f64>,
    pub accuracy: Option<f64>,
    pub level: Option<f64>,
    pub avatar: Option<PathBuf>,
}

/// Song-select settings read from the player's `osu!.<user>.cfg`.
struct OsuSettings {
    group: String,
    sort: String,
    thumbnails: bool,
    tabs: &'static str,
}

fn read_settings(osu_root: &Path) -> OsuSettings {
    let mut settings = OsuSettings { group: "Show_All".into(), sort: "Title".into(), thumbnails: true, tabs: "zh" };
    let Some(text) = settings_file(osu_root).and_then(|p| std::fs::read_to_string(p).ok()) else {
        return settings;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "Language" => settings.tabs = if value.starts_with("zh") { "zh" } else { "en" },
            "TreeSortMode" => settings.group = value.to_string(),
            "TreeSortMode2" => settings.sort = value.to_string(),
            "SongSelectThumbnails" => settings.thumbnails = value != "0",
            _ => {}
        }
    }
    settings
}

/// stable keeps one `osu!.<Windows user>.cfg` per account; fall back to any
/// per-user cfg when the current user's is missing.
fn settings_file(osu_root: &Path) -> Option<PathBuf> {
    if let Ok(user) = std::env::var("USERNAME") {
        let own = osu_root.join(format!("osu!.{user}.cfg"));
        if own.is_file() {
            return Some(own);
        }
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(osu_root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let n = n.to_lowercase();
                n.starts_with("osu!.") && n.ends_with(".cfg") && n != "osu!.cfg"
            })
        })
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Dropdown captions as the Chinese stable client prints them. Only the
/// values seen on stable screenshots are translated; others show the raw
/// cfg value.
fn group_label(value: &str) -> String {
    match value {
        "Show_All" => "不分组".into(),
        other => other.replace('_', " "),
    }
}

fn sort_label(value: &str) -> String {
    match value {
        "Date" => "添加日期".into(),
        other => other.replace('_', " "),
    }
}

/// Per-beatmap order for a sort mode. Only "Date" is checked against
/// stable; Title/Artist/Creator compare case-insensitively; anything else
/// keeps osu!.db order (unverified against stable).
fn sort_beatmaps(list: &mut [(usize, &BeatmapEntry)], sort: &str) {
    let text = |e: &BeatmapEntry| -> String {
        match sort {
            "Title" => e.title.to_lowercase(),
            "Artist" => e.artist.to_lowercase(),
            "Creator" => e.creator.to_lowercase(),
            _ => String::new(),
        }
    };
    list.sort_by(|(ia, a), (ib, b)| {
        let primary = if sort == "Date" {
            a.modified.cmp(&b.modified)
        } else {
            text(a).cmp(&text(b))
        };
        primary.then(ia.cmp(ib))
    });
}

/// Set identity for merging adjacent beatmaps into one panel.
fn set_key(e: &BeatmapEntry) -> &str {
    if e.folder_name.is_empty() { &e.filename } else { &e.folder_name }
}

/// osu!.db star rating at the session's playback rate (stable 实机行为: the
/// info line, the rows' stars and their order follow the mods). osu!.db only
/// knows the stock DT and HT speeds, so a lazer replay's custom speed has none.
fn stars_at(e: &BeatmapEntry, rate: f32) -> Option<f32> {
    match rate {
        1.0 => e.stars,
        1.5 => e.stars_dt,
        0.75 => e.stars_ht,
        _ => None,
    }
}

/// Song-select payload plus the extra images (thumbnails, avatar) the
/// session decodes into dynamic textures. Image keys are `<name>.png`; the
/// payload refers to them without the extension.
pub struct SongSelect {
    pub payload: Value,
    pub images: Vec<(String, Vec<u8>)>,
}

#[allow(clippy::too_many_arguments)]
pub fn build(
    entries: &[BeatmapEntry],
    folder: Option<&str>,
    this_md5: &str,
    this_chart: &crate::osu::Beatmap,
    chart_path: &Path,
    files: &SetFiles,
    osu_root: &Path,
    player: &str,
    profile: &Profile,
    scores: &[crate::scores_db::ScoreEntry],
    current: Option<&crate::osr::Replay>,
    rate: f32,
) -> SongSelect {
    let settings = read_settings(osu_root);
    // stable 实机录像反推: the original tab texture has no caption.
    let tabs: Value = serde_json::from_str(include_str!("../assets/songselect-tabs.json"))
        .expect("bundled song-select captions");
    // Rows of this chart's own set resolve through a lazer set's file list.
    let stored = matches!(files, SetFiles::Stored(_)).then_some(files);
    let songs = osu_root.join("Songs");
    let chart_of = |e: &BeatmapEntry| songs.join(&e.folder_name).join(&e.filename);

    let mut mania: Vec<(usize, &BeatmapEntry)> =
        entries.iter().enumerate().filter(|(_, e)| e.mode == 3).collect();
    sort_beatmaps(&mut mania, &settings.sort);
    // Runs of adjacent same-set beatmaps = carousel panels.
    let mut groups: Vec<Vec<&BeatmapEntry>> = Vec::new();
    for (_, e) in &mania {
        match groups.last_mut() {
            Some(group) if set_key(group[0]) == set_key(e) => group.push(e),
            _ => groups.push(vec![e]),
        }
    }
    let selected = groups
        .iter()
        .position(|g| g.iter().any(|e| e.md5.eq_ignore_ascii_case(this_md5)));

    let mut thumbs = ThumbSet::default();
    let mut diffs: Vec<Value> = Vec::new();
    let mut above: Vec<Value> = Vec::new();
    let mut below: Vec<Value> = Vec::new();
    match selected {
        Some(index) => {
            let mut group = groups[index].clone();
            let by_stars = |e: &BeatmapEntry| stars_at(e, rate).unwrap_or(f32::MAX);
            group.sort_by(|a, b| by_stars(a).total_cmp(&by_stars(b)));
            if let Some(at) = group.iter().position(|e| e.md5.eq_ignore_ascii_case(this_md5)) {
                if at >= MAX_ROWS {
                    let keep = group.remove(at);
                    group.truncate(MAX_ROWS - 1);
                    group.push(keep);
                }
            }
            group.truncate(MAX_ROWS);
            for e in group {
                diffs.push(json!({
                    "version": e.version,
                    "keys": e.cs.round().max(1.0) as i64,
                    "stars": stars_at(e, rate),
                    "selected": e.md5.eq_ignore_ascii_case(this_md5),
                    "played": e.last_played > 0,
                    "thumb": thumbs.add(&chart_of(e), stored),
                }));
            }
            let panel = |group: &Vec<&BeatmapEntry>, thumbs: &mut ThumbSet| {
                let first = group[0];
                json!({
                    "title": first.title,
                    "artist": first.artist,
                    "creator": first.creator,
                    "version": (group.len() == 1).then(|| first.version.clone()),
                    "keys": first.cs.round().max(1.0) as i64,
                    "played": group.iter().any(|e| e.last_played > 0),
                    "thumb": thumbs.add(&chart_of(first), None),
                })
            };
            for group in groups[..index].iter().rev().take(NEIGHBOURS) {
                above.push(panel(group, &mut thumbs));
            }
            for group in groups[index + 1..].iter().take(NEIGHBOURS) {
                below.push(panel(group, &mut thumbs));
            }
        }
        None => {
            // Not in osu!.db (imported library / scanned siblings): a
            // single-folder listing without neighbours.
            let mut rows: Vec<&BeatmapEntry> = entries
                .iter()
                .filter(|e| e.mode == 3 && folder.is_some_and(|f| e.folder_name == f))
                .collect();
            rows.truncate(MAX_ROWS);
            for e in &rows {
                let selected = e.md5.eq_ignore_ascii_case(this_md5);
                let path = if selected { chart_path.to_path_buf() } else {
                    chart_path.parent().unwrap_or(Path::new(".")).join(&e.filename)
                };
                diffs.push(json!({
                    "version": e.version,
                    "keys": e.cs.round().max(1.0) as i64,
                    "stars": stars_at(e, rate),
                    "selected": selected,
                    "played": e.last_played > 0,
                    "thumb": thumbs.add(&path, stored),
                }));
            }
            if !rows.iter().any(|e| e.md5.eq_ignore_ascii_case(this_md5)) {
                diffs.push(json!({
                    "version": this_chart.version,
                    "keys": this_chart.circle_size.round().max(1.0) as i64,
                    "stars": Value::Null,
                    "selected": true,
                    "thumb": thumbs.add(chart_path, stored),
                }));
            }
        }
    }

    let this_entry = entries.iter().find(|e| e.md5.eq_ignore_ascii_case(this_md5));
    // Scrollbar: where the selected panel sits in the whole listing.
    let scroll_position = match selected {
        Some(index) if groups.len() > 1 => index as f32 / (groups.len() - 1) as f32,
        _ => 0.0,
    };

    let mut images = thumbs.render();
    let avatar = profile.avatar.as_deref().and_then(avatar_png).map(|png| {
        images.push(("__ss_avatar__.png".to_string(), png));
        "__ss_avatar__"
    });
    let name = profile.name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(player);

    SongSelect {
        payload: json!({
            "set_title": this_entry.map_or(this_chart.title.clone(), |e| e.title.clone()),
            "set_artist": this_entry.map_or(this_chart.artist.clone(), |e| e.artist.clone()),
            "creator": this_entry.map_or(this_chart.creator.clone(), |e| e.creator.clone()),
            "diffs": diffs,
            "scores": local_board(scores, current),
            "above": above,
            "below": below,
            "tab_labels": tabs[settings.tabs],
            "group_label": group_label(&settings.group),
            "sort_label": sort_label(&settings.sort),
            "thumbnails": settings.thumbnails,
            "scroll_position": scroll_position,
            "ranked": this_entry.is_some_and(|e| matches!(e.status, 4 | 5)),
            "profile": {
                "name": name,
                "pp": profile.pp,
                "accuracy": profile.accuracy,
                "level": profile.level,
                "avatar": avatar,
            },
        }),
        images,
    }
}

/// Local leaderboard rows (song-select list and the in-game scoreboard):
/// the map's mania scores from scores.db, best first, ties by name
/// (stable 实机行为: all local scores, mods not filtered).
/// The first row matching `current` (the replay being played) is tagged
/// `"current": true`: the song-select list keeps it, the in-game board
/// drops it — a deliberate deviation from stable, excluding the playing
/// replay from the in-game board.
fn local_board(scores: &[crate::scores_db::ScoreEntry], current: Option<&crate::osr::Replay>) -> Vec<Value> {
    const SCORE_V2: i32 = 1 << 29;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    let mut board: Vec<_> = scores.iter().filter(|s| s.mode == 3).collect();
    board.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.player_name.cmp(&b.player_name)));
    let current_row = current.and_then(|replay| board.iter().position(|s| s.is_replay(replay)));
    board.iter().enumerate().map(|(row, s)| {
        let [max, great, good, ok, meh, miss] = [
            s.count_geki, s.count_300, s.count_katu, s.count_100, s.count_50, s.count_miss,
        ].map(f64::from);
        let max_weight = if s.mods & SCORE_V2 != 0 { 305.0 } else { 300.0 };
        let total = max + great + good + ok + meh + miss;
        let acc = if total > 0.0 {
            (max_weight * max + 300.0 * great + 200.0 * good + 100.0 * ok + 50.0 * meh) / (max_weight * total)
        } else {
            0.0
        };
        let grade = ["SS", "S", "A", "B", "C", "D"].iter()
            .position(|g| *g == crate::hub::rank_of(acc)).unwrap_or(5);
        json!({
            "player": s.player_name,
            "score": s.score,
            "combo": s.max_combo,
            "acc": acc * 100.0,
            "grade": grade,
            "mods": s.mods,
            "current": current_row == Some(row),
            "time_ms": (s.timestamp_ticks - 621_355_968_000_000_000) / 10_000,
            "age": age_text(now_ms - (s.timestamp_ticks - 621_355_968_000_000_000) / 10_000),
        })
    }).collect()
}

/// Song-select "new score" marker text, shown for scores under 96 hours
/// old (stable 实机行为): days past 47 h, else hours, minutes, seconds.
fn age_text(age_ms: i64) -> Option<String> {
    let hours = age_ms as f64 / 3_600_000.0;
    if !(0.0..96.0).contains(&hours) {
        return None;
    }
    Some(if hours > 47.0 {
        format!("{}d", (hours / 24.0) as i64)
    } else if hours >= 1.0 {
        format!("{}h", hours as i64)
    } else if hours > 1.0 / 60.0 {
        format!("{}m", (hours * 60.0) as i64)
    } else {
        format!("{}s", (hours * 3600.0) as i64)
    })
}

/// Distinct beatmap backgrounds → thumbnail keys (sets share one BG).
#[derive(Default)]
struct ThumbSet {
    by_path: HashMap<PathBuf, String>,
    order: Vec<PathBuf>,
}

impl ThumbSet {
    /// Key of the thumbnail for this chart's background (None when the
    /// chart or its background cannot be read). `stored` is the file list
    /// of a lazer set; any other chart reads its own folder.
    fn add(&mut self, chart: &Path, stored: Option<&SetFiles>) -> Option<String> {
        let text = std::fs::read_to_string(chart).ok()?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let folder = SetFiles::Folder(chart.parent()?.to_path_buf());
        let bg = crate::beatmap_resources::collect(text, stored.unwrap_or(&folder)).background?.path;
        if let Some(key) = self.by_path.get(&bg) {
            return Some(key.clone());
        }
        let key = format!("__ss_thumb{}__", self.order.len());
        self.by_path.insert(bg.clone(), key.clone());
        self.order.push(bg);
        Some(key)
    }

    /// Decode, centre-crop and scale every background on worker threads.
    fn render(self) -> Vec<(String, Vec<u8>)> {
        let size = output_px(THUMB_PX);
        let mut keyed: Vec<(String, PathBuf)> =
            self.by_path.into_iter().map(|(path, key)| (key, path)).collect();
        keyed.sort();
        std::thread::scope(|scope| {
            let jobs: Vec<_> = keyed
                .iter()
                .map(|(key, path)| scope.spawn(move || (key.clone(), cover_png(path, size))))
                .collect();
            jobs.into_iter()
                .filter_map(|job| job.join().ok())
                .filter_map(|(key, png)| png.map(|png| (format!("{key}.png"), png)))
                .collect()
        })
    }
}

fn avatar_png(path: &Path) -> Option<Vec<u8>> {
    cover_png(path, output_px(AVATAR_PX))
}

/// A 1080p raster size at this thread's render scale.
pub(crate) fn output_px((w, h): (u32, u32)) -> (u32, u32) {
    let scale = crate::gpu::render_scale();
    ((w as f32 * scale).round() as u32, (h as f32 * scale).round() as u32)
}

/// Centre-crop an image to the target aspect, scale it and encode as PNG.
pub(crate) fn cover_png(path: &Path, (w, h): (u32, u32)) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > 24 * 1024 * 1024 {
        return None;
    }
    let img = image::load_from_memory(&bytes).ok()?;
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let ratio = w as f32 / h as f32;
    let (cw, ch) = if iw / ih > ratio { (ih * ratio, ih) } else { (iw, iw / ratio) };
    let crop = img.crop_imm(
        ((iw - cw) / 2.0) as u32,
        ((ih - ch) / 2.0) as u32,
        cw.max(1.0) as u32,
        ch.max(1.0) as u32,
    );
    let scaled = crop.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgba8();
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(scaled)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_board_sorts_best_first_and_formats_rows() {
        let score = |player: &str, score: i32, counts: [u16; 6], mods: i32| crate::scores_db::ScoreEntry {
            mode: 3, beatmap_md5: String::new(), player_name: player.into(),
            count_300: counts[1], count_100: counts[3], count_50: counts[4],
            count_geki: counts[0], count_katu: counts[2], count_miss: counts[5],
            score, max_combo: 100, perfect: false, mods, timestamp_ticks: 621_355_968_000_000_000, online_id: 0,
            replay_md5: String::new(),
        };
        let mut taiko = score("x", 999_999, [1, 0, 0, 0, 0, 0], 0);
        taiko.mode = 1;
        let board = local_board(&[
            score("b", 700_000, [90, 10, 0, 0, 0, 0], 64),
            score("a", 900_000, [100, 0, 0, 0, 0, 0], 0),
            taiko,
        ], None);
        assert_eq!(board.len(), 2);
        assert_eq!(board[0]["player"], "a");
        assert_eq!((board[0]["acc"].as_f64(), board[0]["grade"].as_u64()), (Some(100.0), Some(0)));
        assert_eq!(board[1]["mods"], 64);
        // 1970 is far older than 96 hours: no "new" marker.
        assert!(board[1]["age"].is_null());
        assert_eq!(age_text(3 * 3_600_000 + 5), Some("3h".into()));
        assert_eq!(age_text(50 * 3_600_000), Some("2d".into()));
        assert_eq!(age_text(5 * 60_000 + 1), Some("5m".into()));
        assert_eq!(age_text(30_000), Some("30s".into()));
        assert_eq!(age_text(97 * 3_600_000), None);
        assert_eq!(crate::mods::short_string(64 | 8), "HD,DT");
        assert_eq!(crate::mods::short_string(512 | 64 | 2 | 1), "EZ,NF,NC");
        assert_eq!(crate::mods::short_string((1 << 30) | (1 << 15)), "4K,MR");
        assert_eq!(crate::session::group_thousands(997_569), "997,569");
        assert_eq!(crate::session::group_thousands(-1_234), "-1,234");
        assert_eq!(crate::session::group_thousands(0), "0");
    }

    #[test]
    fn local_board_tags_only_the_first_row_of_the_playing_replay() {
        let score = |player: &str, score: i32, replay_md5: &str| crate::scores_db::ScoreEntry {
            mode: 3, beatmap_md5: String::new(), player_name: player.into(),
            count_300: 1, count_100: 0, count_50: 0, count_geki: 0, count_katu: 0, count_miss: 0,
            score, max_combo: 1, perfect: false, mods: 0, timestamp_ticks: 7, online_id: 0,
            replay_md5: replay_md5.into(),
        };
        let replay = |md5: &str, player: &str, total: i32| crate::osr::Replay {
            mode: 3, osu_version: 0, beatmap_md5: String::new(), player_name: player.into(),
            replay_md5: md5.into(), count_300: 0, count_100: 0, count_50: 0, count_geki: 0,
            count_katu: 0, count_miss: 0, total_score: total, max_combo: 0, full_combo: false,
            mods: 0, lifebar_raw: String::new(), timestamp_ticks: 7, frames: Vec::new(),
            score_id: 0, score_info_json: None,
        };
        let db = [score("a", 900, "AAAA"), score("b", 800, "bbbb"), score("b", 800, "bbbb")];
        let flags = |board: Vec<Value>| board.iter().map(|r| r["current"].as_bool().unwrap()).collect::<Vec<_>>();
        // MD5 match ignores case and tags only the first duplicate.
        assert_eq!(flags(local_board(&db, Some(&replay("BBBB", "x", 0)))), [false, true, false]);
        // Both MD5s present but different: no fallback to ticks/name/score.
        assert_eq!(flags(local_board(&db, Some(&replay("zzzz", "a", 900)))), [false; 3]);
        // Missing MD5 on either side: timestamp + player + score must all match.
        let no_md5 = [score("a", 900, "")];
        assert_eq!(flags(local_board(&no_md5, Some(&replay("zzzz", "a", 900)))), [true]);
        assert_eq!(flags(local_board(&no_md5, Some(&replay("", "a", 901)))), [false]);
        // No replay (Auto): nothing tagged.
        assert_eq!(flags(local_board(&db, None)), [false; 3]);
    }

    fn entry(title: &str, folder: &str, version: &str, modified: i64, stars: f32) -> BeatmapEntry {
        BeatmapEntry {
            md5: format!("{folder}-{version}"),
            filename: format!("{version}.osu"),
            folder_name: folder.into(),
            mode: 3,
            local_offset_ms: 0,
            artist: "A".into(),
            title: title.into(),
            artist_unicode: String::new(),
            title_unicode: String::new(),
            creator: "C".into(),
            version: version.into(),
            cs: 4.0,
            ar: 0.0,
            od: 8.0,
            hp: 8.0,
            hitcircles: 0,
            sliders: 0,
            spinners: 0,
            drain_time: 0,
            total_time: 0,
            bpm: 180.0,
            stars: Some(stars),
            stars_dt: Some(stars * 1.4),
            stars_ht: Some(stars * 0.8),
            modified,
            last_played: 0,
            status: 4,
        }
    }

    #[test]
    fn stars_follow_the_rate() {
        let e = entry("T", "f", "V", 1, 5.0);
        assert_eq!([1.0, 1.5, 0.75, 1.2].map(|rate| stars_at(&e, rate)), [Some(5.0), Some(7.0), Some(4.0), None]);
    }

    #[test]
    fn date_sort_splits_a_set_added_on_two_days() {
        // The stable screenshot case: four diffs added together form one
        // group; the fifth, added later, sits after another set.
        let entries = vec![
            entry("Shika", "s", "Advanced", 10, 2.0),
            entry("Shika", "s", "Hard", 10, 2.5),
            entry("Shika", "s", "Normal", 10, 1.0),
            entry("Shika", "s", "UwU", 30, 4.0),
            entry("Snow", "n", "ADVANCED", 20, 3.0),
        ];
        let mut list: Vec<(usize, &BeatmapEntry)> = entries.iter().enumerate().collect();
        sort_beatmaps(&mut list, "Date");
        let order: Vec<&str> = list.iter().map(|(_, e)| e.version.as_str()).collect();
        assert_eq!(order, ["Advanced", "Hard", "Normal", "ADVANCED", "UwU"]);
    }
}
