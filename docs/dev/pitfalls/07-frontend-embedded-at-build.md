# §7 前端资产编译期嵌入 EXE——不重建就等于没修

- **机制**：`tauri.conf.json` 的 `build.frontendDist = "../src"` 且无 `devUrl`——html/css/js/wasm
  全部由 `generate_context!` 在**编译期**嵌进 EXE，运行时不读磁盘上的 `src/`。
- **触发**：只改 `src/` 前端后让用户拿打包 EXE 复验（"改动不涉及 Rust/wasm，直接起 app 即可"是错误说法）。
- **实例**：2026-09-29 双窗修复 adf4c0c（17:04）提交后未重建，用户跑 06:12 构建的旧 EXE 复测，
  症状分毫未变，误判为修复无效。
- **规则**：任何前端改动的交付物 = 重建后的 `temp/build-latest/mania-replay-renderer.exe`；
  排查"修复没生效"先对 EXE mtime 与提交时间。
