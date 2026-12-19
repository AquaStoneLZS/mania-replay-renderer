//! A beatmap set lazer's library does not have (a stable `Songs` folder or
//! an imported pack), added to the carousel as lazer would list it right
//! after importing it, so the lazer song select, loader and results still
//! show for such a replay.
//!
//! Lazer source: osu.Game/Beatmaps/BeatmapImporter.cs
//! (`createBeatmapDifficulties`: hashes, difficulty name, object counts;
//! `DateAdded` is the import time) and osu.Game/Beatmaps/BeatmapUpdater.cs
//! (`StarRating` from the ruleset's calculator, `Length` =
//! `CalculatePlayableLength`, `BPM` = 60000 / `GetMostCommonBeatLength`).
//!
//! Approximations: no online metadata lookup (status `None`, no ranked or
//! submitted dates, as an offline import); only the set's mania charts are
//! listed (other rulesets' star ratings are not computed here, and the
//! carousel only shows them as converts).

use std::path::PathBuf;

use md5::{Digest as _, Md5};
use sha2::{Digest as _, Sha256};

use super::carousel::{status, Beatmap, Library, Metadata, Set, Timestamp};

/// The `[General]` and `[Metadata]` keys `crate::osu::Beatmap` does not
/// keep (`LegacyBeatmapDecoder`).
#[derive(Default)]
struct Extra {
    preview_time: i64,
    source: String,
    tags: String,
    beatmap_id: i64,
    set_id: i64,
}

fn extra(text: &str) -> Extra {
    let mut out = Extra { preview_time: -1, beatmap_id: -1, set_id: -1, ..Extra::default() };
    let mut section = "";
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = &line[1..line.len() - 1];
            continue;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match (section, key) {
            ("General", "PreviewTime") => out.preview_time = value.parse().unwrap_or(-1),
            ("Metadata", "Source") => out.source = value.to_string(),
            ("Metadata", "Tags") => out.tags = value.to_string(),
            ("Metadata", "BeatmapID") => out.beatmap_id = value.parse().unwrap_or(-1),
            ("Metadata", "BeatmapSetID") => out.set_id = value.parse().unwrap_or(-1),
            _ => {}
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A stable id from a digest (realm's are random GUIDs).
fn id_of(digest: &[u8]) -> [u8; 16] {
    let mut id = [0; 16];
    id.copy_from_slice(&digest[..16]);
    id
}

impl Library {
    /// Adds the set whose files are `files` (name, path) and returns the
    /// index of its beatmap with `md5`; `None` when no mania chart of the
    /// set has it. Files are reached through [`Library::file_path`].
    pub fn add_folder_set(&mut self, files: &[(String, PathBuf)], md5: &str, now: Timestamp) -> Option<usize> {
        let set = self.sets.len();
        let first = self.beatmaps.len();
        let mut set_online_id = -1;
        let mut charts: Vec<&(String, PathBuf)> = files.iter()
            .filter(|(name, _)| name.to_ascii_lowercase().ends_with(".osu"))
            .collect();
        charts.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, path) in charts {
            let Ok(bytes) = std::fs::read(path) else { continue };
            let text = String::from_utf8_lossy(&bytes);
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let Ok(chart) = crate::osu::Beatmap::parse(text) else { continue };
            if chart.mode != 3 {
                continue;
            }
            let extra = extra(text);
            if set_online_id <= 0 {
                set_online_id = extra.set_id;
            }
            let hash = hex(&Sha256::digest(&bytes));
            let md5_hash = hex(&Md5::digest(&bytes));
            self.external.insert(hash.clone(), path.clone());
            use crate::lazer_play::timing;
            let times = || chart.hit_objects.iter().map(|o| f64::from(o.time_ms));
            let length = match (times().reduce(f64::min), timing::last_object_time(&chart)) {
                (Some(start), Some(end)) => end - start,
                _ => 0.0,
            };
            let points = timing::ControlPoints::from_chart(&chart);
            let beat = timing::most_common_beat_length(&points, timing::last_object_time(&chart));
            let holds = chart.hit_objects.iter().filter(|o| matches!(o.kind, crate::osu::ObjectKind::Hold { .. })).count();
            self.beatmaps.push(Beatmap {
                id: id_of(&Md5::digest(format!("beatmap:{md5_hash}"))),
                set,
                ruleset: "mania".into(),
                ruleset_online_id: 3,
                difficulty_name: chart.version.clone(),
                star_rating: crate::lazer_play::difficulty::Difficulty::new(&chart, 1.0).full.stars,
                status: status::NONE,
                hidden: false,
                md5: md5_hash,
                hash,
                online_id: extra.beatmap_id,
                length,
                bpm: if beat > 0.0 { 60000.0 / beat } else { 0.0 },
                drain_rate: chart.hp_drain,
                circle_size: chart.circle_size,
                overall_difficulty: chart.overall_difficulty,
                approach_rate: chart.approach_rate,
                end_time_object_count: holds as i64,
                total_object_count: chart.hit_objects.len() as i64,
                last_played: None,
                metadata: Metadata {
                    title: chart.title.clone(),
                    title_unicode: chart.title_unicode.clone(),
                    artist: chart.artist.clone(),
                    artist_unicode: chart.artist_unicode.clone(),
                    author: chart.creator.clone(),
                    author_online_id: 1,
                    source: extra.source,
                    tags: extra.tags,
                    user_tags: Vec::new(),
                    preview_time: extra.preview_time,
                    audio_file: chart.audio_filename.clone(),
                    background_file: crate::lazer_play::beatmap::ChartInfo::parse(text).background,
                },
            });
        }
        let beatmaps: Vec<usize> = (first..self.beatmaps.len()).collect();
        let Some(found) = beatmaps.iter().copied().find(|&b| self.beatmaps[b].md5 == md5) else {
            self.beatmaps.truncate(first);
            return None;
        };
        let files = files.iter().map(|(name, path)| {
            let key = format!("folder:{}", path.display());
            self.external.insert(key.clone(), path.clone());
            (name.clone(), key)
        }).collect();
        self.sets.push(Set {
            id: id_of(&Md5::digest(format!("set:{md5}"))),
            online_id: set_online_id,
            date_added: now,
            date_ranked: None,
            date_submitted: None,
            status: status::NONE,
            beatmaps,
            files,
        });
        Some(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_keys() {
        let e = extra("[General]\nPreviewTime: 1234\n\n[Metadata]\nSource:src\nTags:a b\nBeatmapID:5\nBeatmapSetID:7\n[Events]\nPreviewTime: 9\n");
        assert_eq!((e.preview_time, e.source.as_str(), e.tags.as_str(), e.beatmap_id, e.set_id), (1234, "src", "a b", 5, 7));
    }

    const CHART: &str = "osu file format v14

[General]
AudioFilename: audio.mp3
PreviewTime: 500
Mode: 3

[Metadata]
Title:T
TitleUnicode:T
Artist:A
ArtistUnicode:A
Creator:C
Version:V
BeatmapID:11
BeatmapSetID:22

[Difficulty]
HPDrainRate:8
CircleSize:4
OverallDifficulty:8
ApproachRate:5

[Events]
0,0,\"bg.jpg\",0,0

[TimingPoints]
0,500,4,1,0,100,1,0

[HitObjects]
64,192,1000,1,0,0:0:0:0:
192,192,1500,128,0,2500:0:0:0:0:
";

    #[test]
    fn folder_set_lists_the_chart_and_its_files() {
        let dir = std::env::temp_dir().join(format!("folder-set-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let chart = dir.join("map.osu");
        std::fs::write(&chart, CHART).unwrap();
        let bg = dir.join("bg.jpg");
        std::fs::write(&bg, b"x").unwrap();
        let md5 = hex(&Md5::digest(CHART.as_bytes()));
        let files = vec![("map.osu".to_string(), chart.clone()), ("bg.jpg".to_string(), bg.clone())];
        let mut library = Library::default();
        assert_eq!(library.add_folder_set(&files, "0000", (5, 0)), None);
        assert!(library.beatmaps.is_empty() && library.sets.is_empty());
        let b = library.add_folder_set(&files, &md5, (5, 0)).unwrap();
        let beatmap = &library.beatmaps[b];
        assert_eq!((beatmap.ruleset.as_str(), beatmap.difficulty_name.as_str(), beatmap.online_id), ("mania", "V", 11));
        assert_eq!((beatmap.total_object_count, beatmap.end_time_object_count, beatmap.length, beatmap.bpm), (2, 1, 1500.0, 120.0));
        assert_eq!((beatmap.metadata.preview_time, beatmap.metadata.background_file.as_str()), (500, "bg.jpg"));
        let set = &library.sets[beatmap.set];
        assert_eq!((set.online_id, set.date_added, set.status), (22, (5, 0), status::NONE));
        let data = std::path::Path::new("lazer-data");
        assert_eq!(library.file_path(data, &beatmap.hash), Some(chart));
        let (_, key) = set.files.iter().find(|(name, _)| name == "bg.jpg").unwrap();
        assert_eq!(library.file_path(data, key), Some(bg));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
