# 依赖许可补充原文

`tools/gen-licenses.ps1` 生成发布包里的 `THIRD_PARTY_LICENSES.txt`：编进程序的 Rust crate 逐个附上包内的许可文件。
下列 crate 的发布包里没带许可文件，改用这里从上游仓库取回的原文（2026-12-18 取回；对照表写在脚本的 `$overrides` 里）。
锁文件新增的 crate 若既无许可文件又不在对照表里，脚本直接报错，须在此补原文。

| 文件 | 用于 crate | 许可 | 来源 |
|---|---|---|---|
| `symphonia-LICENSE` | symphonia、symphonia-* | MPL-2.0 | https://github.com/pdeljanov/Symphonia/blob/v0.5.5/LICENSE |
| `rspirv-LICENSE` | spirv | Apache-2.0 | https://github.com/gfx-rs/rspirv/blob/master/LICENSE |
| `webview2-rs-LICENSE` | webview2-com、webview2-com-sys | MIT | https://github.com/wravery/webview2-rs/blob/main/LICENSE |
| `profiling-LICENSE-MIT`、`profiling-LICENSE-APACHE` | profiling | MIT OR Apache-2.0 | https://github.com/aclysma/profiling |
| `rust-unic-LICENSE-MIT`、`rust-unic-LICENSE-APACHE` | unic-* | MIT OR Apache-2.0 | https://github.com/open-i18n/rust-unic/tree/v0.9.0 |
| `rust-alloc-no-stdlib-LICENSE` | alloc-stdlib | BSD-3-Clause | 同仓库 crate alloc-no-stdlib 2.0.4 包内的 LICENSE（https://github.com/dropbox/rust-alloc-no-stdlib） |
