//! lazer `client.realm` reader against the user's local lazer library
//! (decision D14). Skipped when lazer has no data folder.

use std::path::{Path, PathBuf};

use md5::{Digest, Md5};
use osr_reply_loader::{
    beatmap_resources,
    lazer::{
        install, library,
        realm::{Obj, Realm},
    },
    recent,
};

fn open() -> Option<(Realm, PathBuf)> {
    let Some(dir) = install::data_dir() else {
        eprintln!("lazer has no data folder: skipped");
        return None;
    };
    Some((Realm::open(&dir.join("client.realm")).unwrap(), dir))
}

fn md5_of(path: &Path) -> String {
    Md5::digest(std::fs::read(path).unwrap()).iter().map(|b| format!("{b:02x}")).collect()
}

fn file_hash<'a>(usage: Obj<'a>) -> &'a str {
    let file = usage.link("File").unwrap().unwrap();
    file.string("Hash").unwrap().unwrap()
}

// lazer 2026.1117.0-lazer, osu.Game/Beatmaps/BeatmapSetInfoExtensions.cs: GetFile.
fn listed_audio(beatmap: Obj<'_>, dir: &Path, name: &str) -> Option<PathBuf> {
    let set = beatmap.link("BeatmapSet").unwrap().unwrap();
    let usage = set.links("Files").unwrap().into_iter().find(|file| {
        file.string("Filename")
            .unwrap()
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    })?;
    Some(library::store_path(dir, file_hash(usage)).unwrap())
}

#[test]
fn beatmaps_resolve_to_their_stored_files() {
    let Some((realm, dir)) = open() else { return };
    let beatmaps = realm.table("Beatmap").unwrap();
    assert!(!beatmaps.is_empty());
    let step = (beatmaps.len() / 200).max(1);
    let mut checked = 0;
    let (mut audio, mut unlisted) = (0, 0);
    for beatmap in beatmaps.rows().step_by(step) {
        let Some(md5) = beatmap.string("MD5Hash").unwrap() else {
            continue;
        };
        let Some(found) = library::find_beatmap(&realm, &dir, md5).unwrap() else {
            continue;
        };
        assert_eq!(md5_of(&found.chart), md5, "chart of {md5}");
        let text = String::from_utf8_lossy(&std::fs::read(&found.chart).unwrap()).into_owned();
        let resources = beatmap_resources::collect(&text, &found.files);
        let metadata = beatmap.link("Metadata").unwrap().unwrap();
        let name = metadata.string("AudioFile").unwrap().unwrap_or("");
        if !name.is_empty() {
            if let Some(path) = listed_audio(beatmap, &dir, name) {
                assert_eq!(resources.audio_path.as_ref(), Some(&path), "audio of {md5}");
                assert!(path.is_file(), "audio of {md5}");
                audio += 1;
            } else {
                assert!(resources.audio_path.is_none(), "unlisted audio of {md5}");
                unlisted += 1;
            }
        }
        if let Some(background) = &resources.background {
            assert!(background.path.is_file(), "background of {md5}");
        }
        checked += 1;
    }
    assert!(checked > 0, "no live beatmap among {} rows", beatmaps.len());
    assert!(
        audio > 0 || unlisted == 0,
        "none of {unlisted} audio references listed in their sets"
    );
    eprintln!(
        "checked {checked} of {} beatmaps, {audio} audio files, {unlisted} unlisted",
        beatmaps.len()
    );
}

// lazer 2026.1117.0-lazer, osu.Game/Scoring/ScoreInfo.cs.
fn linked_beatmap(score: Obj<'_>) -> Option<Obj<'_>> {
    let beatmap = score.link("BeatmapInfo").unwrap()?;
    assert_eq!(
        beatmap.string("Hash").unwrap().unwrap(),
        score.string("BeatmapHash").unwrap().unwrap()
    );
    Some(beatmap)
}

// Cross-check GetStoragePath (osu.Game/Extensions/ModelExtensions.cs)
// independently before testing whether the file exists.
fn replay_path(dir: &Path, hash: &str) -> PathBuf {
    assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
    let path = dir
        .join("files")
        .join(&hash[..1])
        .join(&hash[..2])
        .join(hash);
    assert_eq!(library::store_path(dir, hash).unwrap(), path);
    path
}

#[test]
fn stored_lazer_replays_find_their_beatmap() {
    let Some((realm, dir)) = open() else { return };
    let scores = realm.table("Score").unwrap();
    let recent = recent::lazer::scan(&realm, &dir).unwrap();
    let (mut live, mut other) = (Vec::new(), Vec::new());
    let mut has_live_link = false;
    let mut missing = 0;
    for score in scores.rows() {
        let ruleset = score
            .link("Ruleset")
            .unwrap()
            .and_then(|r| r.string("ShortName").unwrap());
        if ruleset != Some("mania") || score.bool("DeletePending").unwrap() {
            continue;
        }
        for usage in score.links("Files").unwrap() {
            let name = usage.string("Filename").unwrap().unwrap_or("");
            if !name.to_ascii_lowercase().ends_with(".osr") {
                continue;
            }
            let hash = file_hash(usage);
            let linked = linked_beatmap(score);
            let set = linked.and_then(|b| b.link("BeatmapSet").unwrap());
            let required = set.is_some_and(|s| !s.bool("DeletePending").unwrap());
            has_live_link |= required;
            let path = replay_path(&dir, hash);
            if !path.try_exists().unwrap() {
                assert!(
                    !recent.iter().any(|r| r.replay_path == path),
                    "missing replay listed"
                );
                missing += 1;
                continue;
            }
            let files = if required { &mut live } else { &mut other };
            files.push((linked, path));
        }
    }
    // Sample each group separately so even a single live link is tested.
    let step = ((live.len() + other.len()) / 200).max(1);
    let live_sample = live.iter().step_by(step).map(|file| (true, file));
    let other_sample = other.iter().step_by(step).map(|file| (false, file));
    let (mut checked, mut parsed) = (0, 0);
    for (required, (linked, path)) in live_sample.chain(other_sample) {
        let bytes = std::fs::read(path).unwrap();
        let replay = osr_reply_loader::osr::Replay::parse(&bytes).unwrap();
        parsed += 1;
        if let Some(beatmap) = linked {
            assert_eq!(
                beatmap.string("MD5Hash").unwrap(),
                Some(replay.beatmap_md5.as_str())
            );
        }
        let found = library::find_beatmap(&realm, &dir, &replay.beatmap_md5).unwrap();
        if required {
            assert!(found.is_some(), "live beatmap missing for stored replay");
        }
        if let Some(found) = found {
            assert_eq!(md5_of(&found.chart), replay.beatmap_md5);
            checked += 1;
        }
    }
    assert!(
        parsed > 0 || missing == 0,
        "all {missing} replay files missing"
    );
    assert!(
        !has_live_link || !live.is_empty(),
        "all replays linked to live beatmaps missing"
    );
    assert!(
        checked > 0 || (!has_live_link && recent.is_empty()),
        "no replay matched a beatmap"
    );
    eprintln!(
        "{parsed} stored mania replays parsed, {checked} matched, {missing} missing from disk"
    );
}

/// Every `GroupMode` presents the local library: groups come in ascending
/// order, no beatmap is lost by a mode that keeps all of them, and the
/// guest's top ranks resolve to beatmaps of the library.
#[test]
fn every_group_mode_presents_the_library() {
    use osr_reply_loader::lazer::carousel::{local_top_ranks, Criteria, GroupInputs, GroupMode, Item, Library, Presented, SortMode};
    let Some((realm, _)) = open() else { return };
    let library = Library::read(&realm).unwrap();
    let english = |_: &str, fallback: &str| fallback.to_string();
    let status = |s: i64| format!("status {s}");
    let top_ranks = local_top_ranks(&realm, "mania").unwrap();
    assert!(top_ranks.values().all(|r| (-1..=7).contains(r)));
    let ids: std::collections::HashSet<_> = library.beatmaps.iter().map(|b| b.id).collect();
    eprintln!("{} of {} top ranks name a beatmap of the library", top_ranks.keys().filter(|id| ids.contains(*id)).count(), top_ranks.len());
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
    let inputs = GroupInputs {
        now, culture: "en", tr: &english, status_title: &status, collections: library_collections(&realm), top_ranks,
        favourite_sets: Default::default(),
    };
    let modes = [
        "None", "Artist", "Author", "BPM", "Collections", "DateAdded", "DateRanked", "Difficulty", "Favourites", "LastPlayed",
        "Length", "MyMaps", "RankAchieved", "RankedStatus", "Source", "Title", "Variant",
    ];
    let mut base = None;
    for name in modes {
        let mut criteria = Criteria::from_settings(&Default::default());
        criteria.sort = SortMode::Difficulty;
        criteria.group = GroupMode::parse(name).unwrap();
        let presented = Presented::new(&library, &criteria, &inputs);
        let beatmaps = presented.items.iter().filter(|i| matches!(i, Item::Beatmap { .. })).count();
        let groups: Vec<_> = presented.items.iter().filter_map(|i| match i {
            Item::Group { def, nested } => Some((presented.defs[*def].order, presented.defs[*def].title.as_str(), *nested)),
            _ => None,
        }).collect();
        assert!(groups.windows(2).all(|w| w[0].0 <= w[1].0), "{name}: groups out of order");
        if name != "None" {
            assert_eq!(groups.iter().map(|g| g.2).sum::<usize>(), beatmaps, "{name}: nested counts");
        }
        // The modes that sort every beatmap into exactly one group keep them all.
        if matches!(name, "None" | "Artist" | "Author" | "BPM" | "DateAdded" | "DateRanked" | "Difficulty" | "LastPlayed" | "Length"
            | "RankAchieved" | "RankedStatus" | "Source" | "Title" | "Variant")
        {
            assert_eq!(beatmaps, *base.get_or_insert(beatmaps), "{name}: beatmaps lost");
        }
        eprintln!("{name}: {} groups, {beatmaps} beatmaps; first {:?}", groups.len(), groups.iter().take(4).collect::<Vec<_>>());
    }
}

fn library_collections(realm: &Realm) -> Vec<library::Collection> {
    library::collections(realm).unwrap()
}

/// The `BeatmapCollection` table decodes: every collection's string list
/// holds 32-digit hexadecimal MD5s, and the lists agree with a count taken
/// straight from the table.
#[test]
fn collections_decode_their_beatmap_hashes() {
    let Some((realm, _)) = open() else { return };
    let table = realm.table("BeatmapCollection").unwrap();
    let collections = library::collections(&realm).unwrap();
    assert_eq!(collections.len(), table.len());
    let mut total = 0;
    for collection in &collections {
        for md5 in &collection.md5s {
            assert!(md5.len() == 32 && md5.bytes().all(|b| b.is_ascii_hexdigit()), "{:?} holds {md5:?}", collection.name);
        }
        total += collection.md5s.len();
    }
    let by_row: usize = table.rows().map(|row| row.strings("BeatmapMD5Hashes").unwrap().len()).sum();
    assert_eq!(total, by_row);
    eprintln!("{} collections, {total} hashes", collections.len());
    for collection in &collections {
        eprintln!("  {:?}: {}", collection.name, collection.md5s.len());
    }
    // A hash that resolves to a live beatmap of the library.
    let beatmaps = osr_reply_loader::lazer::carousel::Library::read(&realm).unwrap();
    let resolved = collections.iter().flat_map(|c| &c.md5s).filter(|md5| beatmaps.find_md5(md5).is_some()).count();
    eprintln!("{resolved} of {total} hashes name a beatmap in the library");
    if let Some(md5) = collections.iter().flat_map(|c| &c.md5s).find(|md5| beatmaps.find_md5(md5).is_some()) {
        assert!(library::in_any_collection(&collections, md5));
    }
    assert!(!library::in_any_collection(&collections, "00000000000000000000000000000000"));
}
