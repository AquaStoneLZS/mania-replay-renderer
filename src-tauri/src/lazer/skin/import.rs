//! Skin import as lazer's `SkinImporter` performs it, into this app's own
//! lazer-mode skin store; lazer's data folder is never written.
//!
//! Rules: lazer `osu.Game/Skinning/SkinImporter.cs` (naming, `skininfo.json`,
//! the `skin.ini` rewrite), `osu.Game/Database/RealmArchiveModelImporter.cs`
//! (shortened names, hash, reuse), `osu.Game/IO/Archives/ZipArchiveReader.cs`
//! (entry names without the UTF-8 flag are Shift-JIS, 200 MB entry cap),
//! osu-framework `IResourceStore.cs` (`ExcludeSystemFileNames`).
//!
//! Store layout mirrors lazer's: file bodies by SHA-256 under
//! `files/<h0>/<h0h1>/<hash>`, one `skins/<id>.json` per skin.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    encoder,
    info::{LazerSkin, SkinKind},
    source::SkinSource,
};
use crate::lazer::library::store_path;

/// `ZipArchiveReader.MaximumEntrySize`.
const MAX_ENTRY: u64 = 200 * 1024 * 1024;
const SYSTEM_FILES: [&str; 3] = ["__MACOSX", ".DS_Store", "Thumbs.db"];
const HASHABLE: [&str; 2] = [".ini", ".json"];
const UNKNOWN_CREATOR: &str = "Unknown";

/// `ArchiveReader.Filenames` with `ExcludeSystemFileNames`.
fn is_system_file(name: &str) -> bool {
    let lower = name.to_lowercase();
    SYSTEM_FILES.iter().any(|s| lower.contains(&s.to_lowercase()))
}

/// The files of an `.osk` (or any zip), in entry order.
pub fn zip_entries(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("not a zip archive: {e}"))?;
    let mut out = Vec::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        if file.is_dir() {
            continue;
        }
        // The zip crate decodes flagged names as UTF-8 and the rest as
        // CP437; lazer reads unflagged names as Shift-JIS.
        let raw = file.name_raw().to_vec();
        let flagged = raw.is_ascii() || std::str::from_utf8(&raw).is_ok_and(|s| s == file.name());
        let name = if flagged {
            file.name().to_string()
        } else {
            encoding_rs::SHIFT_JIS.decode_without_bom_handling(&raw).0.into_owned()
        };
        if is_system_file(&name) {
            continue;
        }
        if file.size() > MAX_ENTRY {
            return Err(format!("{name} is larger than 200 MB"));
        }
        let mut data = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut data).map_err(|e| format!("{name}: {e}"))?;
        out.push((name, data));
    }
    Ok(out)
}

/// The files of a folder (lazer `DirectoryArchiveReader`, which lazer
/// uses to import stable skins), relative to it.
pub fn folder_entries(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(d) = pending.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let rel = path.strip_prefix(dir).map_err(|e| e.to_string())?.to_string_lossy().into_owned();
            if is_system_file(&rel) {
                continue;
            }
            out.push((rel, std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?));
        }
    }
    Ok(out)
}

/// `getShortenedFilenames`: drop a common folder prefix, standardise the
/// separators, refuse case-insensitive duplicates and path traversal.
fn shorten(entries: Vec<(String, Vec<u8>)>) -> Result<Vec<(String, Vec<u8>)>, String> {
    let entries: Vec<_> = entries.into_iter().filter(|(n, _)| !is_system_file(n)).collect();
    let mut prefix: &str = entries.first().map_or("", |(n, _)| n.as_str());
    for (name, _) in &entries {
        while !name.starts_with(prefix) {
            let mut chars = prefix.chars();
            chars.next_back();
            prefix = chars.as_str();
        }
    }
    let prefix = if prefix.ends_with(['/', '\\']) { prefix.len() } else { 0 };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (name, data) in &entries {
        let short = name[prefix..].replace('\\', "/");
        if !seen.insert(short.to_lowercase()) {
            return Err(format!("Multiple files with the name \"{short}\" (ignoring case) are present."));
        }
        // `FilesystemSanityCheckHelpers.IncursPathTraversalRisk`.
        let rooted = short.starts_with('/') || short.as_bytes().get(1) == Some(&b':');
        if short.contains("../") || short.contains("..\\") || rooted {
            return Err(format!("Filename \"{name}\" is not allowed."));
        }
        out.push((short, data.clone()));
    }
    Ok(out)
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// `ComputeHash`: SHA-256 over the `.ini` and `.json` files by name; empty
/// when there are none. Names are ordered ignoring case (lazer orders by
/// the culture's comparer); the hash is only compared within this store.
fn compute_hash(files: &[(String, Vec<u8>)]) -> String {
    let mut hashable: Vec<&(String, Vec<u8>)> = files
        .iter()
        .filter(|(n, _)| HASHABLE.iter().any(|ext| n.to_lowercase().ends_with(ext)))
        .collect();
    if hashable.is_empty() {
        return String::new();
    }
    hashable.sort_by_key(|(n, _)| (n.to_lowercase(), n.clone()));
    let mut h = Sha256::new();
    for (_, data) in hashable {
        h.update(data);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// One stored skin (`skins/<id>.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredSkin {
    pub id: String,
    pub name: String,
    pub creator: String,
    pub instantiation_info: String,
    pub hash: String,
    /// File name → SHA-256 of its body.
    pub files: Vec<(String, String)>,
}

impl StoredSkin {
    pub fn kind(&self) -> SkinKind {
        SkinKind::from_instantiation_info(&self.instantiation_info)
    }

    /// As a lazer skin entry, files resolved in `store`.
    pub fn to_lazer(&self, store: &Path) -> LazerSkin {
        LazerSkin {
            id: self.id.clone(),
            name: self.name.clone(),
            creator: self.creator.clone(),
            kind: self.kind(),
            protected: false,
            files: self.files.iter().filter_map(|(n, h)| Some((n.clone(), store_path(store, h)?))).collect(),
        }
    }
}

pub struct Imported {
    pub skin: StoredSkin,
    /// An identical earlier import was kept instead.
    pub reused: bool,
}

/// `GetValidFilename`: drop the characters lazer treats as invalid.
fn valid_filename(name: &str) -> String {
    name.chars().filter(|&c| !matches!(c, '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/') && (c as u32) >= 32).collect()
}

fn skininfo_instantiation(files: &[(String, Vec<u8>)]) -> String {
    let Some((_, bytes)) = files.iter().find(|(n, _)| n.eq_ignore_ascii_case("skininfo.json")) else {
        return String::new();
    };
    // `JsonConvert.DeserializeObject<SkinInfo>`: only InstantiationInfo is
    // taken; a failed read leaves it empty.
    let text = String::from_utf8_lossy(bytes);
    let Ok(serde_json::Value::Object(obj)) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')) else {
        return String::new();
    };
    obj.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("InstantiationInfo"))
        .and_then(|(_, v)| v.as_str())
        .unwrap_or_default()
        .to_string()
}

/// The canonical `InstantiationInfo` lazer rewrites after instantiating.
fn canonical_instantiation(kind: SkinKind) -> &'static str {
    match kind {
        SkinKind::Argon => "osu.Game.Skinning.ArgonSkin, osu.Game",
        SkinKind::ArgonPro => "osu.Game.Skinning.ArgonProSkin, osu.Game",
        SkinKind::Triangles => "osu.Game.Skinning.TrianglesSkin, osu.Game",
        SkinKind::Classic => "osu.Game.Skinning.DefaultLegacySkin, osu.Game",
        SkinKind::Retro => "osu.Game.Skinning.RetroSkin, osu.Game",
        SkinKind::Legacy => "osu.Game.Skinning.LegacySkin, osu.Game",
    }
}

/// A skin over in-memory files, as lazer instantiates one mid-import.
fn instance(kind: SkinKind, files: &[(String, Vec<u8>)], scratch: &Path) -> Result<SkinSource, String> {
    // SkinSource reads from disk; only skin.ini matters for metadata.
    let mut on_disk = Vec::new();
    if let Some((name, bytes)) = files.iter().find(|(n, _)| n.eq_ignore_ascii_case("skin.ini")) {
        let path = scratch.join("skin.ini");
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        on_disk.push((name.clone(), path));
    }
    Ok(SkinSource::skin(kind, on_disk, None))
}

/// Import one archive (`archive_name` as lazer names it: the `.osk` file
/// name, or the folder name) into `store`.
pub fn import(archive_name: &str, entries: Vec<(String, Vec<u8>)>, store: &Path) -> Result<Imported, String> {
    let mut files = shorten(entries)?;
    let scratch = store.join("tmp").join(unique_id());
    std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
    let result = populate(archive_name, &mut files, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let (name, creator, kind) = result?;

    let file_hashes: Vec<(String, String)> = files.iter().map(|(n, d)| (n.clone(), sha256(d))).collect();
    let hash = compute_hash(&files);
    // `CheckForExisting` + `CanReuseExisting`: same hash, same file bodies
    // and names → keep the old one; same hash otherwise → replace it.
    if !hash.is_empty() {
        for existing in list(store) {
            if existing.hash != hash {
                continue;
            }
            let sorted = |v: &[(String, String)], pick: fn(&(String, String)) -> String| {
                let mut out: Vec<String> = v.iter().map(pick).collect();
                out.sort();
                out
            };
            let ids = |v: &[(String, String)]| sorted(v, |f| f.1.clone());
            let names = |v: &[(String, String)]| sorted(v, |f| f.0.clone());
            if ids(&existing.files) == ids(&file_hashes) && names(&existing.files) == names(&file_hashes) {
                return Ok(Imported { skin: existing, reused: true });
            }
            let _ = std::fs::remove_file(meta_path(store, &existing.id));
        }
    }
    for ((_, data), (_, h)) in files.iter().zip(&file_hashes) {
        let path = store_path(store, h).ok_or("bad hash")?;
        if !path.is_file() {
            std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
            std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    let skin = StoredSkin {
        id: unique_id(),
        name,
        creator,
        instantiation_info: canonical_instantiation(kind).to_string(),
        hash,
        files: file_hashes,
    };
    let meta = meta_path(store, &skin.id);
    std::fs::create_dir_all(meta.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&meta, serde_json::to_vec_pretty(&skin).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(Imported { skin, reused: false })
}

/// `Populate` and `checkSkinIniMetadata`: the skin class, the name and
/// creator, and the rewritten `skin.ini` when the name changed.
fn populate(archive_name: &str, files: &mut Vec<(String, Vec<u8>)>, scratch: &Path) -> Result<(String, String, SkinKind), String> {
    let kind = SkinKind::from_instantiation_info(&skininfo_instantiation(files));
    let skin = instance(kind, files, scratch)?;
    let (ini_name, ini_creator) = (skin.config.name.clone(), skin.config.creator.clone());
    let archive = replace_ignore_case(archive_name, ".osk", "");
    let mut name = if ini_name.is_empty() { archive.clone() } else { ini_name.clone() };
    let creator = if ini_creator.is_empty() { UNKNOWN_CREATOR.to_string() } else { ini_creator };
    let display = format!("{name} ({creator})").trim().to_string();
    if archive != name && archive != valid_filename(&display) {
        name = format!("{name} [{archive}]");
    }
    if ini_name != name {
        // `UpdateSkinIniMetadata`: a fresh instance's configuration with the
        // new metadata, written with a UTF-8 BOM over the old file.
        let mut config = skin.config.clone();
        config.name = name.clone();
        config.creator = creator.clone();
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(encoder::encode(&config, kind.is_legacy()).as_bytes());
        match files.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case("skin.ini")) {
            Some(file) => file.1 = bytes,
            None => files.push(("skin.ini".into(), bytes)),
        }
    }
    Ok((name, creator, kind))
}

/// `string.Replace(old, new, StringComparison.OrdinalIgnoreCase)`.
fn replace_ignore_case(s: &str, old: &str, new: &str) -> String {
    let lower = s.to_lowercase();
    if lower.len() != s.len() {
        return s.replace(old, new);
    }
    let mut out = String::new();
    let mut i = 0;
    while let Some(at) = lower[i..].find(old) {
        out.push_str(&s[i..i + at]);
        out.push_str(new);
        i += at + old.len();
    }
    out.push_str(&s[i..]);
    out
}

fn meta_path(store: &Path, id: &str) -> PathBuf {
    store.join("skins").join(format!("{id}.json"))
}

fn unique_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{nanos:x}-{:x}-{:x}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Every stored skin, by name as lazer sorts user skins.
pub fn list(store: &Path) -> Vec<StoredSkin> {
    let Ok(dir) = std::fs::read_dir(store.join("skins")) else { return Vec::new() };
    let mut out: Vec<StoredSkin> = dir
        .flatten()
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .collect();
    out.sort_by_cached_key(|s| super::info::ordinal_ignore_case(&s.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lazer-import-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn entries(list: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
        list.iter().map(|(n, d)| (n.to_string(), d.as_bytes().to_vec())).collect()
    }

    #[test]
    fn names_follow_skin_importer() {
        let s = store("names");
        let ini = "[General]\nName: Cool\nAuthor: Me\n[Mania]\nKeys: 4\nHitPosition: 400\n";
        let a = import("Cool.osk", entries(&[("Cool/skin.ini", ini), ("Cool/mania-key1.png", "k")]), &s).unwrap();
        assert_eq!((a.skin.name.as_str(), a.skin.creator.as_str()), ("Cool", "Me"));
        assert_eq!(a.skin.files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["skin.ini", "mania-key1.png"]);
        let b = import("Other.OSK", entries(&[("skin.ini", ini)]), &s).unwrap();
        assert_eq!(b.skin.name, "Cool [Other]");
        // The rewritten skin.ini carries the new name and keeps the mania section.
        let lazer = b.skin.to_lazer(&s);
        let ini_path = &lazer.files.iter().find(|f| f.0 == "skin.ini").unwrap().1;
        let text = std::fs::read(ini_path).unwrap();
        assert!(text.starts_with(&[0xEF, 0xBB, 0xBF]));
        let text = String::from_utf8_lossy(&text[3..]).into_owned();
        assert!(text.starts_with("[General]\r\nName: Cool [Other]\r\nAuthor: Me\r\nVersion: 1.0\r\n"));
        assert!(text.contains("[Mania]\r\nKeys: 4\r\nJudgementLine: 1\r\nHitPosition: 400\r\n"));
        // No skin.ini: lazer writes one, which then gives the skin a hash.
        let c = import("Plain.osk", entries(&[("mania-key1.png", "k")]), &s).unwrap();
        assert_eq!((c.skin.name.as_str(), c.skin.creator.as_str()), ("Plain", "Unknown"));
        assert!(c.skin.files.iter().any(|f| f.0 == "skin.ini") && !c.skin.hash.is_empty());
        // Exported by lazer: "Name (Creator)" as the file name keeps the plain name.
        let d = import("Cool (Me).osk", entries(&[("skin.ini", "[General]\nName: Cool\nAuthor: Me\n")]), &s).unwrap();
        assert_eq!(d.skin.name, "Cool");
        let _ = std::fs::remove_dir_all(s);
    }

    #[test]
    fn identical_imports_are_reused() {
        let s = store("reuse");
        let files = entries(&[("skin.ini", "[General]\nName: X\n"), ("a.png", "1")]);
        let first = import("X.osk", files.clone(), &s).unwrap();
        let again = import("X.osk", files, &s).unwrap();
        assert!(again.reused);
        assert_eq!(again.skin.id, first.skin.id);
        // Same ini (same hash), different images: the old one is replaced.
        let changed = import("X.osk", entries(&[("skin.ini", "[General]\nName: X\n"), ("a.png", "2")]), &s).unwrap();
        assert!(!changed.reused);
        assert_eq!(list(&s).len(), 1);
        let _ = std::fs::remove_dir_all(s);
    }

    #[test]
    fn archives_are_checked_like_lazer() {
        let s = store("bad");
        assert!(import("a.osk", entries(&[("A.png", "1"), ("a.PNG", "2")]), &s).is_err());
        assert!(import("a.osk", entries(&[("x/../../evil.png", "1")]), &s).is_err());
        let kept = import("a.osk", entries(&[("__MACOSX/._a.png", "1"), ("b.png", "2")]), &s).unwrap();
        assert!(kept.skin.files.iter().all(|f| !f.0.contains("__MACOSX")));
        assert_eq!(replace_ignore_case("A.OSK.osk", ".osk", ""), "A");
        let _ = std::fs::remove_dir_all(s);
    }

    #[test]
    fn skininfo_picks_the_class() {
        let s = store("class");
        let info = r#"{"Name":"n","InstantiationInfo":"osu.Game.Skinning.ArgonSkin, osu.Game"}"#;
        let a = import("A.osk", entries(&[("skininfo.json", info)]), &s).unwrap();
        assert_eq!(a.skin.kind(), SkinKind::Argon);
        assert_eq!(a.skin.instantiation_info, "osu.Game.Skinning.ArgonSkin, osu.Game");
        let _ = std::fs::remove_dir_all(s);
    }
}
