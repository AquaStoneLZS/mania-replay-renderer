// Prevents additional console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The wasm target builds only the cdylib (src/wasm.rs); the Tauri
    // entry point is native-only.
    #[cfg(not(target_arch = "wasm32"))]
    osr_reply_loader::run();
}
