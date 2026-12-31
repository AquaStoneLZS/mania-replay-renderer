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
    pub rank: Option<u32>,
    pub avatar: Option<PathBuf>,
}

/// Song-select settings read from the player's `osu!.<user>.cfg`.
struct OsuSettings {
    group: String,
    sort: String,
    thumbnails: bool,
    language: &'static str,
    unicode: bool,
}

fn read_settings(osu_root: &Path) -> OsuSettings {
    let mut settings = OsuSettings { group: "Show_All".into(), sort: "Title".into(), thumbnails: true, language: "zh", unicode: false };
    let Some(text) = settings_file(osu_root).and_then(|p| std::fs::read_to_string(p).ok()) else {
        return settings;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "ShowUnicode" => settings.unicode = value == "1",
            "Language" => settings.language = if value.starts_with("zh") { "zh" } else { "en" },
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

fn display<'a>(latin: &'a str, original: &'a str, unicode: bool) -> &'a str {
    if unicode && !original.trim().is_empty() { original } else { latin }
}

fn caption(labels: &Value, value: &str) -> String {
    labels["values"][value].as_str().map(str::to_owned).unwrap_or_else(|| value.replace('_', " "))
}

// osu!.db mania column: XH, SH, X, S, A, B, C, D, F, N.
// Silver variants share the grade index and use their own badge when available.
fn grade(value: u8) -> Option<usize> {
    match value {
        0..=1 => Some(value as usize),
        2..=7 => Some(value as usize - 2),
        _ => None,
    }
}

fn select_title(chart: &crate::osu::Beatmap, unicode: bool) -> String {
    let artist = display(&chart.artist, &chart.artist_unicode, unicode);
    let title = display(&chart.title, &chart.title_unicode, unicode);
    let source = chart.source.trim();
    let credit = if source.is_empty() { artist.to_owned() } else { format!("{source} ({artist})") };
    format!("{credit} - {title} [{}]", chart.version)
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
        // Keep equal titles from different sets together, independently of
        // the order in which the local database was updated.
        if sort == "Title" {
            primary.then_with(|| set_key(a).cmp(set_key(b))).then(ia.cmp(ib))
        } else {
            primary.then(ia.cmp(ib))
        }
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
#[derive(Default)]
pub struct SongSelect {
    pub payload: Value,
    pub images: Vec<(String, Vec<u8>)>,
}

impl SongSelect {
    // Small badges may contain screen-sized artwork. The local board uses
    // ordinary grades, including the current replay. A silver difficulty
    // still needs its ordinary fallback if the silver image fails to decode.
    pub(crate) fn needs_texture(&self, kind: &crate::skin::ElementKind) -> bool {
        use crate::gpu::songselect_draw::c::LB_ROWS;
        use crate::skin::{ElementKind, SelectExtra};
        let (rank, silver) = match kind {
            ElementKind::RankingGradeSmall { grade } => (*grade, false),
            ElementKind::SelectExtra(SelectExtra::SilverX) => (0, true),
            ElementKind::SelectExtra(SelectExtra::SilverS) => (1, true),
            _ => return true,
        };
        if !silver && self.payload["scores"].as_array().is_some_and(|scores| {
            scores.iter().take(LB_ROWS).any(|s| s["grade"].as_u64().is_some_and(|g| g.min(5) == rank as u64))
        }) {
            return true;
        }
        self.payload["diffs"].as_array().is_some_and(|diffs| {
            diffs.iter().any(|d| d["rank"] == rank && (!silver || d["silver"] == true))
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build(
    entries: &[BeatmapEntry],
    folder: Option<&str>,
    this_md5: &str,
    this_chart: &crate::osu::Beatmap,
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
    let translations: Value = serde_json::from_str(include_str!("../assets/songselect-tabs.json"))
        .expect("bundled song-select captions");
    let labels = &translations[settings.language];
    let same_keys = settings.group == "Mania_Keys";
    let keys = this_chart.circle_size.round();
    let songs = osu_root.join("Songs");
    let mut thumbs = ThumbSet::default();

    let mut mania: Vec<(usize, &BeatmapEntry)> =
        entries.iter().enumerate()
            .filter(|(_, e)| e.mode == 3 && (!same_keys || e.cs.round() == keys))
            .collect();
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
                    "rank": grade(e.mania_grade),
                    "silver": e.mania_grade < 2,
                    "thumb": thumbs.add(e.set_id, files),
                }));
            }
            let panel = |group: &Vec<&BeatmapEntry>, thumbs: &mut ThumbSet| {
                let first = group.iter().copied()
                    .min_by(|a, b| by_stars(a).total_cmp(&by_stars(b))).unwrap();
                json!({
                    "title": display(&first.title, &first.title_unicode, settings.unicode),
                    "artist": display(&first.artist, &first.artist_unicode, settings.unicode),
                    "creator": first.creator,
                    "version": (group.len() == 1).then(|| first.version.clone()),
                    "keys": first.cs.round().max(1.0) as i64,
                    "played": first.last_played > 0,
                    "thumb": thumbs.add(first.set_id, &SetFiles::Folder(songs.join(&first.folder_name))),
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
                .filter(|e| e.mode == 3 && (!same_keys || e.cs.round() == keys) && folder.is_some_and(|f| e.folder_name == f))
                .collect();
            rows.truncate(MAX_ROWS);
            for e in &rows {
                let selected = e.md5.eq_ignore_ascii_case(this_md5);
                diffs.push(json!({
                    "version": e.version,
                    "keys": e.cs.round().max(1.0) as i64,
                    "stars": stars_at(e, rate),
                    "selected": selected,
                    "played": e.last_played > 0,
                    "rank": grade(e.mania_grade),
                    "silver": e.mania_grade < 2,
                    "thumb": thumbs.add(e.set_id, files),
                }));
            }
            if !rows.iter().any(|e| e.md5.eq_ignore_ascii_case(this_md5)) {
                diffs.push(json!({
                    "version": this_chart.version,
                    "keys": this_chart.circle_size.round().max(1.0) as i64,
                    "stars": Value::Null,
                    "selected": true,
                    "thumb": thumbs.add(this_chart.set_id, files),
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

    let mut images = if settings.thumbnails { thumbs.render(osu_root) } else { Vec::new() };
    let avatar = profile.avatar.as_deref().and_then(avatar_png).map(|png| {
        images.push(("__ss_avatar__.png".to_string(), png));
        "__ss_avatar__"
    });
    let name = profile.name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(player);

    SongSelect {
        payload: json!({
            "info_title": select_title(this_chart, settings.unicode),
            "set_title": display(&this_chart.title, &this_chart.title_unicode, settings.unicode),
            "set_artist": display(&this_chart.artist, &this_chart.artist_unicode, settings.unicode),
            "creator": this_entry.map_or(this_chart.creator.clone(), |e| e.creator.clone()),
            "diffs": diffs,
            "scores": local_board(scores, current),
            "above": above,
            "below": below,
            "captions": labels["captions"],
            "group_label": caption(labels, &settings.group),
            "sort_label": caption(labels, &settings.sort),
            "thumbnails": settings.thumbnails,
            "scroll_position": scroll_position,
            "ranked": this_entry.is_some_and(|e| matches!(e.status, 4 | 5)),
            "profile": {
                "name": name,
                "pp": profile.pp,
                "accuracy": profile.accuracy,
                "level": profile.level,
                "rank": profile.rank,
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

/// A single cover per online set, independent of star order, key filter
/// and the background used for gameplay (stable 实机录像反推).
#[derive(Default)]
struct ThumbSet(Vec<(u32, SetFiles)>);

impl ThumbSet {
    fn add(&mut self, id: u32, files: &SetFiles) -> Option<String> {
        if id == 0 { return None; }
        let index = self.0.iter().position(|(known, _)| *known == id).unwrap_or_else(|| {
            self.0.push((id, files.clone()));
            self.0.len() - 1
        });
        Some(format!("__ss_thumb{index}__"))
    }

    fn render(self, root: &Path) -> Vec<(String, Vec<u8>)> {
        let size = output_px(THUMB_PX);
        let cache = root.join("Data").join("bt");
        std::thread::scope(|scope| {
            let jobs: Vec<_> = self.0.iter().map(|(id, files)| {
                let cache = &cache;
                scope.spawn(move || {
                    cover_png(&cache.join(format!("{id}l.jpg")), size)
                        .or_else(|| cover_png(&cache.join(format!("{id}.jpg")), size))
                        .or_else(|| cover_png(&first_background(files)?, size))
                })
            }).collect();
            jobs.into_iter().enumerate().filter_map(|(i, job)| {
                Some((format!("__ss_thumb{i}__.png"), job.join().ok()??))
            }).collect()
        })
    }
}

// Offline approximation when neither cached size is readable. Sort by
// original file name even when lazer stores each file under its hash.
fn first_background(files: &SetFiles) -> Option<PathBuf> {
    let chart = match files {
        SetFiles::Folder(dir) => std::fs::read_dir(dir).ok()?.flatten()
            .map(|entry| entry.path())
            .filter(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("osu")) && p.is_file())
            .min_by_key(|p| p.file_name().unwrap_or_default().to_string_lossy().to_lowercase())?,
        SetFiles::Stored(entries) => entries.iter()
            .filter(|(name, _)| name.to_ascii_lowercase().ends_with(".osu"))
            .min_by_key(|(name, _)| name.to_lowercase())?.1.clone(),
    };
    let text = std::fs::read_to_string(chart).ok()?;
    crate::beatmap_resources::collect(text.trim_start_matches('\u{feff}'), files).background.map(|bg| bg.path)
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
            set_id: 0,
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
            mania_grade: 9,
        }
    }

    #[test]
    fn preview_covers_and_avatars_use_the_physical_render_height() {
        use crate::gpu::RenderScaleGuard;

        let _outer = RenderScaleGuard::set(2.0);
        for (height, thumb, avatar) in [
            (540, (81, 60), (51, 53)),
            (720, (108, 80), (68, 71)),
            (1080, (162, 120), (102, 106)),
            (1440, (216, 160), (136, 141)),
            (2160, (324, 240), (204, 212)),
        ] {
            let _scale = RenderScaleGuard::for_preview(Some(height)).unwrap();
            assert_eq!(output_px(THUMB_PX), thumb);
            assert_eq!(output_px(AVATAR_PX), avatar);
        }
        assert!(RenderScaleGuard::for_preview(Some(0)).is_err());
        assert!(RenderScaleGuard::for_preview(Some(u32::MAX)).is_err());
        assert_eq!(crate::gpu::render_scale(), 2.0);
        let _default = RenderScaleGuard::for_preview(None).unwrap();
        assert_eq!(output_px(THUMB_PX), THUMB_PX);
    }

    #[test]
    fn covers_follow_set_id_then_cache_then_original_filename() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp")
            .join(format!("select-covers-{}", std::process::id()));
        let cache = root.join("Data/bt");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::create_dir(root.join("a.osu")).unwrap();
        let files = SetFiles::Folder(root.clone());
        let mut thumbs = ThumbSet::default();
        assert!(thumbs.add(0, &files).is_none());
        assert_eq!(thumbs.add(42, &files), thumbs.add(42, &files));
        for (name, colour) in [("late", 30), ("first", 70)] {
            let text = format!("[Events]\n0,0,\"{name}.png\",0,0\n");
            std::fs::write(root.join(format!("{name}.osu")), text).unwrap();
            image::RgbImage::from_pixel(8, 8, image::Rgb([colour; 3])).save(root.join(format!("{name}.png"))).unwrap();
        }
        let stored = SetFiles::Stored(vec![
            ("B.osu".into(), root.join("first.osu")),
            ("a.osu".into(), root.join("late.osu")),
            ("late.png".into(), root.join("late.png")),
        ]);
        assert_eq!(first_background(&stored), Some(root.join("late.png")));
        assert_eq!(first_background(&files), Some(root.join("first.png")));
        let check = |ts: ThumbSet, value: u8| {
            let images = ts.render(&root);
            assert_eq!(images.len(), 1);
            let img = image::load_from_memory(&images[0].1).unwrap().to_rgb8();
            assert!(img.get_pixel(0, 0)[0].abs_diff(value) < 3);
        };
        check(thumbs, 70);
        let sample = |value| {
            let mut ts = ThumbSet::default();
            ts.add(42, &files);
            check(ts, value);
        };
        let save = |name: &str, colour: u8| {
            image::RgbImage::from_pixel(8, 8, image::Rgb([colour; 3])).save(cache.join(name)).unwrap();
        };
        save("42.jpg", 125);
        std::fs::write(cache.join("42l.jpg"), b"broken").unwrap();
        sample(125);
        save("42l.jpg", 190);
        sample(190);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn title_uses_source_and_falls_back_per_field() {
        let chart = crate::osu::Beatmap::parse(
            "[Metadata]\nTitle:Title\nTitleUnicode:曲名\nArtist:Artist\nArtistUnicode: \nVersion:Hard\nSource:Game\n",
        ).unwrap();
        assert_eq!(select_title(&chart, true), "Game (Artist) - 曲名 [Hard]");
        assert_eq!(select_title(&chart, false), "Game (Artist) - Title [Hard]");
        assert_eq!(grade(0), Some(0));
        assert_eq!(grade(1), Some(1));
        assert_eq!((2..8).map(grade).collect::<Vec<_>>(), (0..6).map(Some).collect::<Vec<_>>());
        assert_eq!([8, 9, 255].map(grade), [None; 3]);
    }

    #[test]
    fn small_badges_follow_visible_scores_difficulties_and_silver_fallbacks() {
        use crate::gpu::songselect_draw::c::LB_ROWS;
        use crate::skin::{ElementKind::*, SelectExtra::{SilverS, SilverX}};
        let mut scores = vec![json!({ "grade": 2 }); LB_ROWS];
        scores[0] = json!({ "grade": 0, "current": true });
        scores.push(json!({ "grade": 5 }));
        let select = SongSelect {
            payload: json!({
                "scores": scores,
                "diffs": [{ "rank": 1, "silver": true }, { "rank": 4 }, { "rank": null }, {}],
            }),
            ..Default::default()
        };
        let badge = |grade| RankingGradeSmall { grade };
        for grade in 0..6 {
            assert_eq!(select.needs_texture(&badge(grade)), matches!(grade, 0 | 1 | 2 | 4));
            assert!(!SongSelect::default().needs_texture(&badge(grade)));
        }
        assert!(select.needs_texture(&SelectExtra(SilverS)));
        assert!(!select.needs_texture(&SelectExtra(SilverX)));
        assert!(select.needs_texture(&RankingGrade { grade: 5, silver: false }));
    }

    #[test]
    fn keys_group_filters_neighbours_and_only_transfers_used_silver_badges() {
        use crate::skin::{ElementKind::SelectExtra as Extra, SelectExtra::{SilverS, SilverX}};
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp")
            .join(format!("select-data-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("osu!.test.cfg"),
            "Language = zh_TW\nTreeSortMode = Mania_Keys\nTreeSortMode2 = Title\nShowUnicode = 1\n").unwrap();
        let chart = crate::osu::Beatmap::parse(
            "[Metadata]\nTitle:T\nArtist:A\nArtistUnicode:作者\nVersion:H\n[Difficulty]\nCircleSize:4\n",
        ).unwrap();
        let mut entries = [
            entry("T", "b", "7", 1, 1.0),
            entry("T", "a", "H", 1, 3.0),
            entry("T", "c", "C", 1, 2.0),
            entry("T", "a", "N", 1, 1.0),
        ];
        entries[0].cs = 7.0;
        entries[1].mania_grade = 1;
        entries[2].title_unicode = "曲名".into();
        let ss = build(&entries, None, "a-H", &chart, &SetFiles::Folder(root.clone()),
            &root, "", &Profile::default(), &[], None, 1.0);
        std::fs::remove_file(root.join("osu!.test.cfg")).unwrap();
        std::fs::remove_dir(root).unwrap();
        let p = &ss.payload;
        assert_eq!(p["group_label"], "键数（osu!mania）");
        assert_eq!(p["sort_label"], "标题");
        assert_eq!(p["info_title"], "作者 - T [H]");
        assert_eq!(p["diffs"][0]["version"], "N");
        assert_eq!(p["diffs"][1]["rank"], 1);
        assert_eq!(p["diffs"][1]["selected"], true);
        assert_eq!(p["below"].as_array().unwrap().len(), 1);
        assert_eq!(p["below"][0]["title"], "曲名");
        assert!(ss.needs_texture(&Extra(SilverS)));
        assert!(!ss.needs_texture(&Extra(SilverX)));
        let translations: Value = serde_json::from_str(include_str!("../assets/songselect-tabs.json")).unwrap();
        assert_eq!(caption(&translations["zh"], "Mode"), "模式");
        assert_eq!(caption(&translations["en"], "Mania_Keys"), "Keys (osu!mania)");
        assert_eq!(caption(&translations["en"], "Unlisted_Mode"), "Unlisted Mode");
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
