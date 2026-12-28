//! One private extraction per replay. The registry owns the preview's
//! reference; deferred loads, saves and queued exports pin the same files.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

use super::storage;
use crate::{
    shell::import::{self, IndexEntry},
    wrap_err, wrap_ok,
};

const MARKER: &str = ".owner";
const SIGNATURE: &[u8] = b"mania-replay-renderer temporary beatmap v1";
const EXPIRED: &str = "temporary beatmap unavailable";

#[derive(Default)]
pub(crate) struct Temporary(Mutex<Registry>);

#[derive(Default)]
struct Registry {
    closed: bool,
    packs: HashMap<String, Arc<Pack>>,
}

impl Registry {
    fn get(&self, id: &str, path: Option<&Path>) -> Result<Arc<Pack>, String> {
        self.packs
            .get(id)
            .filter(|p| path.is_none_or(|path| path == p.chart_path))
            .cloned()
            .ok_or_else(|| EXPIRED.into())
    }
}

pub(crate) struct Pack {
    workspace: Workspace,
    chart_path: PathBuf,
    source: PathBuf,
    name: String,
    charts: Vec<IndexEntry>,
    files: Vec<PathBuf>,
}

struct Workspace {
    dir: PathBuf,
    lock: Option<File>,
}

fn cache_root(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("cache")
        .join("beatmaps"))
}

fn checked_cache(app: &AppHandle) -> Result<PathBuf, String> {
    let cache = cache_root(app)?;
    storage::check_directory(&cache, true, false)?;
    let (root, external) = storage::roots(app)?;
    if std::iter::once(root)
        .chain(external)
        .any(|dir| storage::overlaps(&dir, &cache))
    {
        return Err("library: overlap".into());
    }
    Ok(cache)
}

impl Workspace {
    fn create(root: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(root)?;
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = root.join(format!("pack-{}-{time}-{id}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut workspace = Self { dir, lock: None };
        let mut file = File::create_new(workspace.dir.join(MARKER))?;
        file.lock()?;
        file.write_all(SIGNATURE)?;
        workspace.lock = Some(file);
        Ok(workspace)
    }

    // Only a signed, unlocked directory can be left over from another run.
    fn abandoned(dir: PathBuf) -> Option<Self> {
        let mut parts = dir.file_name()?.to_str()?.strip_prefix("pack-")?.split('-');
        for _ in 0..3 {
            let part = parts.next()?;
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
        }
        if parts.next().is_some() {
            return None;
        }
        storage::check_directory(&dir, false, false).ok()?;
        let marker = dir.join(MARKER);
        let meta = fs::symlink_metadata(&marker).ok()?;
        if import::is_link(&meta) || !meta.is_file() || meta.len() != SIGNATURE.len() as u64 {
            return None;
        }
        let mut file = File::options().read(true).write(true).open(marker).ok()?;
        file.try_lock().ok()?;
        let mut buf = [0; SIGNATURE.len()];
        file.read_exact(&mut buf).ok()?;
        (buf == SIGNATURE).then(|| Self {
            dir,
            lock: Some(file),
        })
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if self.lock.is_none() {
            let _ = fs::remove_dir(&self.dir);
            return;
        }
        let data = self.dir.join("data");
        if storage::check_directory(&data, true, false).is_err() {
            return;
        }
        if let Err(e) = fs::remove_dir_all(data) {
            if e.kind() != io::ErrorKind::NotFound {
                return;
            }
        }
        drop(self.lock.take());
        let _ = fs::remove_file(self.dir.join(MARKER));
        let _ = fs::remove_dir(&self.dir);
    }
}

pub(crate) fn init(app: &AppHandle) {
    // A crashed export can leave thousands of files. Workspace locks also
    // protect any new preview opened while this background sweep is running.
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Ok(root) = checked_cache(&app) else {
            return;
        };
        let Ok(entries) = fs::read_dir(root) else {
            return;
        };
        for item in entries.flatten() {
            drop(Workspace::abandoned(item.path()));
        }
    });
}

pub(crate) fn clear(app: &AppHandle) {
    let state = app.state::<Temporary>();
    let Ok(mut registry) = state.0.lock() else {
        return;
    };
    registry.closed = true;
    let packs = std::mem::take(&mut registry.packs);
    drop(registry);
    drop(packs);
}

fn unpack(cache: &Path, path: &Path, md5: &str) -> Result<Option<Pack>, String> {
    let file = File::open(path).map_err(|e| format!("zip open: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("zip open: {e}"))?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if !ext.eq_ignore_ascii_case("osz")
        && (!ext.eq_ignore_ascii_case("zip")
            || import::archive_kind(&mut archive, true)? != "chart")
    {
        return Err("not a beatmap package".into());
    }
    let workspace = Workspace::create(cache).map_err(|e| format!("temporary beatmap: {e}"))?;
    let data = workspace.dir.join("data");
    let mut remaining = import::MAX_TOTAL_BYTES;
    let outer = data.join("0");
    let mut candidates = Vec::new();
    let (files, _) =
        import::extract_into(archive, &outer, &mut remaining, |name, bytes, budget| {
            if !name.ends_with(".osz") {
                return Ok(());
            }
            let source = data.join((candidates.len() + 1).to_string());
            let inner = zip::ZipArchive::new(io::Cursor::new(bytes))
                .map_err(|e| format!("zip open: {e}"))?;
            let (files, _) = import::extract_into(inner, &source, budget, |_, _, _| Ok(()))?;
            candidates.push((PathBuf::from(name), source, files));
            Ok(())
        })?;
    candidates.insert(0, (path.to_owned(), outer, files));
    let count = candidates.len();
    let mut has_mania = false;
    let mut unreadable = None;
    for (pack, source, mut files) in candidates {
        files.sort();
        files.dedup();
        let mut charts = Vec::new();
        for file in &files {
            if !file
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("osu"))
            {
                continue;
            }
            match import::checked_entry(&source.join(file), &source, "") {
                Ok(Some(chart)) => charts.push(chart),
                Ok(None) => {}
                Err(e) => unreadable = Some(e),
            }
        }
        has_mania |= !charts.is_empty();
        if let Some(hit) = charts.iter().find(|c| c.md5.eq_ignore_ascii_case(md5)) {
            let chart_path = source.join(&hit.path);
            let name = pack
                .file_stem()
                .ok_or("bad pack name")?
                .to_string_lossy()
                .into_owned();
            for i in 0..count {
                let other = data.join(i.to_string());
                if other != source && storage::check_directory(&other, false, true).is_ok() {
                    let _ = fs::remove_dir_all(other);
                }
            }
            return Ok(Some(Pack {
                workspace,
                chart_path,
                source,
                name,
                charts,
                files,
            }));
        }
    }
    if let Some(error) = unreadable {
        Err(error)
    } else if has_mania {
        Ok(None)
    } else {
        Err("no_mania".into())
    }
}

pub(crate) fn prepare_pack(
    app: &AppHandle,
    path: &Path,
    md5: &str,
) -> Result<Option<(PathBuf, String)>, String> {
    let Some(pack) = unpack(&checked_cache(app)?, path, md5)? else {
        return Ok(None);
    };
    let id = pack
        .workspace
        .dir
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let path = pack.chart_path.clone();
    let state = app.state::<Temporary>();
    let mut registry = state.0.lock().map_err(|_| EXPIRED)?;
    if registry.closed {
        return Err(EXPIRED.into());
    }
    registry.packs.insert(id.clone(), Arc::new(pack));
    Ok(Some((path, id)))
}

fn get(app: &AppHandle, id: &str, path: Option<&Path>) -> Result<Arc<Pack>, String> {
    let state = app.state::<Temporary>();
    let registry = state.0.lock().map_err(|_| EXPIRED)?;
    registry.get(id, path)
}

pub(crate) fn hold(
    app: &AppHandle,
    temp_id: Option<&str>,
    chart_path: &Path,
) -> Result<Option<Arc<Pack>>, String> {
    if let Some(id) = temp_id {
        return get(app, id, Some(chart_path)).map(Some);
    }
    if storage::overlaps(&cache_root(app)?, chart_path) {
        return Err(EXPIRED.into());
    }
    Ok(None)
}

pub(crate) fn release(app: &AppHandle, temp_id: &str) {
    let state = app.state::<Temporary>();
    let removed = state
        .0
        .lock()
        .ok()
        .and_then(|mut r| r.packs.remove(temp_id));
    drop(removed);
}

#[tauri::command]
pub(crate) async fn release_beatmap(app: AppHandle, temp_id: String) -> Value {
    super::run_blocking(move || {
        release(&app, &temp_id);
        wrap_ok(json!(null))
    })
    .await
}

#[tauri::command]
pub(crate) async fn save_beatmap(app: AppHandle, temp_id: String) -> Value {
    let pack = match get(&app, &temp_id, None) {
        Ok(pack) => pack,
        Err(e) => return wrap_err(&e),
    };
    super::run_blocking(move || {
        let Ok(_lock) = storage::WRITE_LOCK.lock() else {
            return wrap_err("library: io");
        };
        let result = storage::import_root(&app).and_then(|root| {
            storage::save_snapshot(&root, &pack.source, &pack.name, &pack.charts, &pack.files)
        });
        match result {
            Ok(reused) => wrap_ok(json!({ "reused": reused, "charts": pack.charts.len() })),
            Err(error) => wrap_err(&error),
        }
    })
    .await
}

#[cfg(test)]
mod tests;
