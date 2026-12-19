//! Import (spec §8.3 代录闭环): .osz chart packs and .osk skin packs are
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
const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024 * 1024;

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
}

#[derive(Debug, Serialize, Deserialize, Default)]
struct LibraryIndex(Vec<IndexEntry>);

fn sanitize_rel(name: &str) -> Option<PathBuf> {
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

fn md5_hex(bytes: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(bytes);
    let d = h.finalize();
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Minimal [General]/[Metadata]/[Difficulty] scan (lenient: junk charts
/// still import, they just carry no metadata) — a full Beatmap::parse is
/// NOT required for indexing and would make import brittle.
fn scan_osu_meta(text: &str) -> IndexEntry {
    let mut entry = IndexEntry {
        md5: String::new(),
        path: String::new(),
        folder: String::new(),
        title: String::new(),
        artist: String::new(),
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
            ("Metadata", "Version") => entry.version = value.to_string(),
            ("Difficulty", "CircleSize") => entry.keys = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    entry
}

/// Walk one ZIP archive, extracting every member into `dest`. Nested
/// .osz/.osk members up to `depth` recurse through `visit_nested`. Returns
/// (files written, bytes written, whether skin.ini exists, nested pack paths).
fn extract_zip<R: Read + std::io::Seek>(
    reader: R,
    dest: &Path,
    depth: usize,
) -> Result<(usize, u64, bool, Vec<(String, Vec<u8>)>), String> {
    let mut archive = zip::ZipArchive::new(reader).map_err(|e| format!("zip open: {e}"))?;
    let mut files = 0usize;
    let mut total: u64 = 0;
    let mut has_skin_ini = false;
    let mut nested = Vec::new();

    for i in 0..archive.len() {
        let mut member = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        if member.is_dir() {
            continue;
        }
        let Some(rel) = sanitize_rel(member.name()) else {
            continue; // skip hostile paths silently
        };
        // The header's declared size is untrusted: read through a take()
        // limit and judge by the ACTUAL byte count (a lying deflate member
        // must not inflate past the caps).
        if member.size() > MAX_FILE_BYTES {
            return Err("package too large".to_string());
        }
        let mut bytes = Vec::with_capacity(member.size().min(MAX_FILE_BYTES) as usize);
        member
            .take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("zip read: {e}"))?;
        if bytes.len() as u64 > MAX_FILE_BYTES || total + bytes.len() as u64 > MAX_TOTAL_BYTES {
            return Err("package too large".to_string());
        }
        total += bytes.len() as u64;

        let name_lower = rel.to_string_lossy().to_lowercase();
        if name_lower.ends_with(".osz") || name_lower.ends_with(".osk") {
            if depth < MAX_NEST_DEPTH {
                nested.push((name_lower, bytes));
            }
            continue;
        }
        if name_lower.ends_with("skin.ini") {
            has_skin_ini = true;
        }
        let out_path = dest.join(&rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
        }
        std::fs::write(&out_path, &bytes).map_err(|e| format!("write {}: {e}", rel.display()))?;
        files += 1;
    }
    Ok((files, total, has_skin_ini, nested))
}

/// Import a chart pack (.osz / .zip with .osu members) into the library:
/// extract to `<library_root>/<pack_name>/`, then (re)index every mania
/// .osu by its content MD5. Returns the report + the up-to-date index.
pub fn import_chart_pack(
    bytes: &[u8],
    library_root: &Path,
    pack_name: &str,
) -> Result<(ImportReport, Vec<IndexEntry>), String> {
    let pack_dir = sanitize_rel(pack_name)
        .map(|p| library_root.join(p))
        .ok_or_else(|| "bad pack name".to_string())?;
    let (_files, _total, _skin, nested) =
        extract_zip(std::io::Cursor::new(bytes), &pack_dir, 0)?;
    // Nested chart packs land as sibling packs (their own folder).
    for (name, inner) in nested {
        let stem = name.trim_end_matches(".osz").trim_end_matches(".zip").to_string();
        let _ = import_chart_pack(&inner, library_root, &stem)?;
    }

    // (Re)index every mania .osu under this pack folder. The read-modify-
    // write on index.json is serialized (Tauri commands run concurrently;
    // two overlapping imports would otherwise lose entries) — the lock is
    // scoped HERE, not around extraction, so nested packs recurse freely.
    let charts = update_index(library_root, pack_name)?;

    Ok((
        ImportReport { charts, skin: false, dest: pack_dir },
        read_index(library_root),
    ))
}

/// Serialize all index.json read-modify-write cycles; also used implicitly
/// by nested pack imports (each takes the lock for its own update).
static INDEX_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Rebuild one pack's slice of the library index: drop every entry under
/// `pack_name/` (RELATIVE path prefix — the index stores paths relative to
/// the library root), then re-index what is actually on disk.
fn update_index(library_root: &Path, pack_name: &str) -> Result<usize, String> {
    let _guard = INDEX_LOCK.lock().map_err(|e| format!("index lock: {e}"))?;
    let mut index = read_index(library_root);
    let pack_prefix = format!("{pack_name}/");
    index.retain(|e| !e.path.starts_with(&pack_prefix));
    let mut charts = 0usize;
    let pack_dir = sanitize_rel(pack_name)
        .map(|p| library_root.join(p))
        .ok_or_else(|| "bad pack name".to_string())?;
    for path in walk_osu(&pack_dir) {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let mut entry = scan_osu_meta(text);
        if entry.mode != 3 {
            continue; // only mania charts enter the library index
        }
        let Ok(file_bytes) = std::fs::read(&path) else { continue };
        entry.md5 = md5_hex(&file_bytes);
        entry.path = path
            .strip_prefix(library_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        entry.folder = pack_name.to_string();
        index.retain(|e| e.md5 != entry.md5); // re-import updates in place
        index.push(entry);
        charts += 1;
    }
    write_index(library_root, &index)?;
    Ok(charts)
}

/// Recursively list .osu files under `dir` (bounded by the walk itself —
/// extraction already sanitized every path).
fn walk_osu(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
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
    if files == 0 {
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
    let mut kind: Option<&'static str> = None;
    for i in 0..archive.len() {
        let member = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
        let name = member.name().replace('\\', "/").to_lowercase();
        let base = name.rsplit('/').next().unwrap_or(&name).to_string();
        if base == "skin.ini" || name.ends_with(".osk") {
            kind = Some("skin");
            break;
        }
        if name.ends_with(".osu") || name.ends_with(".osz") {
            kind = Some("chart");
            break;
        }
    }
    kind.ok_or_else(|| "cannot tell chart pack from skin pack — rename to .osz/.osk".to_string())
}

pub fn read_index(library_root: &Path) -> Vec<IndexEntry> {
    match std::fs::read(index_path(library_root)) {
        Ok(bytes) => serde_json::from_slice::<LibraryIndex>(&bytes).unwrap_or_default().0,
        Err(_) => Vec::new(),
    }
}

fn write_index(library_root: &Path, entries: &[IndexEntry]) -> Result<(), String> {
    std::fs::create_dir_all(library_root).map_err(|e| format!("mkdir library: {e}"))?;
    let json = serde_json::to_string_pretty(&LibraryIndex(entries.to_vec()))
        .map_err(|e| format!("index serialize: {e}"))?;
    // Atomic replace (temp + rename): a crash mid-write must not leave a
    // truncated index — read_index would silently swallow that into an
    // empty library.
    let tmp = library_root.join("index.json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("index write: {e}"))?;
    std::fs::rename(&tmp, index_path(library_root)).map_err(|e| format!("index rename: {e}"))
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
        assert_eq!(read_index(&root).len(), 2);
        // The pack on disk loses one chart and gains a renamed one; a
        // re-import must clear the ghost (the retain prefix, not just the
        // MD5 dedup, does that).
        let _ = std::fs::remove_file(root.join("pack").join("a.osu"));
        let osz = make_osz("c.osu", &SAMPLE_OSU.replace("4K Normal", "4K Another"));
        let _ = import_chart_pack(&osz, &root, "pack").unwrap();
        let index = read_index(&root);
        assert_eq!(index.len(), 2); // b.osu + c.osu — a.osu's ghost is gone
        assert!(index.iter().all(|e| !e.path.ends_with("a.osu")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
