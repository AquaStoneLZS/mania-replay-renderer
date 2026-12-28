//! Staging and conflict resolution for the renderer's traditional skins.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

use super::{MAX_NEST_DEPTH, MAX_TOTAL_BYTES, StagedSkin, is_link, sanitize_rel, visit_zip};

pub(super) fn check_root(root: &Path, owned: bool) -> Result<(), String> {
    if !root.is_absolute()
        || root.parent().is_none()
        || root
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err("bad skin directory".into());
    }
    for dir in root.ancestors() {
        match fs::symlink_metadata(dir) {
            Ok(meta) if meta.is_dir() && !is_link(&meta) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            _ => return Err("bad skin directory".into()),
        }
        if owned
            && ["osu!.exe", "osu!.db", "client.realm"]
                .iter()
                .any(|file| dir.join(file).exists())
        {
            return Err("bad skin directory".into());
        }
    }
    Ok(())
}

fn folder_name(name: &str) -> Option<PathBuf> {
    let name = name.trim();
    let device = name.split('.').next()?.trim_end().to_ascii_uppercase();
    if name.contains(['/', '\\', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || name.encode_utf16().count() > 245
        || matches!(device.as_str(), "CON" | "NUL" | "AUX" | "PRN")
        || ["COM", "LPT"].iter().any(|&p| {
            device.strip_prefix(p).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
    {
        return None;
    }
    sanitize_rel(name)
}

fn ini_name(bytes: &[u8]) -> Option<PathBuf> {
    let sections = crate::ini_reader::parse_ini(std::str::from_utf8(bytes).ok()?);
    let general = sections
        .iter()
        .find(|s| s.section.eq_ignore_ascii_case("General"))?;
    let (_, value) = general
        .keys
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("Name"))?;
    folder_name(value)
}

pub(super) fn read_packs(
    paths: &[PathBuf],
    stage: Option<&Path>,
) -> Result<Vec<StagedSkin>, String> {
    if paths.is_empty() {
        return Err("empty skin package".into());
    }
    let mut skins = Vec::new();
    for path in paths {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("bad skin name")?;
        let file = fs::File::open(path).map_err(|e| format!("cannot read package: {e}"))?;
        let mut budget = MAX_TOTAL_BYTES;
        read_pack(file, stage, name, 0, &mut skins, &mut budget)?;
    }
    Ok(skins)
}

pub(super) fn read_pack(
    reader: impl io::Read + io::Seek,
    stage: Option<&Path>,
    pack_name: &str,
    depth: usize,
    skins: &mut Vec<StagedSkin>,
    budget: &mut u64,
) -> Result<(), String> {
    let archive = zip::ZipArchive::new(reader).map_err(|e| format!("zip open: {e}"))?;
    // A nested collection may contain several skins with the same Name.
    // Allocate slots independently of their eventual destination names.
    let slot = skins.len();
    let dir = stage.map(|root| root.join(format!("{depth}-{slot}")));
    let mut chart = false;
    let mut names = BTreeMap::new();
    let (files, _) = visit_zip(
        archive,
        dir.as_deref(),
        budget,
        |path, bytes| {
            names.insert(path.to_owned(), ini_name(bytes));
        },
        |member, bytes, remaining| {
            if Path::new(&member)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("osz"))
            {
                chart = true;
            } else if depth < MAX_NEST_DEPTH {
                let stem = Path::new(&member)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .ok_or("bad skin name")?;
                read_pack(
                    io::Cursor::new(bytes),
                    stage,
                    stem,
                    depth + 1,
                    skins,
                    remaining,
                )?;
            }
            Ok(())
        },
    )?;
    if chart
        || files
            .iter()
            .any(|p| p.extension().is_some_and(|s| s.eq_ignore_ascii_case("osu")))
    {
        return Err("not a skin package".into());
    }
    if let Some(skin) = identify(&files, &names, dir, pack_name)? {
        skins.insert(slot, skin);
    } else if skins.len() == slot {
        return Err("empty skin package".into());
    }
    Ok(())
}

fn identify(
    files: &[PathBuf],
    names: &BTreeMap<PathBuf, Option<PathBuf>>,
    dir: Option<PathBuf>,
    pack_name: &str,
) -> Result<Option<StagedSkin>, String> {
    let Some(first) = files.first() else {
        return Ok(None);
    };
    // An .osk may wrap its skin in a single folder. Keep all paths below it.
    let mut prefix = first.parent().unwrap_or(Path::new(""));
    while !files.iter().all(|p| p.starts_with(prefix)) {
        prefix = prefix.parent().unwrap_or(Path::new(""));
    }
    let mut root_files = files.iter().filter(|p| p.parent() == Some(prefix));
    let ini = root_files.clone().find_map(|p| names.get(p));
    // A skin can intentionally supply just a few images or sound effects.
    if ini.is_none()
        && !root_files.any(|p| {
            p.extension().is_some_and(|ext| {
                ["png", "jpg", "jpeg", "ogg", "mp3", "wav"]
                    .iter()
                    .any(|s| ext.eq_ignore_ascii_case(s))
            })
        })
    {
        return Ok(None);
    }
    let name = ini
        .cloned()
        .flatten()
        .or_else(|| folder_name(pack_name))
        .ok_or("bad skin name")?;
    let source = match dir {
        Some(root) if !prefix.as_os_str().is_empty() => root.join(prefix),
        other => other.unwrap_or_default(),
    };
    Ok(Some(StagedSkin {
        source,
        name,
        has_ini: ini.is_some(),
    }))
}

// Compare installed contents, including subfolders and sidecars. A symlink
// or an unreadable file can't establish equivalence and is never followed.
fn manifest(root: &Path) -> io::Result<BTreeMap<PathBuf, [u8; 32]>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(rel) = pending.pop() {
        let path = if rel.as_os_str().is_empty() {
            root.to_owned()
        } else {
            root.join(&rel)
        };
        let meta = fs::symlink_metadata(&path)?;
        if is_link(&meta) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if meta.is_dir() {
            for item in fs::read_dir(path)? {
                pending.push(rel.join(item?.file_name()));
            }
        } else if meta.is_file()
            && !rel.as_os_str().is_empty()
            && meta.len() <= super::MAX_FILE_BYTES
        {
            let mut hash = Sha256::new();
            io::copy(&mut fs::File::open(path)?, &mut hash)?;
            files.insert(rel, hash.finalize().into());
        } else {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(files)
}

pub(super) fn destination(root: &Path, skin: &StagedSkin) -> Result<(PathBuf, bool), String> {
    let io_err = |e| format!("skin destination: {e}");
    let base = skin.name.to_string_lossy().to_lowercase();
    let prefix = format!("{base} (");
    let mut occupied = BTreeMap::new();
    for entry in fs::read_dir(root).map_err(io_err)? {
        let actual = entry.map_err(io_err)?.file_name();
        let name = actual.to_string_lossy().to_lowercase();
        let index = if name == base {
            0
        } else {
            let Some(n) = name
                .strip_prefix(&prefix)
                .and_then(|s| s.strip_suffix(')'))
                .filter(|s| !s.starts_with(['0', '+']))
                .and_then(|n| n.parse::<usize>().ok())
            else {
                continue;
            };
            n
        };
        occupied.insert(index, PathBuf::from(actual));
    }
    if !occupied.is_empty() {
        let incoming = manifest(&skin.source).map_err(io_err)?;
        for name in occupied.values() {
            if manifest(&root.join(name)).is_ok_and(|files| files == incoming) {
                return Ok((name.clone(), true));
            }
        }
    }
    if !occupied.contains_key(&0) {
        return Ok((skin.name.clone(), false));
    }
    let index = (1..=occupied.len())
        .find(|i| !occupied.contains_key(i))
        .unwrap();
    Ok((
        PathBuf::from(format!("{} ({index})", skin.name.display())),
        false,
    ))
}

#[cfg(test)]
mod tests;
