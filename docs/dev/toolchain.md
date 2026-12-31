# 工具链

> 给开发者和 AI 编码助手看：构建和打包需要装什么，随包的 FFmpeg 与 UPX 怎么准备。只在 Windows x64 上构建。

## 1. 必备组件

| 组件 | 用途 |
|---|---|
| Rust（stable，`x86_64-pc-windows-msvc`） | 编译后端与预览用的 WASM |
| MSVC C++ 生成工具 | Rust msvc 工具链的链接器来源，装好后不用再管 |
| [wasm-pack](https://rustwasm.github.io/wasm-pack/) | 编译预览主模块并生成 JavaScript 绑定 |
| WebView2 运行时 | 前端内核 |
| UPX、随包的 FFmpeg | 只在打包发布包时需要，见 §4、§5 |

构建不依赖 Node.js 或 tauri-cli。运行前端测试需安装支持 `node --test` 的 Node.js。

## 2. 安装 Rust

- 用 winget 装 Rustup 会报证书错误 `0x8a15005e`（winget 自己的校验问题，同一网络下官方源直连正常）。改用官方的 rustup-init 直装：

  ```
  rustup-init.exe -y --default-toolchain stable-x86_64-pc-windows-msvc
  ```

- 装完以后，已经开着的终端不会自动获得新的 PATH。临时 `export PATH="$HOME/.cargo/bin:$PATH"`，或者用全路径。

## 3. 构建与打包

入口是根目录的 `build-all.cmd`。脚本先用 wasm-pack 编译预览主模块，再用 rustc 将 [CPU 光效计算内核](../../src-tauri/src/render/light_worker.rs) 单独编译为 `src/wasm/cpu_light.wasm`，供 Web Worker 加载。两者均使用 `wasm32-unknown-unknown` 目标和 SIMD。最后由 Cargo 构建主程序，Tauri 将两个 WASM 模块随前端一起嵌入。改动 `src-tauri/src/` 后只跑 `cargo build` 会嵌入过期的 WASM。

| 档位 | 做什么 |
|---|---|
| 默认 | `fast` 档：继承 `release` 的优化级别，关掉跨 crate 的 LTO，16 个代码单元，增量编译；跳过 `wasm-opt`；只编主程序 |
| `-Tools` | 连四个命令行工具一起编（[cli.md](cli.md)） |
| `-Dist` | 改用 fat LTO 的 `release` 档，供发版以及包体、性能验收；同时运行 `tools/gen-licenses.ps1` 写出 `THIRD_PARTY_LICENSES.txt` |
| `-Test` | 构建后运行测试 |

- **产物**在 `temp/build-latest/`，里面的 `build-profile.txt` 记录这一份是哪个档位。`package-release.cmd` 只打包 `release` 档。
- **Cargo 缓存**在 `temp/build-cache/`，保留着供增量编译，不要删。
- **并行数**由脚本固定：`fast` 档 6 个，`-Dist` 与 `-Test` 的测试步骤 2 个——16 GB 内存的机器上不限并行会耗尽页面文件。
- **`THIRD_PARTY_LICENSES.txt`** 列出编进程序（含 WASM 预览）的 Rust crate 及其许可原文。crate 的包里没有许可文件的，原文取自 `tools/licenses/`；遇到新的这种 crate，脚本报错。
- 同一工作区不要同时跑两个 `build-all.cmd`：两边都写 `src/wasm/`，发版 exe 可能嵌进 `fast` 档的预览。

### 发版前验收

以下命令从仓库根目录运行。先确认 `Cargo.toml`、`Cargo.lock`、`tauri.conf.json` 和打包脚本的版本一致。正式版清单在发布后单独更新。

```powershell
.\build-all.cmd -Dist -Tools
$env:CARGO_TARGET_DIR = (Resolve-Path temp/build-cache).Path
cargo test --manifest-path src-tauri/Cargo.toml --profile fast -j 2 -- --test-threads=1
node --test tools/tests/*.test.mjs
.\package-release.cmd
```

- Rust 测试使用 `fast` 档，打包使用 `-Dist` 产物。最近回放的扫描测试需要至少三份真实 mania 回放，会读取 `src-tauri/tests/fixtures/` 和 `testdata/` 顶层的 `.osr`。额外素材只放在忽略的 `testdata/`。
- 单独运行无客户端测试前，将环境变量 `MRR_TEST_OSR` 和 `MRR_TEST_OSZ` 指向匹配的真实回放和曲包的绝对路径。可用 `MRR_TEST_OSK` 加测传统皮肤。该测试检查导入、重复保存、导出队列持有的临时资源及清理，实际视频还需另行导出。

```powershell
cargo test --manifest-path src-tauri/Cargo.toml --profile fast --lib local_replay_without_clients -- --ignored
```

- 用 [replay-check](cli.md#replay-check对账) 核对真实 SS 成绩。完整解压 `temp/release/` 下的 ZIP，检查主程序版本、使用说明、许可和随包 FFmpeg。用真实回放分别核对 stable 与 lazer 画面、预览与导出同帧、成片音画同步。
- 发布标签指向通过验收的提交。上传 ZIP 后，核对下载文件和本地产物的 SHA-256。

### 发布后核对更新提醒

正式版成为 GitHub [最新 Release](https://github.com/AquaStoneLZS/mania-replay-renderer/releases/latest) 后，在发布检查中同步 `main` 根目录的 [version.json](../../version.json)。将标签 `vX.Y.Z` 去掉开头的 `v`，写成 `{"version":"X.Y.Z"}`，再核对[线上正式版清单](https://raw.githubusercontent.com/AquaStoneLZS/mania-replay-renderer/main/version.json)与最新正式版一致。开发版改号、草稿和预发布版沿用当前正式版号。构建与打包脚本生成本地产物，清单按发布流程单独更新。

## 4. 发布包用的 UPX

1. 下载 [UPX 官方 5.3.1 Windows x64 ZIP](https://github.com/upx/upx/releases/download/v5.3.1/upx-5.3.1-win64.zip)。
2. 核对 SHA256：`9ff51d1646153b33e8c595b02a4f042fe76be6e7f0abcb752918373ac1f9af04`（与 [GitHub Release API 的资产摘要](https://api.github.com/repos/upx/upx/releases/tags/v5.3.1)一致）。
3. 把原版 `upx.exe` 解压到 `tools/upx/upx.exe`。

打包只压缩暂存副本，保留原始构建产物。脚本报告压缩前后的主程序大小和 ZIP 大小，体积仅供比较。缺少 UPX、压缩失败或完整性自检失败时停止打包。

## 5. 随包的 FFmpeg

随包的是自编的 Windows x64 精简版（LGPL），只开导出用得到的功能。

- **复建**：在 Ubuntu 24.04 上装 `gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix cmake ninja-build pkg-config nasm`，在仓库里运行 `bash tools/ffmpeg-build/build.sh <输出目录>`。GitHub Actions 的[精简 FFmpeg 工作流](../../.github/workflows/ffmpeg-build.yml)跑的是同一个脚本，手动触发即可。
- **取回**：用产物里的 `SHA256SUMS` 核对 `ffmpeg.exe`，把它和 `LICENSE.txt` 放进 `tools/ffmpeg/`。`build-all.cmd` 会先确认它是 LGPL 版，再把它随包复制，连同[源码与构建说明](../reference/ffmpeg-source.txt)和构建脚本 `build.sh`。
- **开发验收**时可以用 [BtbN 的原版 LGPL 包](https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-11-18-12-39/ffmpeg-n8.1.3-36-ge22a4510c9-win64-lgpl-8.1.zip)里的 `ffprobe.exe`。它不进发布包。

---

[返回文档索引](../README.md)
