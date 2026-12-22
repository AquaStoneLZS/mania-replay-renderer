# §7 前端资产在编译期嵌进 EXE——不重建就等于没修

**机制**：`tauri.conf.json` 的 `build.frontendDist = "../src"`，没有 `devUrl`。html、css、js、wasm 全部由 `generate_context!` 在编译期嵌进 EXE，运行时不读磁盘上的 `src/`。
**触发**：只改了 `src/` 就拿旧的 EXE 复验——"这次改动不涉及 Rust 和 wasm，直接起 app 就行"是错的。症状分毫未变，会被误判为修复无效。
**规则**：任何前端改动的交付物都是重建后的 `temp/build-latest/mania-replay-renderer.exe`。排查"修复没生效"时，先对比 EXE 的修改时间和改动时间。
