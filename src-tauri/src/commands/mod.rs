//! Native IPC boundary. The handler registry and application state live in lib.rs.

use crate::wrap_err;
use serde_json::Value;

pub(crate) mod export;
pub(crate) mod library;
pub(crate) mod preview;
pub(crate) mod recent;
pub(crate) mod settings;
pub(crate) mod skins;
pub(crate) mod storage;
pub(crate) mod temporary;

fn imported_chart(app: &tauri::AppHandle, md5: &str) -> Option<std::path::PathBuf> {
    let (root, _) = storage::roots(app).ok()?;
    storage::read_index(&root, true).ok()?
        .into_iter()
        .find(|entry| entry.md5.eq_ignore_ascii_case(md5))
        .map(|entry| root.join(entry.path))
        .filter(|path| path.is_file())
}

async fn run_blocking(job: impl FnOnce() -> Value + Send + 'static) -> Value {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .unwrap_or_else(|e| wrap_err(&format!("background task failed: {e}")))
}
