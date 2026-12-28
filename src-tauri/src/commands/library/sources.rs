//! Keep directory walks off the UI thread and out of the startup path.
//! Only an explicit replay lookup or library browse starts a WIP scan.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

use tauri::{AppHandle, Manager};

use super::{
    Cached,
    catalog::{Builder, Catalog, Location, SongQuery},
    charts, database, file_stamp, snapshot,
};
use crate::{
    beatmap_resources::SetFiles,
    commands::storage,
    lazer,
    recent::{self, BeatmapMeta},
    shell::import::{self, IndexEntry},
};

type Stamp = (SystemTime, u64);

#[derive(PartialEq)]
struct Inputs {
    stable: Option<PathBuf>,
    db: Option<Stamp>,
    lazer: Option<PathBuf>,
    realm: Option<Stamp>,
    root: PathBuf,
    index: Option<Stamp>,
    external: Vec<PathBuf>,
}

#[derive(Default)]
pub(super) struct Cache {
    inputs: Option<Inputs>,
    catalog: Arc<Catalog>,
    lazer: Option<Cached<Vec<LazerChart>>>,
}

pub(super) fn current(app: &AppHandle) -> Result<Arc<Catalog>, String> {
    let cache = Arc::clone(&database(app)?.catalog);
    let cache = cache.lock().map_err(|_| "library lock poisoned")?;
    Ok(Arc::clone(&cache.catalog))
}

pub(super) fn load(app: &AppHandle, query: &SongQuery) -> Result<Arc<Catalog>, String> {
    let cache = Arc::clone(&database(app)?.catalog);
    let mut cache = cache.lock().map_err(|_| "library lock poisoned")?;
    let (root, external) = storage::roots(app)?;
    let stable = (!query.osu_path.is_empty()).then(|| PathBuf::from(&query.osu_path));
    let lazer = lazer::install::data_dir();
    let inputs = Inputs {
        db: stable.as_ref().and_then(|dir| file_stamp(&dir.join("osu!.db")).ok()),
        stable,
        realm: lazer.as_ref().and_then(|dir| file_stamp(&dir.join("client.realm")).ok()),
        lazer,
        index: file_stamp(&root.join("index.json")).ok(),
        root,
        external,
    };
    if !query.refresh && cache.inputs.as_ref() == Some(&inputs) {
        return Ok(Arc::clone(&cache.catalog));
    }

    let mut builder = Builder::default();
    if let Some(dir) = &inputs.stable {
        match charts(app, dir) {
            Ok(entries) => {
                let songs = dir.join("Songs");
                for e in entries.iter().filter(|e| e.mode == 3) {
                    let path = songs.join(&e.folder_name).join(&e.filename);
                    let folder = if e.folder_name.is_empty() { &e.filename } else { &e.folder_name };
                    builder.add(
                        folder.clone(),
                        &e.md5,
                        recent::stable::meta(e),
                        Location { source: "stable", stars: e.stars, path, stored: None },
                    );
                }
            }
            Err(_) => builder.errors.push("stable"),
        }
    }
    if let Some(dir) = &inputs.lazer {
        match snapshot(&mut cache.lazer, dir.join("client.realm"), || lazer_charts(dir)) {
            Ok(entries) => add_lazer(&mut builder, &entries),
            Err(_) => builder.errors.push("lazer"),
        }
    } else {
        cache.lazer = None;
    }
    let default = app.path().app_local_data_dir().is_ok_and(|dir| dir.join("library") == inputs.root);
    add_imported(&mut builder, &inputs.root, default);
    let external = Arc::clone(&database(app)?.external);
    let mut external = external.lock().map_err(|_| "external library lock poisoned")?;
    if query.refresh || external.roots != inputs.external {
        external.scan(&inputs.external);
    }
    external.append(&mut builder);
    drop(external);
    cache.inputs = Some(inputs);
    cache.catalog = Arc::new(builder.finish());
    Ok(Arc::clone(&cache.catalog))
}

fn add_imported(builder: &mut Builder, root: &Path, default: bool) {
    let Ok(entries) = storage::read_index(root, default) else {
        builder.errors.push("imported");
        return;
    };
    for mut entry in entries {
        let path = root.join(&entry.path);
        // Older imports lack the creator field. Backfill in memory only.
        if entry.creator.is_empty() {
            let Some(updated) = import::index_file(&path, root, &entry.folder) else { continue };
            entry = updated;
        }
        add_file(builder, "imported", &entry, path);
    }
}

fn add_file(builder: &mut Builder, source: &'static str, entry: &IndexEntry, path: PathBuf) {
    let meta = BeatmapMeta {
        title: entry.title.clone(),
        artist: entry.artist.clone(),
        title_unicode: entry.title_unicode.clone(),
        artist_unicode: entry.artist_unicode.clone(),
        creator: entry.creator.clone(),
        version: entry.version.clone(),
        keys: entry.keys.max(1) as u32,
        stars: None,
    };
    builder.add(entry.folder.clone(), &entry.md5, meta, Location { source, stars: None, path, stored: None });
}

struct LazerChart {
    folder: usize,
    md5: String,
    meta: BeatmapMeta,
    path: PathBuf,
    backgrounds: Arc<SetFiles>,
}

fn add_lazer(builder: &mut Builder, entries: &[LazerChart]) {
    for e in entries {
        builder.add(
            e.folder.to_string(),
            &e.md5,
            e.meta.clone(),
            Location { source: "lazer", stars: e.meta.stars, path: e.path.clone(), stored: Some(Arc::clone(&e.backgrounds)) },
        );
    }
}

/// lazer 源码 (2026.1117.0-lazer): osu.Game/Beatmaps/BeatmapSetInfo.cs,
/// BeatmapInfo.cs, BeatmapMetadata.cs and Database/RealmDetachedBeatmapStore.cs.
/// Read just the native mania rows; keep thumbnail references once per pack.
fn lazer_charts(dir: &Path) -> Result<Vec<LazerChart>, String> {
    let realm = lazer::realm::Realm::open(&dir.join("client.realm"))?;
    let mut charts = Vec::new();
    for (folder, set) in realm.table("BeatmapSet")?.rows().enumerate() {
        if set.bool("DeletePending")? || set.bool("Protected")? {
            continue;
        }
        let mut maps = Vec::new();
        let mut names = Vec::new();
        for map in set.links("Beatmaps")? {
            if recent::lazer::ruleset_of(&map)?.as_deref() != Some("mania") {
                continue;
            }
            let (Some(hash), Some(md5)) = (map.string("Hash")?, map.string("MD5Hash")?) else { continue };
            if let Some(metadata) = map.link("Metadata")? {
                if let Some(name) = metadata.string("BackgroundFile")? {
                    names.push(name);
                }
            }
            maps.push((map, hash, md5));
        }
        if maps.is_empty() {
            continue;
        }
        let mut backgrounds = Vec::new();
        let mut owned = Vec::new();
        for usage in set.links("Files")? {
            let Some(file) = usage.link("File")? else { continue };
            let (Some(name), Some(hash)) = (usage.string("Filename")?, file.string("Hash")?) else { continue };
            if !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            owned.push(hash);
            if names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                if let Some(path) = lazer::library::store_path(dir, hash) {
                    backgrounds.push((name.to_owned(), path));
                }
            }
        }
        let backgrounds = Arc::new(SetFiles::Stored(backgrounds));
        for (map, hash, md5) in maps {
            if !owned.contains(&hash) {
                continue;
            }
            let Some(path) = lazer::library::store_path(dir, hash) else { continue };
            charts.push(LazerChart {
                folder,
                md5: md5.to_owned(),
                meta: recent::lazer::beatmap_meta(&map)?,
                path,
                backgrounds: Arc::clone(&backgrounds),
            });
        }
    }
    Ok(charts)
}

#[derive(Default)]
pub(super) struct External {
    roots: Vec<PathBuf>,
    files: BTreeMap<PathBuf, (Stamp, Option<IndexEntry>)>,
    by_md5: HashMap<String, Vec<PathBuf>>,
    incomplete: bool,
}

impl External {
    fn scan(&mut self, roots: &[PathBuf]) -> bool {
        let mut old = std::mem::take(&mut self.files);
        let mut changed = self.roots != roots;
        let was_incomplete = self.incomplete;
        self.incomplete = false;
        self.roots = roots.to_vec();
        for root in roots {
            let mut pending = vec![root.clone()];
            while let Some(dir) = pending.pop() {
                if !fs::symlink_metadata(&dir).is_ok_and(|m| !import::is_link(&m)) {
                    self.incomplete = true;
                    continue;
                }
                let Ok(children) = fs::read_dir(&dir) else {
                    self.incomplete = true;
                    continue;
                };
                for child in children {
                    let Ok(child) = child else {
                        self.incomplete = true;
                        continue;
                    };
                    let Ok(meta) = child.metadata() else {
                        self.incomplete = true;
                        continue;
                    };
                    if import::is_link(&meta) {
                        continue;
                    }
                    let path = child.path();
                    if meta.is_dir() {
                        pending.push(path);
                        continue;
                    }
                    if !meta.is_file() || !path.extension().is_some_and(|x| x.eq_ignore_ascii_case("osu")) {
                        continue;
                    }
                    let stamp = (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
                    if let Some(cached) = old.remove(&path).filter(|(previous, _)| *previous == stamp) {
                        self.files.insert(path, cached);
                        continue;
                    }
                    changed = true;
                    let entry = import::index_file(&path, root, &dir.to_string_lossy()).map(|mut entry| {
                        // A WIP folder can hold several unrelated songs.
                        entry.folder.push_str(&format!("\n{}\n{}", entry.artist, entry.title));
                        entry
                    });
                    self.files.insert(path, (stamp, entry));
                }
            }
        }
        if !changed && old.is_empty() && self.incomplete == was_incomplete {
            return false;
        }
        self.by_md5.clear();
        for (path, (_, entry)) in &self.files {
            if let Some(entry) = entry {
                self.by_md5.entry(entry.md5.clone()).or_default().push(path.clone());
            }
        }
        true
    }

    fn append(&self, builder: &mut Builder) {
        if self.incomplete {
            builder.errors.push("external");
        }
        for (path, (_, entry)) in &self.files {
            if let Some(entry) = entry {
                add_file(builder, "external", entry, path.clone());
            }
        }
    }

    fn find(&self, md5: &str) -> Option<PathBuf> {
        self.by_md5
            .get(&md5.to_ascii_lowercase())?
            .iter()
            .find_map(|path| (file_stamp(path).ok()? == self.files.get(path)?.0).then(|| path.clone()))
    }
}

/// Recent replay cards never trigger or wait on a directory walk.
pub(in crate::commands) fn cached_external(app: &AppHandle, md5: &str) -> Option<PathBuf> {
    let (_, roots) = storage::roots(app).ok()?;
    let cache = Arc::clone(&database(app).ok()?.external);
    let cache = cache.try_lock().ok()?;
    if cache.roots != roots {
        return None;
    }
    cache.find(md5)
}

/// A newly saved WIP may have a new MD5, even without a change to the
/// directory's modification time. Check the changed files on a cache miss.
pub(in crate::commands) fn find_external(app: &AppHandle, md5: &str) -> Result<Vec<PathBuf>, String> {
    let (_, roots) = storage::roots(app)?;
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    let cache = Arc::clone(&database(app)?.external);
    let mut cache = cache.lock().map_err(|_| "external library lock poisoned")?;
    let changed = (cache.roots != roots || cache.find(md5).is_none()) && cache.scan(&roots);
    // Replay lookup verifies the current contents after releasing the lock.
    let paths = cache.by_md5.get(&md5.to_ascii_lowercase()).cloned().unwrap_or_default();
    let incomplete = cache.incomplete;
    drop(cache);
    if changed {
        // Never hold the external lock while taking the catalog lock.
        let catalog = Arc::clone(&database(app)?.catalog);
        catalog.lock().map_err(|_| "library lock poisoned")?.inputs = None;
    }
    if incomplete && paths.is_empty() {
        return Err("external library unavailable".into());
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn old_import_and_read_only_wip_share_a_chart_without_clients() {
        let scratch = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("temp").join(format!(
            "catalog-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let imported = scratch.join("library");
        let external = scratch.join("WIP");
        fs::create_dir_all(imported.join("pack")).unwrap();
        fs::create_dir_all(&external).unwrap();
        let text = "osu file format v14\n[General]\nMode:3\n[Metadata]\nTitle:Test\nTitleUnicode:测试\nArtist:Artist\nCreator:Mapper\nVersion:Easy\n[Difficulty]\nCircleSize:4\n[Events]\n0,0,\"bg.png\",0,0\n";
        let map = imported.join("pack/test.osu");
        fs::write(&map, text).unwrap();
        image::RgbImage::new(8, 8).save(imported.join("pack/bg.png")).unwrap();
        let md5 = import::index_file(&map, &imported, "pack").unwrap().md5;
        let legacy = json!([{
            "md5": md5, "path": "pack/test.osu", "folder": "pack", "title": "Test",
            "artist": "Artist", "version": "Easy", "keys": 4, "mode": 3,
        }])
        .to_string();
        fs::write(imported.join("index.json"), &legacy).unwrap();
        let wip = external.join("test.OSU");
        fs::write(&wip, text).unwrap();
        fs::write(external.join("other.osu"), text.replace("Mode:3", "Mode:0")).unwrap();
        let mut b = Builder::default();
        add_imported(&mut b, &imported, false);
        let mut cache = External::default();
        assert!(cache.scan(std::slice::from_ref(&external)));
        assert!(!cache.scan(std::slice::from_ref(&external)));
        assert_eq!(cache.find(&md5).as_ref(), Some(&wip));
        cache.append(&mut b);
        let catalog = b.finish();
        let query = serde_json::from_value(json!({"search":"mapper 测试"})).unwrap();
        let page = catalog.page(&query);
        assert_eq!(page["total"], 1);
        assert_eq!(page["errors"], json!([]));
        assert_eq!(page["sets"][0]["sources"], json!(["imported", "external"]));
        assert_eq!(catalog.page(&SongQuery::default())["sets"][0]["count"], 1);
        assert!(catalog.thumbnail(&md5).unwrap().starts_with("data:image/jpeg;base64,"));
        assert_eq!(fs::read_to_string(imported.join("index.json")).unwrap(), legacy);
        assert_eq!(fs::read_to_string(&wip).unwrap(), text);
        assert!(!external.join("index.json").exists());

        fs::write(&wip, text.replace("Easy", "Expert")).unwrap();
        assert_eq!(cache.find(&md5), None);
        cache.scan(std::slice::from_ref(&external));
        assert!(cache.find(&import::index_file(&wip, &external, "").unwrap().md5).is_some());
        fs::remove_file(&wip).unwrap();
        cache.scan(&[external, scratch.join("unavailable")]);
        let mut b = Builder::default();
        cache.append(&mut b);
        let page = b.finish().page(&SongQuery::default());
        assert_eq!(page["total"], 0);
        assert_eq!(page["errors"], json!(["external"]));
        fs::remove_dir_all(scratch).unwrap();
    }

    #[test]
    #[ignore = "needs a local lazer library with native mania charts"]
    fn local_lazer_catalog() {
        let Some(dir) = lazer::install::data_dir() else {
            eprintln!("no lazer data folder");
            return;
        };
        let start = std::time::Instant::now();
        let charts = lazer_charts(&dir).unwrap();
        let mut builder = Builder::default();
        add_lazer(&mut builder, &charts);
        let catalog = builder.finish();
        let query = SongQuery::default();
        let page = catalog.page(&query);
        let elapsed = start.elapsed();
        let (mut opened, mut audio, mut thumbs) = (0, 0, 0);
        for set in page["sets"].as_array().unwrap() {
            let folder = set["folder"].as_str().unwrap();
            let diffs = catalog.diffs(folder, &query);
            let Some(diff) = diffs["diffs"].as_array().unwrap().first() else { continue };
            let path = Path::new(diff["chart_path"].as_str().unwrap());
            let md5 = diff["md5"].as_str().unwrap();
            let files = crate::play_input::chart_files(path, md5).unwrap();
            assert!(matches!(files, SetFiles::Stored(_)));
            let text = fs::read_to_string(path).unwrap();
            let text = text.trim_start_matches('\u{feff}');
            assert_eq!(crate::osu::Beatmap::parse(text).unwrap().mode, 3);
            let resources = crate::beatmap_resources::collect(text, &files);
            audio += usize::from(resources.audio_path.is_some_and(|p| p.is_file()));
            thumbs += usize::from(catalog.thumbnail(folder).is_some());
            opened += 1;
            if opened == 3 {
                break;
            }
        }
        eprintln!(
            "{} lazer charts, {} sets in {elapsed:?}, {opened} opened, {audio} audio, {thumbs} thumbnails",
            charts.len(),
            page["total"]
        );
        assert!(opened > 0);
    }

    #[test]
    #[ignore = "needs local mania chart packs in testdata/songs"]
    fn local_song_folders() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("testdata/songs");
        let mut cache = External::default();
        let start = std::time::Instant::now();
        cache.scan(std::slice::from_ref(&root));
        let cold = start.elapsed();
        let start = std::time::Instant::now();
        cache.scan(&[root]);
        let warm = start.elapsed();
        let mut builder = Builder::default();
        cache.append(&mut builder);
        let catalog = builder.finish();
        let page = catalog.page(&SongQuery::default());
        assert_eq!(page["errors"], json!([]));
        let sets = page["sets"].as_array().unwrap();
        assert!(!sets.is_empty());
        let mut thumbs = 0;
        for set in sets {
            let folder = set["folder"].as_str().unwrap();
            let diffs = catalog.diffs(folder, &SongQuery::default());
            assert_eq!(diffs["diffs"].as_array().unwrap().len(), set["count"].as_u64().unwrap() as usize);
            if thumbs < 3 && catalog.thumbnail(folder).is_some() {
                thumbs += 1;
            }
        }
        eprintln!(
            "{} files, {} sets, {thumbs} thumbnails, cold {cold:?}, warm {warm:?}",
            cache.files.len(),
            page["total"]
        );
    }
}
