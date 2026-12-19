# §7 前端资产编译期嵌入 EXE——不重建就等于没修

- **机制**：`tauri.conf.json` 的 `build.frontendDist = "../src"` 且无 `devUrl`——html/css/js/wasm 全部由 `generate_context!` 在**编译期**嵌进 EXE，运行时不读磁盘上的 `src/`。
- **触发**：只改 `src/` 前端后拿旧打包 EXE 复验（"改动不涉及 Rust/wasm，直接起 app 即可"是错误说法）——症状分毫未变，会被误判为修复无效。
- **规则**：任何前端改动的交付物 = 重建后的 `temp/build-latest/mania-replay-renderer.exe`；排查"修复没生效"先对 EXE mtime 与改动时间。
