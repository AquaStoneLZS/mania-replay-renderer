//! App-owned library locations. Chart imports and location changes share the
//! same lock, including the configuration commit and post-commit cleanup.

use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

use md5::{Digest, Md5};
use serde_json::{Value, json};
use sha2::Sha256;
use tauri::{AppHandle, Manager};

use crate::{
    shell::{
        config_store,
        import::{IndexEntry, is_link},
    },
    wrap_err, wrap_ok,
};

pub(crate) static WRITE_LOCK: Mutex<()> = Mutex::new(());

const PATH: &str = "library: path";
const OVERLAP: &str = "library: overlap";
const INDEX: &str = "library: index";
const NOT_EMPTY: &str = "library: not-empty";
const INDEX_FILE: &str = "index.json";

fn io_err(e: impl std::fmt::Display) -> String {
    format!("library: io: {e}")
}

struct Locations {
    default: PathBuf,
    root: PathBuf,
    external: Vec<PathBuf>,
}

impl Locations {
    fn load(app: &AppHandle) -> Result<Self, String> {
        let config = config_store::load_checked(app).map_err(io_err)?;
        let default = app.path().app_local_data_dir().map_err(io_err)?.join("library");
        let root = config.library_path.map(PathBuf::from).unwrap_or_else(|| default.clone());
        Ok(Self { default, root, external: config.library_external.into_iter().map(PathBuf::from).collect() })
    }

    fn info(&self, measure: bool, pending: bool) -> Result<Value, String> {
        // Do not walk every pack just to open settings. An offline drive
        // must still let its owner choose another location.
        let index = read_index(&self.root, self.root == self.default);
        let bytes = if measure {
            let inventory = inventory(&self.root, index.as_ref().map_err(Clone::clone)?, false)?;
            Some(inventory.bytes)
        } else {
            None
        };
        Ok(json!({
            "root": self.root,
            "external": self.external,
            "charts": index.as_ref().map_or(0, Vec::len),
            "available": index.is_ok(),
            "bytes": bytes,
            "cleanupPending": pending,
        }))
    }

    fn change(
        mut self,
        path: PathBuf,
        action: &str,
        save: impl FnOnce(&Self) -> Result<(), String>,
    ) -> Result<Value, String> {
        if action == "remove" {
            // A disconnected removable drive can still be forgotten.
            self.external.retain(|p| p != &path);
            save(&self)?;
            return self.info(false, false);
        }
        check_directory(&path, false, action == "add")?;
        if action == "existing" {
            // A previous active library may already be a read-only source.
            self.external.retain(|p| !same(p, &path));
        }
        let cache = self.default.with_file_name("cache").join("beatmaps");
        if overlaps(&path, &cache)
            || overlaps(&path, &self.default.with_file_name("skins"))
            || std::iter::once(&self.root).chain(&self.external).any(|p| overlaps(&path, p))
        {
            return Err(OVERLAP.into());
        }
        if action == "add" {
            self.external.push(path);
            save(&self)?;
            return self.info(false, false);
        }
        let old = std::mem::replace(&mut self.root, path);
        match action {
            "existing" => {
                let index = read_index(&self.root, false)?;
                inventory(&self.root, &index, true)?;
                save(&self)?;
                self.info(false, false)
            }
            "new" | "migrate" => {
                if fs::read_dir(&self.root).map_err(io_err)?.next().is_some() {
                    return Err(NOT_EMPTY.into());
                }
                let mut plan = Inventory::default();
                if action == "migrate" {
                    let index = read_index(&old, old == self.default)?;
                    plan = inventory(&old, &index, true)?;
                } else if old != self.default || old.join(INDEX_FILE).is_file() {
                    // A disconnected custom drive may come back later.
                    self.external.push(old.clone());
                }
                let pending = transfer(&plan, &old, &self.root, || save(&self))?;
                self.info(false, pending)
            }
            _ => Err(PATH.into()),
        }
    }
}

pub(crate) fn roots(app: &AppHandle) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let cfg = Locations::load(app)?;
    Ok((cfg.root, cfg.external))
}

/// Call under WRITE_LOCK before extracting a chart pack.
pub(crate) fn import_root(app: &AppHandle) -> Result<PathBuf, String> {
    let cfg = Locations::load(app)?;
    read_index(&cfg.root, cfg.root == cfg.default)?;
    Ok(cfg.root)
}

#[tauri::command]
pub(crate) async fn library_info(app: AppHandle, measure: Option<bool>) -> Value {
    super::run_blocking(move || {
        let result = Locations::load(&app).and_then(|cfg| cfg.info(measure.unwrap_or(false), false));
        result.map(wrap_ok).unwrap_or_else(|e| wrap_err(&e))
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_change(app: AppHandle, path: String, action: String) -> Value {
    super::run_blocking(move || {
        let Ok(_lock) = WRITE_LOCK.lock() else { return wrap_err("library: io") };
        let result = Locations::load(&app).and_then(|cfg| {
            cfg.change(PathBuf::from(path), &action, |next| {
                let custom = (next.root != next.default).then_some(next.root.as_path());
                config_store::save_library(&app, custom, &next.external).map_err(io_err)
            })
        });
        result.map(wrap_ok).unwrap_or_else(|e| wrap_err(&e))
    })
    .await
}

fn same(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

pub(super) fn overlaps(a: &Path, b: &Path) -> bool {
    let check = |a: &Path, b: &Path| a.ancestors().any(|p| same(p, b)) || b.ancestors().any(|p| same(p, a));
    check(a, b)
        || match (a.canonicalize(), b.canonicalize()) {
            (Ok(a), Ok(b)) => check(&a, &b),
            _ => false,
        }
}

// Reject redirected parents as well as the chosen directory itself. A
// writable library must never end up inside a client's data directory.
pub(super) fn check_directory(path: &Path, allow_missing: bool, read_only: bool) -> Result<(), String> {
    if !path.is_absolute() || path.parent().is_none() || path.components().any(|c| c == Component::ParentDir)
    {
        return Err(PATH.into());
    }
    for dir in path.ancestors() {
        let meta = match fs::symlink_metadata(dir) {
            Err(e) if allow_missing && e.kind() == io::ErrorKind::NotFound => continue,
            other => other.map_err(|_| PATH.to_owned())?,
        };
        if !meta.is_dir()
            || is_link(&meta)
            || (!read_only
                && ["osu!.exe", "osu!.db", "client.realm"].iter().any(|name| dir.join(name).exists()))
        {
            return Err(PATH.into());
        }
    }
    Ok(())
}

fn relative(path: &str) -> Result<PathBuf, String> {
    let normalized = path.replace('\\', "/");
    if normalized.split('/').any(|p| p.is_empty() || p.contains(':') || p.ends_with(['.', ' '])) {
        return Err(INDEX.into());
    }
    Ok(PathBuf::from(normalized))
}

pub(super) fn read_index(root: &Path, allow_missing: bool) -> Result<Vec<IndexEntry>, String> {
    check_directory(root, allow_missing, false)?;
    let path = root.join(INDEX_FILE);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !is_link(&meta) => {}
        Err(e) if allow_missing && e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        _ => return Err(INDEX.into()),
    }
    let index: Vec<IndexEntry> =
        serde_json::from_slice(&fs::read(path).map_err(io_err)?).map_err(|_| INDEX.to_owned())?;
    for entry in &index {
        let folder = relative(&entry.folder)?;
        let path = relative(&entry.path)?;
        if entry.mode != 3
            || !path.starts_with(&folder)
            || path == folder
            || !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("osu"))
            || entry.md5.len() != 32
            || !entry.md5.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(INDEX.into());
        }
        for name in &entry.files {
            let file = relative(name)?;
            if !file.starts_with(&folder) || file == folder {
                return Err(INDEX.into());
            }
        }
    }
    Ok(index)
}

#[derive(Default)]
struct Inventory {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
    managed: HashSet<PathBuf>,
    bytes: u64,
}

/// Restrict the walk to indexed packs. Old indexes only establish ownership
/// of the charts themselves. Copy associated resources, but keep unlisted
/// originals on disk and flag them for the owner.
fn inventory(root: &Path, index: &[IndexEntry], verify: bool) -> Result<Inventory, String> {
    let mut plan = Inventory::default();
    let mut dirs = HashSet::new();
    let mut packs = HashSet::new();
    for entry in index {
        let folder = relative(&entry.folder)?;
        for dir in folder.ancestors().filter(|p| !p.as_os_str().is_empty()) {
            dirs.insert(dir.to_owned());
        }
        packs.insert(folder);
        plan.managed.insert(relative(&entry.path)?);
        for file in &entry.files {
            plan.managed.insert(relative(file)?);
        }
    }
    plan.dirs = dirs.into_iter().collect();
    plan.dirs.sort();
    for dir in &plan.dirs {
        let meta = fs::symlink_metadata(root.join(dir)).map_err(|_| INDEX.to_owned())?;
        if !meta.is_dir() || is_link(&meta) {
            return Err(PATH.into());
        }
    }
    let mut pending: Vec<_> = packs.iter().cloned().collect();
    while let Some(dir) = pending.pop() {
        for item in fs::read_dir(root.join(&dir)).map_err(io_err)? {
            let item = item.map_err(io_err)?;
            let rel = dir.join(item.file_name());
            let meta = item.metadata().map_err(io_err)?;
            if is_link(&meta) {
                return Err(PATH.into());
            }
            if meta.is_dir() {
                if packs.insert(rel.clone()) {
                    plan.dirs.push(rel.clone());
                    pending.push(rel);
                }
            } else if meta.is_file() {
                plan.bytes += meta.len();
                plan.files.push(rel);
            } else {
                return Err(PATH.into());
            }
        }
    }
    plan.dirs.sort();
    plan.dirs.dedup();
    if verify {
        let files: HashSet<_> = plan.files.iter().collect();
        for entry in index {
            let path = relative(&entry.path)?;
            if !files.contains(&path) {
                return Err(INDEX.into());
            }
            let raw = fs::read(root.join(path)).map_err(io_err)?;
            let md5: String = Md5::digest(raw).iter().map(|b| format!("{b:02x}")).collect();
            if !md5.eq_ignore_ascii_case(&entry.md5) {
                return Err(INDEX.into());
            }
        }
    }
    // The index is the last file published to the new location.
    if root.join(INDEX_FILE).try_exists().map_err(io_err)? {
        plan.files.push(INDEX_FILE.into());
        plan.managed.insert(INDEX_FILE.into());
    }
    Ok(plan)
}

fn digest(path: &Path) -> io::Result<[u8; 32]> {
    use sha2::Digest;
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hash.finalize().into())
}

/// Compare every file, including sidecars. Two equal .osu files can use
/// different recordings or backgrounds. Old libraries may lack a manifest.
fn identical_pack(
    root: &Path,
    old: &IndexEntry,
    source: &Path,
    files: &[PathBuf],
) -> bool {
    let Ok(plan) = inventory(root, std::slice::from_ref(old), true) else { return false };
    let Ok(folder) = relative(&old.folder) else { return false };
    let existing = plan.files.iter().filter_map(|p| p.strip_prefix(&folder).ok()).collect::<HashSet<_>>();
    existing.len() == files.len() && files.iter().all(|rel| {
        existing.contains(rel.as_path())
            && digest(&source.join(rel)).is_ok_and(|hash| digest(&root.join(&folder).join(rel)).ok() == Some(hash))
    })
}

/// Called under WRITE_LOCK. Only the files recorded during extraction may
/// enter the permanent library. The temporary copy remains in use by jobs.
pub(super) fn save_snapshot(
    root: &Path,
    source: &Path,
    name: &str,
    charts: &[IndexEntry],
    files: &[PathBuf],
) -> Result<bool, String> {
    use crate::shell::import::{sanitize_rel, write_index};
    let mut index = read_index(root, true)?;
    check_directory(source, false, false)?;
    if files.is_empty() || charts.is_empty() || overlaps(root, source) {
        return Err(PATH.into());
    }
    let mut dirs = HashSet::new();
    for file in files {
        dirs.extend(file.ancestors().skip(1).filter(|p| !p.as_os_str().is_empty()).map(Path::to_owned));
    }
    let mut plan = Inventory { dirs: dirs.into_iter().collect(), files: files.to_vec(), ..Default::default() };
    plan.dirs.sort();
    for rel in plan.dirs.iter().chain(files) {
        if is_link(&fs::symlink_metadata(source.join(rel)).map_err(io_err)?) {
            return Err(PATH.into());
        }
    }
    for old in index.iter().filter(|e| e.md5.eq_ignore_ascii_case(&charts[0].md5)) {
        let all_indexed = charts.iter().all(|chart| index.iter().any(|entry| {
            entry.folder == old.folder && entry.md5.eq_ignore_ascii_case(&chart.md5)
        }));
        if all_indexed && identical_pack(root, old, source, files) {
            return Ok(true);
        }
    }
    let name = sanitize_rel(name).filter(|p| p.components().count() == 1).ok_or(PATH)?;
    fs::create_dir_all(root).map_err(io_err)?;
    // A missing indexed folder still belongs to its original package.
    let reserved = index.iter()
        .filter_map(|e| e.folder.split(['/', '\\']).next())
        .map(str::to_lowercase)
        .collect::<HashSet<_>>();
    for suffix in 0..10_000 {
        let folder = if suffix == 0 {
            name.to_string_lossy().into_owned()
        } else {
            format!("{} ({suffix})", name.display())
        };
        if folder.eq_ignore_ascii_case(INDEX_FILE) || reserved.contains(&folder.to_lowercase()) {
            continue;
        }
        let dest = root.join(&folder);
        match fs::create_dir(&dest) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(e)),
            Ok(()) => {}
        }
        let result = copy_new(&plan, source, &dest, || {
            let mut incoming = charts.to_vec();
            for chart in &mut incoming {
                chart.folder = folder.clone();
                chart.path = format!("{folder}/{}", chart.path);
            }
            incoming[0].files = files.iter()
                .map(|rel| format!("{folder}/{}", rel.to_string_lossy().replace('\\', "/")))
                .collect();
            inventory(root, &incoming, true)?;
            // Keep the old copies indexed for migration and recovery.
            incoming.append(&mut index);
            write_index(root, &incoming).map_err(io_err)
        });
        if result.is_err() {
            let _ = fs::remove_dir(dest);
        }
        return result.map(|_| false);
    }
    Err(NOT_EMPTY.into())
}

/// Never overwrite the destination or recursively delete a user directory.
/// Track exactly which paths we created so even a failed config write can
/// be rolled back without touching pre-existing or concurrently added files.
fn copy_new(
    plan: &Inventory,
    old: &Path,
    new: &Path,
    commit: impl FnOnce() -> Result<(), String>,
) -> Result<Vec<[u8; 32]>, String> {
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let mut verified = Vec::new();
    let result = (|| {
        for dir in &plan.dirs {
            let target = new.join(dir);
            fs::create_dir(&target).map_err(io_err)?;
            dirs.push(target);
        }
        for rel in &plan.files {
            let source = old.join(rel);
            let target = new.join(rel);
            let mut output = File::create_new(&target).map_err(io_err)?;
            files.push(target.clone());
            io::copy(&mut File::open(&source).map_err(io_err)?, &mut output).map_err(io_err)?;
            output.sync_all().map_err(io_err)?;
            let hash = digest(&target).map_err(io_err)?;
            if digest(&source).map_err(io_err)? != hash {
                return Err(io_err("copy mismatch"));
            }
            verified.push(hash);
        }
        if plan.files.is_empty() {
            let target = new.join(INDEX_FILE);
            let mut output = File::create_new(&target).map_err(io_err)?;
            files.push(target);
            output.write_all(b"[]").map_err(io_err)?;
            output.sync_all().map_err(io_err)?;
        }
        commit()
    })();
    if let Err(e) = result {
        for path in files.iter().rev() {
            let _ = fs::remove_file(path);
        }
        for dir in dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        return Err(e);
    }

    Ok(verified)
}

fn transfer(
    plan: &Inventory,
    old: &Path,
    new: &Path,
    commit: impl FnOnce() -> Result<(), String>,
) -> Result<bool, String> {
    let verified = copy_new(plan, old, new, commit)?;
    // Once committed the new library is authoritative. A changed file or
    // cleanup failure must not roll back the config or damage the new copy.
    let mut pending = false;
    let mut emptied = HashSet::new();
    for (rel, hash) in plan.files.iter().zip(verified) {
        let source = old.join(rel);
        if !plan.managed.contains(rel)
            || digest(&source).ok() != Some(hash)
            || digest(&new.join(rel)).ok() != Some(hash)
            || fs::remove_file(&source).is_err()
        {
            pending = true;
        } else {
            emptied.extend(rel.ancestors().skip(1));
        }
    }
    for dir in plan.dirs.iter().rev() {
        if !emptied.contains(dir.as_path()) || fs::remove_dir(old.join(dir)).is_err() {
            pending = true;
        }
    }
    Ok(pending)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::import::import_chart_pack;

    fn isolated(test: impl FnOnce(Locations, PathBuf)) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("testdata");
        fs::create_dir_all(&base).unwrap();
        let temp = base.join(format!("storage-{}-{id}", std::process::id()));
        fs::create_dir(&temp).unwrap();
        let root = temp.join("old");
        let new = temp.join("new");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&new).unwrap();
        test(Locations { default: root.clone(), root, external: Vec::new() }, new);
        fs::remove_dir_all(temp).unwrap();
    }

    fn pack(root: &Path, name: &str, fixture: usize) -> Vec<u8> {
        let mut charts: Vec<_> = fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "osu"))
            .collect();
        charts.sort();
        let bytes = fs::read(&charts[fixture]).unwrap();
        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("map.osu", opts).unwrap();
        zip.write_all(&bytes).unwrap();
        zip.start_file("sub/resource", opts).unwrap();
        zip.write_all(b"asset").unwrap();
        let data = zip.finish().unwrap().into_inner();
        let (report, _) = import_chart_pack(&data, root, name).unwrap();
        assert_eq!(report.charts, 1);
        bytes
    }

    #[test]
    fn migrate_verifies_nested_packs_before_switching_and_only_removes_owned_files() {
        isolated(|cfg, new| {
            let old = cfg.root.clone();
            let outer = pack(&old, "pack", 0);
            let inner = pack(&old, "pack/sub/nested", 1);
            fs::write(old.join("unrelated"), b"mine").unwrap();
            let info = cfg.info(true, false).unwrap();
            assert_eq!(info["bytes"], outer.len() + inner.len() + 10);
            let result = cfg
                .change(new.clone(), "migrate", |next| {
                    assert_eq!(next.root, new);
                    assert_eq!(fs::read(new.join("pack/map.osu")).unwrap(), outer);
                    assert_eq!(fs::read(new.join("pack/sub/nested/map.osu")).unwrap(), inner);
                    assert_eq!(fs::read(new.join("pack/sub/resource")).unwrap(), b"asset");
                    assert!(old.join(INDEX_FILE).is_file());
                    assert_eq!(read_index(&new, false).unwrap().len(), 2);
                    Ok(())
                })
                .unwrap();
            assert_eq!(result["cleanupPending"], false);
            assert!(!old.join("pack").exists());
            assert!(!old.join(INDEX_FILE).exists());
            assert!(old.join("unrelated").exists());
            assert!(!new.join("unrelated").exists());
        });
    }

    #[test]
    fn legacy_index_preserves_unlisted_assets_and_signals_manual_cleanup() {
        isolated(|cfg, new| {
            let old = cfg.root.clone();
            pack(&old, "pack", 0);
            let mut index = read_index(&old, false).unwrap();
            index[0].files.clear();
            fs::write(old.join(INDEX_FILE), serde_json::to_vec(&index).unwrap()).unwrap();
            let info = cfg.change(new.clone(), "migrate", |_| Ok(())).unwrap();
            assert_eq!(info["cleanupPending"], true);
            for root in [&old, &new] {
                assert_eq!(fs::read(root.join("pack/sub/resource")).unwrap(), b"asset");
            }
        });
    }

    #[test]
    fn cleanup_keeps_files_edited_during_the_switch() {
        isolated(|cfg, new| {
            let old = cfg.root.clone();
            pack(&old, "pack", 0);
            fs::create_dir(old.join("pack/empty")).unwrap();
            let info = cfg
                .change(new.clone(), "migrate", |_| {
                    fs::write(old.join("pack/sub/resource"), b"changed").unwrap();
                    Ok(())
                })
                .unwrap();
            assert_eq!(info["cleanupPending"], true);
            assert_eq!(fs::read(old.join("pack/sub/resource")).unwrap(), b"changed");
            assert_eq!(fs::read(new.join("pack/sub/resource")).unwrap(), b"asset");
            assert!(old.join("pack/empty").is_dir());
        });
    }

    #[test]
    fn config_failure_rolls_back_new_files_and_leaves_source_intact() {
        isolated(|cfg, new| {
            let old = cfg.root.clone();
            let bytes = pack(&old, "pack", 0);
            let err = cfg
                .change(new.clone(), "migrate", |_| {
                    fs::write(new.join("another-file"), b"mine").unwrap();
                    Err("write failed".into())
                })
                .unwrap_err();
            assert_eq!(err, "write failed");
            assert_eq!(fs::read(old.join("pack/map.osu")).unwrap(), bytes);
            assert!(old.join(INDEX_FILE).exists());
            assert!(!new.join(INDEX_FILE).exists());
            assert!(!new.join("pack").exists());
            assert!(new.join("another-file").is_file());
        });
    }

    #[test]
    fn switch_preserves_old_library_as_read_only_and_allows_reopening_it() {
        isolated(|cfg, new| {
            let old = cfg.root.clone();
            pack(&old, "pack", 0);
            let info = cfg.change(new.clone(), "new", |_| Ok(())).unwrap();
            assert_eq!(info["external"], json!([old]));
            assert!(read_index(&new, false).unwrap().is_empty());
            let next = Locations { default: old.clone(), root: new, external: vec![old.clone()] };
            let restored = next.change(old.clone(), "existing", |_| Ok(())).unwrap();
            assert_eq!(restored["root"], json!(old));
            assert_eq!(restored["charts"], 1);
            assert_eq!(restored["external"], json!([]));
        });
    }

    #[test]
    fn stable_wip_subfolder_can_only_be_added_read_only() {
        isolated(|cfg, new| {
            fs::write(new.join("osu!.db"), b"").unwrap();
            let wip = new.join("Songs").join("WIP");
            fs::create_dir_all(&wip).unwrap();
            assert!(check_directory(&wip, false, false).is_err());
            let info = cfg.change(wip.clone(), "add", |_| Ok(())).unwrap();
            assert_eq!(info["external"], json!([wip]));
            assert!(fs::read_dir(wip).unwrap().next().is_none());
        });
    }

    #[test]
    fn can_detach_an_offline_read_only_directory() {
        isolated(|cfg, new| {
            let old = cfg.root.clone();
            let added = cfg.change(new.clone(), "add", |_| Ok(())).unwrap();
            assert_eq!(added["external"], json!([new]));
            fs::remove_dir(&new).unwrap();
            let next = Locations { default: old.clone(), root: old, external: vec![new.clone()] };
            let removed = next.change(new, "remove", |_| Ok(())).unwrap();
            assert_eq!(removed["external"], json!([]));
        });
    }

    #[test]
    fn rejects_nonempty_nested_game_and_malformed_libraries_without_committing() {
        let reject = |cfg: Locations, path, action| {
            cfg.change(path, action, |_| panic!("unexpected save")).unwrap_err()
        };
        isolated(|cfg, new| {
            fs::write(new.join("notes.txt"), b"mine").unwrap();
            assert_eq!(reject(cfg, new, "migrate"), NOT_EMPTY);
        });
        isolated(|cfg, _| {
            let nested = cfg.root.join("nested");
            fs::create_dir(&nested).unwrap();
            assert_eq!(reject(cfg, nested, "new"), OVERLAP);
        });
        isolated(|cfg, new| {
            fs::write(new.join("client.realm"), b"").unwrap();
            assert_eq!(reject(cfg, new, "new"), PATH);
        });
        isolated(|cfg, new| {
            pack(&new, "pack", 0);
            fs::write(new.join("pack/map.osu"), b"changed").unwrap();
            assert_eq!(reject(cfg, new, "existing"), INDEX);
        });
        isolated(|cfg, new| {
            pack(&new, "pack", 0);
            let mut index = read_index(&new, false).unwrap();
            index[0].files.push("pack/../../other".into());
            fs::write(new.join(INDEX_FILE), serde_json::to_vec(&index).unwrap()).unwrap();
            assert_eq!(reject(cfg, new, "existing"), INDEX);
        });
    }
}
