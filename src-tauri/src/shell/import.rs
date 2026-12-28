//! Import: .osz chart packs and .osk skin packs are
//! plain ZIP archives. Chart packs extract into the app's OWN library
//! directory (never touching osu!'s Songs) and get MD5-indexed so .osr
//! pairing and the song-select library treat imported charts exactly like
//! Songs ones; skin packs extract into the osu! Skins directory so the
//! existing scanner lists them. .7z is explicitly unsupported (UI hint).
//!
//! Every extraction path is sanitized (no absolute/parent components) and
//! bounded (per-file + total byte caps) before it touches the filesystem.

use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Per-file extraction cap (256 MB) and total cap (2 GB) — zip-bomb guard.
const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub(crate) const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Maximum .osu metadata scan depth for nested packs (.zip containing
/// .osz files) — one level of nesting is the documented contract.
const MAX_NEST_DEPTH: usize = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexEntry {
    /// MD5 of the .osu FILE CONTENT (the beatmap MD5 stable pairs by).
    pub md5: String,
    /// Path relative to the library root, forward slashes.
    pub path: String,
    /// Set folder key (the pack's own folder inside the library).
    pub folder: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title_unicode: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub artist_unicode: String,
    #[serde(default)]
    pub creator: String,
    /// Relative paths written by the importer, stored once per set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    pub version: String,
    /// CircleSize rounded — the key count for mania.
    pub keys: i32,
    /// [General] Mode; only mania (3) charts get indexed.
    pub mode: u8,
}

#[derive(Debug, Default)]
pub struct ImportReport {
    /// Chart files (.osu) indexed by this import.
    pub charts: usize,
    /// Whether the destination holds a skin (skin.ini present).
    pub skin: bool,
    /// Final directory the pack landed in.
    pub dest: PathBuf,
    pub focus_md5: Option<String>,
    pub chart_path: Option<PathBuf>,
}

#[derive(Debug, Serialize, Deserialize, Default)]
struct LibraryIndex(Vec<IndexEntry>);

pub(crate) fn sanitize_rel(name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    if name.starts_with('/') || name.contains("../") || name.ends_with("/..") || name.contains('\0')
    {
        return None;
    }
    let mut out = PathBuf::new();
    for part in name.split('/') {
        match part {
            "" | "." => continue,
            // Reject drive prefixes and suffixes that Windows can normalize
            // to a different path before extraction.
            p if p.contains(':') || p.ends_with(['.', ' ']) => return None,
            ".." => return None,
            p => out.push(p),
        }
    }
    if out.as_os_str().is_empty() { None } else { Some(out) }
}

pub(crate) fn md5_hex(bytes: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(bytes);
    let d = h.finalize();
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Minimal [General]/[Metadata]/[Difficulty] scan (lenient: junk charts
/// still import, they just carry no metadata) — a full Beatmap::parse is
/// NOT required for indexing and would make import brittle.
pub(crate) fn scan_osu_meta(text: &str) -> IndexEntry {
    let mut entry = IndexEntry {
        md5: String::new(),
        path: String::new(),
        folder: String::new(),
        title: String::new(),
        artist: String::new(),
        artist_unicode: String::new(),
        title_unicode: String::new(),
        creator: String::new(),
        files: Vec::new(),
        version: String::new(),
        keys: 0,
        mode: 0,
    };
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].to_string();
            continue;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let key = key.trim();
        let value = value.trim();
        match (section.as_str(), key) {
            ("General", "Mode") => entry.mode = value.parse().unwrap_or(0),
            ("Metadata", "Title") => entry.title = value.to_string(),
            ("Metadata", "Artist") => entry.artist = value.to_string(),
            ("Metadata", "TitleUnicode") => entry.title_unicode = value.to_string(),
            ("Metadata", "ArtistUnicode") => entry.artist_unicode = value.to_string(),
            ("Metadata", "Creator") => entry.creator = value.to_string(),
            ("Metadata", "Version") => entry.version = value.to_string(),
            ("Difficulty", "CircleSize") => entry.keys = value.parse::<f32>().unwrap_or(0.0).round() as i32,
            _ => {}
        }
    }
    entry
}

pub(crate) fn index_file(path: &Path, root: &Path, folder: &str) -> Option<IndexEntry> {
    checked_entry(path, root, folder).ok().flatten()
}

/// Explicit package matching distinguishes an unreadable chart from a
/// readable difficulty belonging to a different ruleset.
pub(crate) fn checked_entry(path: &Path, root: &Path, folder: &str) -> Result<Option<IndexEntry>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("read chart: {e}"))?;
    let mut entry = scan_osu_meta(text.trim_start_matches('\u{feff}'));
    if entry.mode != 3 {
        return if text.contains("[General]") { Ok(None) } else { Err("invalid chart".into()) };
    }
    entry.md5 = md5_hex(text.as_bytes());
    entry.path = path.strip_prefix(root).map_err(|_| "invalid chart path")?.to_string_lossy().replace('\\', "/");
    entry.folder = folder.to_owned();
    Ok(Some(entry))
}

pub(crate) fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

// A custom library can already contain directories created outside the app.
fn check_destination(root: &Path, relative: &Path) -> Result<(), String> {
    let mut path = root.to_owned();
    for part in relative {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if is_link(&meta) => return Err("library: path".into()),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(format!("library: io: {e}")),
        }
    }
    Ok(())
}

/// Permanent imports group nested archives before publishing them.
fn extract_zip<R: Read + std::io::Seek>(
    reader: R,
    dest: &Path,
    depth: usize,
) -> Result<(Vec<PathBuf>, u64, bool, Vec<(String, Vec<u8>)>), String> {
    let archive = zip::ZipArchive::new(reader).map_err(|e| format!("zip open: {e}"))?;
    let mut nested = Vec::new();
    let mut remaining = MAX_TOTAL_BYTES;
    let (files, skin) = extract_into(archive, dest, &mut remaining, |name, bytes, _| {
        if depth < MAX_NEST_DEPTH {
            nested.push((name, bytes));
        }
        Ok(())
    })?;
    Ok((files, MAX_TOTAL_BYTES - remaining, skin, nested))
}

/// A temporary import consumes one nested package at a time and charges
/// its contents to the same extraction budget as the outer ZIP.
pub(crate) fn extract_into<R: Read + std::io::Seek>(
    mut archive: zip::ZipArchive<R>,
    dest: &Path,
    remaining: &mut u64,
    mut nested: impl FnMut(String, Vec<u8>, &mut u64) -> Result<(), String>,
) -> Result<(Vec<PathBuf>, bool), String> {
    let mut files = Vec::new();
    let mut has_skin_ini = false;

    for i in 0..archive.len() {
        let member = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        if member.is_dir() {
            continue;
        }
        let Some(rel) = sanitize_rel(member.name()) else {
            continue; // skip hostile paths silently
        };
        // The header's declared size is untrusted: read through a take()
        // limit and judge by the ACTUAL byte count (a lying deflate member
        // must not inflate past the caps).
        let limit = MAX_FILE_BYTES.min(*remaining);
        if member.size() > limit {
            return Err("package too large".to_string());
        }
        let mut bytes = Vec::with_capacity(member.size().min(MAX_FILE_BYTES) as usize);
        member
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("zip read: {e}"))?;
        if bytes.len() as u64 > limit {
            return Err("package too large".to_string());
        }
        *remaining -= bytes.len() as u64;

        let name_lower = rel.to_string_lossy().replace('\\', "/").to_lowercase();
        if name_lower.ends_with(".osz") || name_lower.ends_with(".osk") {
            nested(name_lower, bytes, remaining)?;
            continue;
        }
        if name_lower.ends_with("skin.ini") {
            has_skin_ini = true;
        }
        check_destination(dest, &rel)?;
        let out_path = dest.join(&rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
        }
        std::fs::write(&out_path, &bytes).map_err(|e| format!("write {}: {e}", rel.display()))?;
        files.push(rel);
    }
    Ok((files, has_skin_ini))
}

/// Import a chart pack (.osz / .zip with .osu members) into the library:
/// extract to `<library_root>/<pack_name>/`, then (re)index every mania
/// .osu by its content MD5. Returns the report + the up-to-date index.
pub fn import_chart_pack(
    bytes: &[u8],
    library_root: &Path,
    pack_name: &str,
) -> Result<(ImportReport, Vec<IndexEntry>), String> {
    static INDEX_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = INDEX_LOCK.lock().map_err(|e| format!("index lock: {e}"))?;
    let mut index = read_index(library_root)?;
    let mut imported = std::collections::HashSet::new();
    let mut packs = vec![(pack_name.to_string(), std::borrow::Cow::Borrowed(bytes))];
    let mut depth = 0;
    while !packs.is_empty() {
        let mut next = Vec::new();
        for (name, data) in packs {
            let relative = sanitize_rel(&name).ok_or("bad pack name")?;
            check_destination(library_root, &relative)?;
            let pack_dir = library_root.join(&relative);
            let (written, _, _, nested) = extract_zip(std::io::Cursor::new(data), &pack_dir, depth)?;
            for (member, inner) in nested {
                if let Some(stem) = member.strip_suffix(".osz") {
                    next.push((stem.to_owned(), std::borrow::Cow::Owned(inner)));
                }
            }
            update_pack(library_root, &name, &pack_dir, written, &mut index, &mut imported);
        }
        packs = next;
        depth += 1;
    }
    write_index(library_root, &index)?;
    // Only newly supplied difficulties count towards opening Auto. Reimporting
    // one chart can leave other, older difficulties in the same directory.
    let hits: Vec<_> = index.iter().filter(|e| imported.contains(&e.path)).collect();
    let report = ImportReport {
        charts: hits.len(),
        dest: library_root.join(pack_name),
        focus_md5: hits.first().map(|entry| entry.md5.clone()),
        chart_path: hits.first().map(|entry| library_root.join(&entry.path)),
        ..Default::default()
    };
    Ok((report, index))
}

fn update_pack(
    root: &Path,
    name: &str,
    dir: &Path,
    written: Vec<PathBuf>,
    index: &mut Vec<IndexEntry>,
    imported: &mut std::collections::HashSet<String>,
) {
    let mut files = std::collections::BTreeSet::new();
    index.retain(|entry| {
        if entry.folder.replace('\\', "/") != name {
            return true;
        }
        files.extend(entry.files.iter().map(|p| p.replace('\\', "/")));
        false
    });
    for path in written {
        let relative = format!("{name}/{}", path.to_string_lossy().replace('\\', "/"));
        if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("osu")) {
            imported.insert(relative.clone());
        }
        files.insert(relative);
    }
    for path in walk_osu(dir) {
        if let Some(entry) = index_file(&path, root, name) {
            index.retain(|e| e.md5 != entry.md5);
            index.push(entry);
        }
    }
    if let Some(entry) = index.iter_mut().find(|entry| entry.folder == name) {
        entry.files = files.into_iter().collect();
    }
}

/// Recursively list .osu files under `dir` (bounded by the walk itself —
/// extraction already sanitized every path).
fn walk_osu(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    for e in entries.flatten() {
        let p = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else { continue };
        if is_link(&meta) {
            continue;
        }
        if meta.is_dir() {
            out.extend(walk_osu(&p));
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("osu")) {
            out.push(p);
        }
    }
    out
}

/// The stable Skins folder a skin pack extracts into. Only skin packs need
/// the osu! folder; chart packs go to the app's own library.
pub fn stable_skins_root(osu_path: &str) -> Result<PathBuf, String> {
    if osu_path.is_empty() {
        return Err("osu! installation not found — set it in settings first".to_string());
    }
    Ok(Path::new(osu_path).join("Skins"))
}

/// Import a skin pack (.osk) into `<skins_root>/<skin name>` — the name
/// comes from skin.ini [General] Name when present, else the pack stem.
pub fn import_skin_pack(
    bytes: &[u8],
    skins_root: &Path,
    pack_name: &str,
) -> Result<ImportReport, String> {
    static STAGE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static PUBLISH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    use std::io::ErrorKind;

    std::fs::create_dir_all(skins_root).map_err(|e| format!("skin directory: {e}"))?;
    let root = skins_root.canonicalize().map_err(|e| format!("skin directory: {e}"))?;
    // Keep staging on the destination volume and outside the skin list.
    let stage = loop {
        let id = STAGE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = root.parent().unwrap_or(&root)
            .join(format!(".osr-skin-import-{}-{id}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => break path,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("skin staging directory: {e}")),
        }
    };
    let result = (|| {
        let mut skins = Vec::new();
        stage_skin_pack(bytes, &stage, pack_name, 0, &mut skins)?;
        let Some((first, _)) = skins.first() else {
            return Err("empty skin package".to_string());
        };
        let _guard = PUBLISH_LOCK.lock().map_err(|e| format!("skin import lock: {e}"))?;
        for (name, _) in &skins {
            match std::fs::symlink_metadata(root.join(name)) {
                Ok(_) => return Err(format!("skin already exists: {}", name.display())),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(format!("skin destination: {e}")),
            }
        }
        for (index, (name, _)) in skins.iter().enumerate() {
            if let Err(e) = std::fs::rename(stage.join(name), root.join(name)) {
                for (published, _) in skins[..index].iter().rev() {
                    if let Err(rollback) = std::fs::rename(root.join(published), stage.join(published)) {
                        return Err(format!("skin install: {e}; skin rollback: {rollback}"));
                    }
                }
                return Err(format!("skin install: {e}"));
            }
        }
        Ok(ImportReport {
            charts: 0,
            skin: skins.iter().any(|(_, has_ini)| *has_ini),
            dest: skins_root.join(first),
            ..Default::default()
        })
    })();
    let _ = std::fs::remove_dir_all(&stage);
    result
}

fn stage_skin_pack(
    bytes: &[u8],
    stage: &Path,
    pack_name: &str,
    depth: usize,
    skins: &mut Vec<(PathBuf, bool)>,
) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("zip open: {e}"))?;
    let mut skin_name = String::new();
    for i in 0..archive.len() {
        let member = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        if member.name().eq_ignore_ascii_case("skin.ini") {
            if member.size() > MAX_FILE_BYTES {
                return Err("package too large".to_string());
            }
            let mut text = String::new();
            if member.take(MAX_FILE_BYTES + 1).read_to_string(&mut text).is_ok() {
                for line in text.lines() {
                    let line = line.trim();
                    if let Some(rest) = line.strip_prefix("Name:") {
                        skin_name = rest.trim().to_string();
                        break;
                    }
                }
            }
            break;
        }
    }
    drop(archive);
    if skin_name.is_empty() {
        skin_name = pack_name.to_string();
    }
    let name = sanitize_rel(&skin_name)
        .filter(|p| p.components().count() == 1)
        .ok_or_else(|| "bad skin name".to_string())?;
    let dest = stage.join(&name);
    std::fs::create_dir(&dest).map_err(|e| format!("skin staging directory: {e}"))?;
    let (files, _, has_skin_ini, nested) = extract_zip(std::io::Cursor::new(bytes), &dest, depth)?;
    if files.is_empty() {
        std::fs::remove_dir(&dest).map_err(|e| format!("skin staging directory: {e}"))?;
    } else {
        skins.push((name, has_skin_ini));
    }
    for (name, inner) in nested {
        if let Some(stem) = name.rsplit('/').next().and_then(|name| name.strip_suffix(".osk")) {
            stage_skin_pack(&inner, stage, stem, depth + 1, skins)?;
        }
    }
    Ok(())
}

fn index_path(library_root: &Path) -> PathBuf {
    library_root.join("index.json")
}

/// Route a .zip by its members: a root-level skin.ini or any .osk member →
/// skin pack; any .osu/.osz member → chart pack. Extension-based routing
/// (.osz/.osk) happens before this sniff.
pub fn sniff_zip_kind(bytes: &[u8]) -> Result<&'static str, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("zip open: {e}"))?;
    archive_kind(&mut archive, false)
}

pub(crate) fn archive_kind<R: Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    reject_mixed: bool,
) -> Result<&'static str, String> {
    let mut kind: Option<&'static str> = None;
    for i in 0..archive.len() {
        let member = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        let name = member.name().replace('\\', "/").to_lowercase();
        let base = name.rsplit('/').next().unwrap_or(&name);
        let found = if base == "skin.ini" || name.ends_with(".osk") {
            "skin"
        } else if name.ends_with(".osu") || name.ends_with(".osz") {
            "chart"
        } else {
            continue;
        };
        if !reject_mixed {
            return Ok(found);
        }
        if kind.is_some_and(|prior| prior != found) {
            return Err("mixed chart and skin package".into());
        }
        kind = Some(found);
    }
    kind.ok_or_else(|| "cannot tell chart pack from skin pack — rename to .osz/.osk".to_string())
}

fn read_index(library_root: &Path) -> Result<Vec<IndexEntry>, String> {
    match std::fs::read(index_path(library_root)) {
        Ok(bytes) => serde_json::from_slice::<LibraryIndex>(&bytes)
            .map(|index| index.0)
            .map_err(|_| "library: index".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("library: io: {e}")),
    }
}

pub(crate) fn write_index(library_root: &Path, entries: &[IndexEntry]) -> Result<(), String> {
    use std::io::Write;
    std::fs::create_dir_all(library_root).map_err(|e| format!("mkdir library: {e}"))?;
    let json = serde_json::to_string_pretty(&LibraryIndex(entries.to_vec()))
        .map_err(|e| format!("index serialize: {e}"))?;
    // Keep the previous index intact if writing the replacement fails.
    let tmp = library_root.join(format!("index-{}.json.tmp", std::process::id()));
    let mut out = std::fs::File::create_new(&tmp).map_err(|e| format!("index create: {e}"))?;
    let written = out.write_all(json.as_bytes()).and_then(|_| out.sync_all());
    drop(out);
    let result = written.and_then(|_| std::fs::rename(&tmp, index_path(library_root)));
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result.map_err(|e| format!("index write: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const SAMPLE_OSU: &str = "osu file format v14\n\n[General]\nMode: 3\n\n[Metadata]\nTitle:Test Map\nArtist:Test Artist\nVersion:4K Normal\n\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nHPDrain:8\n\n[HitObjects]\n64,192,100,1,0\n";

    /// In-memory .osz-like zip (deflate) with one mania chart.
    fn make_osz(name: &str, text: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file(name, opts).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
        zip.finish().unwrap();
        buf
    }

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("osr-import-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn imports_osz_and_indexes_mania_md5() {
        let root = temp_root("chart");
        let osz = make_osz("Test.osu", SAMPLE_OSU);
        let (report, index) = import_chart_pack(&osz, &root, "pack-a").unwrap();
        assert!(!report.skin);
        assert_eq!(report.charts, 1);
        assert_eq!(index.len(), 1);
        let e = &index[0];
        assert_eq!(e.mode, 3);
        assert_eq!(e.keys, 4);
        assert_eq!(e.title, "Test Map");
        assert_eq!(e.folder, "pack-a");
        // The index MD5 must equal the .osu FILE CONTENT's MD5 (the pairing
        // key), not the zip's own hash.
        assert_eq!(e.md5, md5_hex(SAMPLE_OSU.as_bytes()));
        assert!(root.join("pack-a").join("Test.osu").exists());
        // Re-import updates in place instead of duplicating.
        let (_, index2) = import_chart_pack(&osz, &root, "pack-a").unwrap();
        assert_eq!(index2.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nested_import_reports_only_incoming_mania_difficulties_for_navigation() {
        let root = temp_root("navigate");
        let chart = SAMPLE_OSU.replace("Title:Test Map", "Title:Test Map\nCreator:Mapper\nTitleUnicode:测试");
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("group/pack.osz", opts).unwrap();
        zip.write_all(&make_osz("old.osu", &chart)).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        let (report, index) = import_chart_pack(&archive, &root, "bundle").unwrap();
        assert_eq!(report.charts, 1);
        assert_eq!(report.chart_path.unwrap(), root.join("group/pack/old.osu"));
        assert_eq!(report.focus_md5.as_ref(), Some(&index[0].md5));
        assert_eq!(index[0].creator, "Mapper");
        assert_eq!(index[0].title_unicode, "测试");
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for name in ["easy", "hard", "standard"] {
            zip.start_file(format!("{name}.osu"), opts).unwrap();
            let mut text = chart.replace("Normal", name);
            if name == "standard" {
                text = text.replace("Mode: 3", "Mode: 0");
            }
            zip.write_all(text.as_bytes()).unwrap();
        }
        let (report, index) = import_chart_pack(&zip.finish().unwrap().into_inner(), &root, "group/pack").unwrap();
        assert_eq!(report.charts, 2);
        assert_eq!(index.len(), 3);
        assert!(index.iter().any(|e| Some(&e.md5) == report.focus_md5.as_ref() && e.version != "4K Normal"));
        assert_eq!(index.iter().map(|e| e.files.len()).sum::<usize>(), 4);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_skin_packs_need_the_osu_folder() {
        // Chart packs import into the app library with no osu! folder at all.
        let root = temp_root("no-osu-chart");
        let (report, index) = import_chart_pack(&make_osz("Test.osu", SAMPLE_OSU), &root, "pack").unwrap();
        assert_eq!((report.charts, index.len()), (1, 1));
        let _ = std::fs::remove_dir_all(&root);
        // Skin packs are refused without one, with the wording the UI translates.
        assert!(stable_skins_root("").unwrap_err().starts_with("osu! installation not found"));
        assert_eq!(stable_skins_root("X:\\osu!").unwrap(), Path::new("X:\\osu!").join("Skins"));
    }

    #[test]
    fn non_mania_charts_are_not_indexed() {
        let root = temp_root("std");
        let std_chart = SAMPLE_OSU.replace("Mode: 3", "Mode: 0");
        let osz = make_osz("std.osu", &std_chart);
        let (_, index) = import_chart_pack(&osz, &root, "pack-std").unwrap();
        assert!(index.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn osk_extracts_under_skin_name() {
        let skins_root = temp_root("skins");
        let osk = make_osz("skin.ini", "[General]\nName:My Skin\n");
        let report = import_skin_pack(&osk, &skins_root, "fallback").unwrap();
        assert!(report.skin);
        assert!(skins_root.join("My Skin").join("skin.ini").exists());
        let _ = std::fs::remove_dir_all(&skins_root);
    }

    #[test]
    fn skin_import_rejects_same_name_without_overwriting() {
        let root = temp_root("skin-conflict");
        let existing = b"[General]\nName:My Skin\nAuthor:Existing\n";
        let ini = root.join("My Skin").join("skin.ini");
        std::fs::create_dir_all(ini.parent().unwrap()).unwrap();
        std::fs::write(&ini, existing).unwrap();
        let osk = make_osz("skin.ini", "[General]\nName:My Skin\nAuthor:Other\n");
        let result = import_skin_pack(&osk, &root, "fallback");
        assert!(result.unwrap_err().contains("skin already exists"));
        assert_eq!(std::fs::read(&ini).unwrap(), existing.as_slice());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn malformed_nested_skin_leaves_no_partial_install() {
        let root = temp_root("skin-nested-failure");
        let mut bytes = Vec::new();
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("skin.ini", opts).unwrap();
        writer.write_all(b"[General]\nName:Outer Skin\n").unwrap();
        writer.start_file("broken.osk", opts).unwrap();
        writer.write_all(b"invalid zip").unwrap();
        writer.finish().unwrap();

        assert!(import_skin_pack(&bytes, &root, "fallback").is_err());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hostile_member_paths_are_skipped() {
        let root = temp_root("hostile");
        let mut buf = Vec::new();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("../evil.osu", opts).unwrap();
        zip.write_all(SAMPLE_OSU.as_bytes()).unwrap();
        zip.finish().unwrap();
        let (report, _) = import_chart_pack(&buf, &root, "pack").unwrap();
        assert_eq!(report.charts, 0); // skipped, not written outside the pack dir
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn drive_prefix_members_are_rejected() {
        // `C:/x` style members: PathBuf::push with a drive prefix REPLACES
        // the base — the sanitizer must reject them outright.
        for name in ["C:/evil.osu", "C:evil.osu", "sub/C:evil.osu"] {
            assert!(sanitize_rel(name).is_none(), "{name} must not sanitize");
        }
        let root = temp_root("drive");
        let osz = make_osz("C:evil.osu", SAMPLE_OSU);
        let (_, index) = import_chart_pack(&osz, &root, "pack").unwrap();
        assert!(index.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reimport_replaces_the_packs_index_slice() {
        let root = temp_root("reimport");
        // First import: two charts under "pack".
        let two = format!("{SAMPLE_OSU}256,192,200,1,0\n");
        let _ = import_chart_pack(&make_osz("a.osu", SAMPLE_OSU), &root, "pack").unwrap();
        let _ = import_chart_pack(&make_osz("b.osu", &two), &root, "pack").unwrap();
        assert_eq!(read_index(&root).unwrap().len(), 2);
        // The pack on disk loses one chart and gains a renamed one; a
        // re-import must clear the ghost (the retain prefix, not just the
        // MD5 dedup, does that).
        let _ = std::fs::remove_file(root.join("pack").join("a.osu"));
        let osz = make_osz("c.osu", &SAMPLE_OSU.replace("4K Normal", "4K Another"));
        let _ = import_chart_pack(&osz, &root, "pack").unwrap();
        let index = read_index(&root).unwrap();
        assert_eq!(index.len(), 2); // b.osu + c.osu — a.osu's ghost is gone
        assert!(index.iter().all(|e| !e.path.ends_with("a.osu")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
