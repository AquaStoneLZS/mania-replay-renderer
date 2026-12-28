//! lazer's stored mania scores and their replay files.
//!
//! Lazer source (tag 2026.1117.0-lazer) for every realm column read here:
//! `osu.Game/Scoring/ScoreInfo.cs` (realm class `Score`),
//! `osu.Game/Beatmaps/BeatmapInfo.cs`, `osu.Game/Beatmaps/BeatmapMetadata.cs`,
//! `osu.Game/Beatmaps/BeatmapDifficulty.cs`.

use super::{sort_newest_first, BeatmapMeta, RecentReplay, Source};
use crate::lazer::library::store_path;
use crate::lazer::realm::{Obj, Realm};
use std::path::{Path, PathBuf};

/// Every live (not deleted) mania score in the realm that has a stored
/// replay file, newest first.
pub fn scan(realm: &Realm, data_dir: &Path) -> Result<Vec<RecentReplay>, String> {
    let mut list = Vec::new();
    for row in realm.table("Score")?.rows() {
        // ScoreInfo.cs: `DeletePending`, `Ruleset`, `BeatmapInfo`.
        if row.bool("DeletePending")? || ruleset_of(&row)?.as_deref() != Some("mania") {
            continue;
        }
        let Some(beatmap) = row.link("BeatmapInfo")? else { continue };
        // BeatmapInfo.cs: `BeatmapSet`, `Ruleset`. Converts (a non-mania
        // chart played in mania) are skipped: the renderer opens mania charts only.
        match beatmap.link("BeatmapSet")? {
            Some(set) if !set.bool("DeletePending")? => {}
            _ => continue,
        }
        if ruleset_of(&beatmap)?.as_deref() != Some("mania") {
            continue;
        }
        let Some(replay_path) = replay_file(&row, data_dir)?.filter(|p| p.is_file()) else { continue };
        let Some(id) = row.uuid("ID")? else { continue };
        let date = row.timestamp("Date")?.ok_or("realm: score missing Date")?;
        list.push(RecentReplay {
            id: format!("lazer:{}", hex(&id)),
            source: Source::Lazer,
            replay_path,
            played_at_ms: timestamp_ms(date),
            beatmap_md5: beatmap.string("MD5Hash")?.unwrap_or_default().to_string(),
            player: row.link("User")?.map(|u| u.string("Username")).transpose()?.flatten().unwrap_or_default().to_string(),
            score: row.int("TotalScore")?.unwrap_or(0),
            accuracy: row.double("Accuracy")?.unwrap_or(0.0),
            max_combo: row.int("MaxCombo")?.unwrap_or(0).clamp(0, i64::from(u32::MAX)) as u32,
            // ScoreInfo.cs: `[MapTo(nameof(Rank))] RankInt`.
            rank: rank_name(row.int("Rank")?.unwrap_or(-1)).to_string(),
            // ScoreInfo.cs: `[MapTo("Mods")] ModsJson`, `[MapTo("Statistics")] StatisticsJson`.
            mods: mod_acronyms(row.string("Mods")?.unwrap_or_default()),
            counts: mania_counts(row.string("Statistics")?.unwrap_or_default()),
            beatmap: Some(beatmap_meta(&beatmap)?),
        });
    }
    sort_newest_first(&mut list);
    Ok(list)
}

/// `Ruleset.ShortName` of a score or beatmap.
pub(crate) fn ruleset_of(obj: &Obj<'_>) -> Result<Option<String>, String> {
    Ok(obj.link("Ruleset")?.map(|r| r.string("ShortName")).transpose()?.flatten().map(str::to_string))
}

/// The score's replay in the file store: the first file whose name ends in
/// `.osr`, case-insensitively (lazer source:
/// `osu.Game/Scoring/LegacyDatabasedScore.cs`), at its stored hash's path
/// (`RealmNamedFileUsage.File.Hash`, `GetStoragePath`).
fn replay_file(row: &Obj<'_>, data_dir: &Path) -> Result<Option<PathBuf>, String> {
    for usage in row.links("Files")? {
        let Some(name) = usage.string("Filename")? else { continue };
        if !name.to_ascii_lowercase().ends_with(".osr") {
            continue;
        }
        let hash = match usage.link("File")? {
            Some(file) => file.string("Hash")?,
            None => None,
        };
        return Ok(hash.and_then(|h| store_path(data_dir, h)));
    }
    Ok(None)
}

pub(crate) fn beatmap_meta(beatmap: &Obj<'_>) -> Result<BeatmapMeta, String> {
    let metadata = beatmap.link("Metadata")?;
    let text = |name: &str| -> Result<String, String> {
        Ok(metadata.map(|m| m.string(name)).transpose()?.flatten().unwrap_or_default().to_string())
    };
    let creator = match metadata.map(|m| m.link("Author")).transpose()?.flatten() {
        Some(author) => author.string("Username")?.unwrap_or_default().to_string(),
        None => String::new(),
    };
    // BeatmapDifficulty.cs: `CircleSize`, default
    // `IBeatmapDifficultyInfo.DEFAULT_DIFFICULTY` (5) when absent.
    let circle_size = beatmap.link("Difficulty")?.map(|d| d.float("CircleSize")).transpose()?.flatten().unwrap_or(5.0);
    Ok(BeatmapMeta {
        artist: text("Artist")?,
        title: text("Title")?,
        artist_unicode: text("ArtistUnicode")?,
        title_unicode: text("TitleUnicode")?,
        version: beatmap.string("DifficultyName")?.unwrap_or_default().to_string(),
        creator,
        keys: circle_size.round().max(0.0) as u32,
        // BeatmapInfo.cs: `StarRating`, -1 until computed.
        stars: beatmap.double("StarRating")?.filter(|s| *s >= 0.0).map(|s| s as f32),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Realm timestamp (Unix seconds, signed nanosecond remainder) → Unix ms,
/// saturating on corrupt values.
fn timestamp_ms((seconds, nanos): (i64, i32)) -> i64 {
    seconds.saturating_mul(1000).saturating_add(i64::from(nanos) / 1_000_000)
}

/// `ScoreRank` names by value (lazer source: `osu.Game/Scoring/ScoreRank.cs`,
/// F = -1, D = 0 … XH = 7).
fn rank_name(rank: i64) -> &'static str {
    match rank {
        0 => "D",
        1 => "C",
        2 => "B",
        3 => "A",
        4 => "S",
        5 => "SH",
        6 => "X",
        7 => "XH",
        _ => "F",
    }
}

/// Acronyms of an `APIMod[]` JSON array (lazer source:
/// `osu.Game/Online/API/APIMod.cs`, `[JsonProperty("acronym")]`).
fn mod_acronyms(json: &str) -> Vec<String> {
    let Ok(serde_json::Value::Array(mods)) = serde_json::from_str(json) else { return Vec::new() };
    mods.iter().filter_map(|m| Some(m.get("acronym")?.as_str()?.to_string())).collect()
}

/// `[geki, 300, katu, 100, 50, miss]` from a `Dictionary<HitResult, int>`
/// JSON object keyed by `HitResult` names (lazer source:
/// `osu.Game/Rulesets/Scoring/HitResult.cs`; mania's Perfect, Great, Good,
/// Ok, Meh, Miss). The realm stores them snake_cased (`"perfect"`), so
/// names match case-insensitively.
fn mania_counts(json: &str) -> [u32; 6] {
    const KEYS: [&str; 6] = ["Perfect", "Great", "Good", "Ok", "Meh", "Miss"];
    let mut counts = [0; 6];
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str(json) else { return counts };
    for (key, value) in &map {
        if let Some(i) = KEYS.iter().position(|k| k.eq_ignore_ascii_case(key)) {
            counts[i] = value.as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32;
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_ints_map_to_score_rank_names() {
        let names: Vec<_> = (-1..=8).map(rank_name).collect();
        assert_eq!(names, ["F", "D", "C", "B", "A", "S", "SH", "X", "XH", "F"]);
    }

    #[test]
    fn mods_json_yields_acronyms_in_order() {
        let json = r#"[{"acronym":"DT","settings":{"speed_change":1.3}},{"acronym":"HD"}]"#;
        assert_eq!(mod_acronyms(json), ["DT", "HD"]);
        assert!(mod_acronyms("").is_empty());
        assert!(mod_acronyms("[]").is_empty());
        assert!(mod_acronyms("not json").is_empty());
    }

    #[test]
    fn statistics_json_maps_mania_results() {
        let json = r#"{"none":0,"miss":1,"meh":2,"ok":3,"good":7,"great":80,"perfect":900,"ignore_hit":5,"combo_break":4}"#;
        assert_eq!(mania_counts(json), [900, 80, 7, 3, 2, 1]);
        assert_eq!(mania_counts(r#"{"Great":5}"#), [0, 5, 0, 0, 0, 0]);
        assert_eq!(mania_counts(""), [0; 6]);
    }

    #[test]
    fn realm_timestamps_become_unix_ms() {
        assert_eq!(timestamp_ms((1_700_000_000, 123_456_789)), 1_700_000_000_123);
        assert_eq!(timestamp_ms((0, 0)), 0);
        assert_eq!(timestamp_ms((-1, -500_000_000)), -1_500);
    }

    #[test]
    fn ids_are_lowercase_hex() {
        assert_eq!(hex(&[0x0a, 0xbc, 0xff]), "0abcff");
    }

    /// Lists the real local lazer install's mania scores and checks each
    /// replay against its row. Private user data: prints only, asserts no values.
    #[test]
    #[ignore]
    fn scans_local_install() {
        let Some(data_dir) = crate::lazer::install::data_dir() else {
            eprintln!("no lazer data folder");
            return;
        };
        let realm = Realm::open(&data_dir.join("client.realm")).unwrap();
        let (mut rows, mut mania) = (0, 0);
        for row in realm.table("Score").unwrap().rows() {
            rows += 1;
            if !row.bool("DeletePending").unwrap() && ruleset_of(&row).unwrap().as_deref() == Some("mania") {
                mania += 1;
            }
        }
        let started = std::time::Instant::now();
        let list = scan(&realm, &data_dir).unwrap();
        eprintln!("scan took {:?}", started.elapsed());
        eprintln!("Score rows: {rows}, live mania: {mania}, listed (replay on disk, mania chart): {}", list.len());
        for entry in &list {
            let bytes = std::fs::read(&entry.replay_path).unwrap();
            let replay = crate::osr::Replay::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", entry.id));
            assert_eq!(replay.beatmap_md5, entry.beatmap_md5, "{}", entry.id);
            assert_eq!(replay.player_name, entry.player, "{}", entry.id);
        }
        assert!(list.windows(2).all(|w| w[0].played_at_ms >= w[1].played_at_ms));
        for entry in list.iter().take(3) {
            eprintln!("{entry:#?}");
        }
        if let Some(row) = realm.table("Score").unwrap().rows().find(|r| r.string("Mods").unwrap().is_some_and(|m| m.len() > 2)) {
            eprintln!("sample Statistics: {}", row.string("Statistics").unwrap().unwrap_or_default());
            eprintln!("sample Mods: {}", row.string("Mods").unwrap().unwrap_or_default());
        }
    }
}
