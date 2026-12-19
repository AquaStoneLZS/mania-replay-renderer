//! lazer's beatmap library: a chart and its set's files in the hashed file
//! store, found by the beatmap's MD5.

use std::path::{Path, PathBuf};

use super::{install, realm::{Obj, Realm}};
use crate::beatmap_resources::SetFiles;

pub struct LazerBeatmap {
    /// The chart in the file store.
    pub chart: PathBuf,
    /// Every file of its beatmap set, for the names the chart refers to.
    pub files: SetFiles,
}

/// `files/<h[0]>/<h[0..2]>/<h>` under the data folder (lazer
/// `osu.Game/Extensions/ModelExtensions.cs`, `GetStoragePath`).
pub fn store_path(data_dir: &Path, hash: &str) -> Option<PathBuf> {
    let (first, pair) = (hash.get(..1)?, hash.get(..2)?);
    Some(data_dir.join("files").join(first).join(pair).join(hash))
}

/// The beatmap with this MD5 in the local lazer library; `None` when lazer
/// has no data folder or no live beatmap matches.
pub fn lookup(md5: &str) -> Result<Option<LazerBeatmap>, String> {
    let Some(data_dir) = install::data_dir() else { return Ok(None) };
    let realm = Realm::open(&data_dir.join("client.realm"))?;
    find_beatmap(&realm, &data_dir, md5)
}

/// The live (not deleted) beatmap with this MD5. The chart is the set file
/// whose hash equals the beatmap's (lazer `BeatmapInfo.File`).
pub fn find_beatmap(realm: &Realm, data_dir: &Path, md5: &str) -> Result<Option<LazerBeatmap>, String> {
    for beatmap in realm.table("Beatmap")?.rows() {
        if beatmap.string("MD5Hash")? != Some(md5) {
            continue;
        }
        let Some(set) = beatmap.link("BeatmapSet")? else { continue };
        if set.bool("DeletePending")? {
            continue;
        }
        let Some(hash) = beatmap.string("Hash")? else { continue };
        let mut owned = false;
        let mut files = Vec::new();
        for usage in set.links("Files")? {
            let (Some(name), Some(stored)) = (usage.string("Filename")?, stored_hash(&usage)?) else {
                continue;
            };
            owned |= stored == hash;
            if let Some(path) = store_path(data_dir, stored) {
                files.push((name.to_string(), path));
            }
        }
        let Some(chart) = store_path(data_dir, hash).filter(|_| owned) else { continue };
        return Ok(Some(LazerBeatmap { chart, files: SetFiles::Stored(files) }));
    }
    Ok(None)
}

/// A `BeatmapCollection`: a name and the MD5s of its beatmaps (kept as
/// hashes, so they may name beatmaps the library does not hold).
///
/// Lazer source: osu.Game/Collections/BeatmapCollection.cs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collection {
    pub name: String,
    pub md5s: Vec<String>,
}

/// Every collection, in the order lazer's `BeatmapCarousel.GetAllCollections`
/// lists them: sorted by name on the realm side, whose string order is not
/// .NET's culture comparison (its remark on punctuation). Approximation:
/// lower-cased code points, equal names in table order; realm-core's exact
/// string order is not ported.
pub fn collections(realm: &Realm) -> Result<Vec<Collection>, String> {
    let mut list = Vec::new();
    for row in realm.table("BeatmapCollection")?.rows() {
        list.push(Collection {
            name: row.string("Name")?.unwrap_or_default().to_string(),
            md5s: row.strings("BeatmapMD5Hashes")?.into_iter().flatten().map(str::to_string).collect(),
        });
    }
    let folded = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<Vec<_>>();
    list.sort_by_cached_key(|c| folded(&c.name));
    Ok(list)
}

/// Whether any collection holds the beatmap with this MD5
/// (`CollectionButton.collectionsChanged`).
pub fn in_any_collection(collections: &[Collection], md5: &str) -> bool {
    collections.iter().any(|c| c.md5s.iter().any(|m| m == md5))
}

/// The stored file's hash of a `RealmNamedFileUsage`.
pub(super) fn stored_hash<'a>(usage: &Obj<'a>) -> Result<Option<&'a str>, String> {
    match usage.link("File")? {
        Some(file) => file.string("Hash"),
        None => Ok(None),
    }
}
