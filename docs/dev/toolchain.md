# toolchain.md — 环境与工具链

> B1 环境检查结论（2026-09-25，本机 = 开发与渲染目标机，Windows 10 x64）。
> 动工前先对照本页；新装/升级工具后更新此页。
> 2026-11-27 更新：Rust、wasm-pack、ffmpeg、Node.js 四行按本机实测改写（本机现为 Windows 11 x64）。

| 组件 | 状态 | 版本 / 位置 | 说明 |
|---|---|---|---|
| MSVC C++ 工具集 | ✅ | 18.7.11925.98（vswhere，含 x64 工具集） | Rust msvc 工具链的链接器来源，无需再装 |
| WebView2 运行时 | ✅ | 143.0.3650.139（Evergreen） | Tauri 前端内核，目标机已具备 |
| Node.js | ✅ | PATH（D:\nodejs） | 仓库无 package.json，构建不需要；非必需 |
| FFmpeg | ✅ | `tools/ffmpeg/`（gitignored，自编 Windows x64 LGPL 版，提交 `e22a451`） | 只供导出；按 exe 旁 `tools/ffmpeg/ffmpeg.exe` 查找（CLI 可 `--ffmpeg` 覆盖）；`build-all.cmd` 校验 LGPL 后随包复制。FFprobe 只供开发验收 |
| UPX | ✅ | 5.3.0，`tools/upx/upx.exe`（gitignored） | 仅 `package-release.cmd` 使用；压缩并验证暂存副本，原始构建产物不动 |
| Rust（rustc / cargo / rustup） | ✅ | 1.100.0，stable-x86_64-pc-windows-msvc（`~/.cargo/bin`） | 2026-09-25 经 rustup-init 直装，见下 |
| wasm-pack | ✅ | 0.15.1 | `build-all.cmd` 先用它构建预览 WASM（`src/wasm/`） |

## 安装记录（2026-09-25）

- winget 安装 Rustup 报证书错误 `0x8a15005e`（服务器证书不匹配；同一网络下官方源 static.rust-lang.org 直连正常，判定为 winget 自身校验问题）——**改用官方 rustup-init.exe 直装**：`rustup-init.exe -y --default-toolchain stable-x86_64-pc-windows-msvc`。
- 注意：安装后**已开的终端不会自动获得新 PATH**，临时 `export PATH="$HOME/.cargo/bin:$PATH"` 或用全路径 `%USERPROFILE%\.cargo\bin\cargo`。
- 未装 tauri-cli：构建统一走 `build-all.cmd`（wasm-pack + cargo build），不需要它。
- `build-all.cmd` 的开关：默认用 `Cargo.toml` 的 `fast` 档（继承 `release` 的优化级别，关跨 crate 的 LTO、16 个代码单元、增量编译），跳过 `wasm-opt`，只编主程序；`-Tools` 连同四个开发 CLI 一起编；`-Dist` 改用 fat LTO 的 `release` 档，供发版及包体、性能验收。产物目录 `temp/build-latest/` 里的 `build-profile.txt` 记录档位，`package-release.cmd` 只打包 `release` 档（`-Build` 时自动带 `-Dist`）。`-Dist` 还会运行 `tools/gen-licenses.ps1`，在产物目录写出 `THIRD_PARTY_LICENSES.txt`：编进程序（含 WASM 预览）的 Rust crate 及其许可原文；crate 包里没有许可文件的，原文取自 `tools/licenses/`，新增此类 crate 时脚本报错。并行数由脚本固定：`fast` 档 6，`-Dist` 与 `-Test` 的测试步骤 2（本机 16 GB 内存，不限并行曾耗尽页面文件）。

## 发布包用的 UPX

1. 下载 [UPX 官方 5.3.0 Windows x64 ZIP](https://github.com/upx/upx/releases/download/v5.3.0/upx-5.3.0-win64.zip)。
2. 用 `Get-FileHash upx-5.3.0-win64.zip -Algorithm SHA256` 核对：`d127996c76615e431be810e9c8d2910dbe3dd400600c5c0c50276fc5a17a9705`（[GitHub Release API 资产摘要](https://api.github.com/repos/upx/upx/releases/tags/v5.3.0)）。
3. 把原版 `upx.exe` 解压到 `tools/upx/upx.exe`。缺少它、压缩失败、自检失败或压缩后超过 10 MiB，打包都会报错；不产出未压缩的包。

## 复建随包 FFmpeg

- 在 Ubuntu 24.04 安装 `gcc-mingw-w64-x86-64-posix g++-mingw-w64-x86-64-posix cmake ninja-build pkg-config nasm`，在仓库内运行 `bash tools/ffmpeg-build/build.sh <输出目录>`。GitHub Actions 的 [精简 FFmpeg 工作流](../../.github/workflows/ffmpeg-build.yml) 运行同一脚本。
- 以产物里的 `SHA256SUMS` 核对 `ffmpeg.exe`，把它和 `LICENSE.txt` 放到 `tools/ffmpeg/`。重新打包时，`build-all.cmd` 会复制这两个文件、[源码与构建说明](../reference/ffmpeg-source.txt) 以及构建脚本 `build.sh`。
- 开发验收时可继续使用 [BtbN 原版 LGPL 包](https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-11-18-12-39/ffmpeg-n8.1.3-36-ge22a4510c9-win64-lgpl-8.1.zip) 内的 `ffprobe.exe`。不将它加入发布包。
