//! Native IPC boundary. The handler registry and application state live in lib.rs.

use crate::wrap_err;
use serde_json::Value;

pub(crate) mod export;
pub(crate) mod library;
pub(crate) mod preview;
pub(crate) mod recent;
pub(crate) mod settings;
pub(crate) mod skins;

async fn run_blocking(job: impl FnOnce() -> Value + Send + 'static) -> Value {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .unwrap_or_else(|e| wrap_err(&format!("background task failed: {e}")))
}
