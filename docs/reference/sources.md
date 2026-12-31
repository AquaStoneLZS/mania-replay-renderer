# 来源底账（sources.md）

> 参考仓库的许可与用法红线。**引入任何新依赖/新参考来源，先查许可证并登记在此。**

## 可搬代码（MIT）

| 来源 | 拿什么 |
|---|---|
| [YAVSRG/YAVSRG → prelude/](https://github.com/YAVSRG/YAVSRG) | stable mania 判定窗口与打分引擎（`prelude/src/Gameplay/`，F#）；.osr 解析与 round-trip；对账方法论（`prelude/playground/Tools/OsuReplayReader.fs`） |
| [Wieku/rplpa](https://github.com/Wieku/rplpa) | .osr 二进制格式解析流程（Go，最简洁的完整实现） |
| [Sisurtic/osu-skin-configurator](https://github.com/Sisurtic/osu-skin-configurator) | Tauri 骨架、CSS 设计系统、`ini_reader.rs`（skin.ini 含重复 [Mania] 段）、`osu_path.rs`、`skin_scanner.rs`、i18n、SQLite 配置 |
| [ppy/osu（lazer）](https://github.com/ppy/osu) | `osu.Game.Rulesets.Mania`（C#）作判定窗口旁证。lazer 渲染模式移植 mania 皮肤变换器、HUD 组件、选曲页、PlayerLoader、结算页和皮肤导入，基准 tag `2026.1117.0-lazer`，注释写源文件路径。新版结算单独对照 [`2026.1223.1-lazer`](https://github.com/ppy/osu/tree/2026.1223.1-lazer/osu.Game/Screens/RankingV2) 的 lazer 源码 `osu.Game/Screens/Play/ReplayPlayer.cs`、`osu.Game/Screens/RankingV2/` 和 `osu.Game/Skinning/{ArgonSkin,TrianglesSkin,LegacySkin}.cs`，详见[结算页](../dev/lazer-mode.md#71-结算页) |
| [ppy/osu-framework](https://github.com/ppy/osu-framework) | lazer 渲染模式的绘制原语：缓动曲线、圆角遮罩与边框、边缘光、模糊、圆环进度着色器、BMFont 位图字体（MIT）。选曲列表的步进频率取基准 tag `2026.1117.0` 的 `osu.Framework/Platform/GameHost.cs` |
| [JamesNK/Newtonsoft.Json](https://github.com/JamesNK/Newtonsoft.Json) 13.0.3 | lazer 读皮肤布局 json 用的库（MIT）：只核对它把字符串转成类型的行为（`Utilities/ConvertUtils.cs`，`Type.GetType(name, true)`，类型解析不了整份读取失败），不搬代码 |
| [AuroraBertaOldham/SharpFNT](https://github.com/AuroraBertaOldham/SharpFNT/tree/v2.0.0) 2.0.0 | osu-framework 读 BMFont 用的库（MIT）。`framework::bmfont` 按 `BitmapFont.ReadBinary` 的读法解析：info 与 pages 块逐字段读、common 块须为 15 字节、重复字距对取第一个（lazer 的 Noto 字体 info 块声明长度比实际多 1 字节） |
| [Humanizr/Humanizer](https://github.com/Humanizr/Humanizer/tree/v3.0.10) 3.0.10 | lazer 源码 `osu.Game/Utils/FormatUtils.cs` 的名次缩写使用此库（MIT）。参照 `MetricNumeralExtensions.cs` 核对正整数名次的舍入和单位，无 Rust 依赖 |
| [dotnet/runtime](https://github.com/dotnet/runtime) | 带种子的 `System.Random`（`System.Private.CoreLib/src/System/Random.Net5CompatImpl.cs`）：还原 Random 回放的列顺序（`columns.rs`） |
| [gendx/lzma-rs](https://github.com/gendx/lzma-rs) v0.3 | .osr 帧 blob 的 LZMA 压缩/解压（Rust 依赖） |
| [RustCrypto/md-5](https://github.com/RustCrypto/hashes) v0.11 | .osu 文件 MD5（回放↔谱面配对；Rust 依赖） |
| [RustCrypto/sha1](https://github.com/RustCrypto/hashes) v0.11 | 仅测试依赖（MIT OR Apache-2.0）：算 git blob SHA-1，核对读出的 lazer 资源与 osu-resources 仓库逐字节一致 |
| [linebender/tiny-skia](https://github.com/linebender/tiny-skia) v0.11 | 2D 光栅渲染（BSD-3-Clause；二进制分发须附版权与免责声明，见发布包 `THIRD_PARTY_LICENSES.txt`；渲染器核心） |
| [image-rs/image](https://github.com/image-rs/image) v0.25 | PNG/JPEG/TIFF 贴图解码（MIT OR Apache-2.0） |
| [image-rs/image-tiff](https://github.com/image-rs/image-tiff) v0.11 | `image` 的 TIFF 解码依赖（MIT）。传递依赖为 [fax](https://crates.io/crates/fax)（MIT）、[weezl](https://crates.io/crates/weezl) 和 [quick-error](https://crates.io/crates/quick-error)（均可选 MIT）。 |
| [pdeljanov/symphonia](https://github.com/pdeljanov/symphonia) v0.5 | 音频解码依赖（MPL-2.0，MP3/Ogg Vorbis → PCM）：程序自解码歌曲以绕开 WebView2 的 MP3 seek 偏差，预览与导出共用；歌曲按包按需解码（`audio/song.rs`，只用其公开的解封装与解码接口），不整首解进内存 |
| [RustCrypto/sha2](https://github.com/RustCrypto/hashes) v0.10 | SHA-256（MIT OR Apache-2.0，仅 native 目标）：lazer 模式皮肤导入的文件库与去重哈希，与 lazer 的 `files/` 布局相同 |
| [hsivonen/encoding_rs](https://github.com/hsivonen/encoding_rs) v0.8 | 文字编码（(Apache-2.0 OR MIT) AND BSD-3-Clause，后者覆盖 WHATWG 编码表；仅 native 目标）：lazer 模式导入 `.osk` 时，没有 UTF-8 标记的条目名按 Shift-JIS 解码，与 lazer 一致 |
| [zip-rs/zip2](https://github.com/zip-rs/zip2) v8.6 | ZIP 读写（MIT，仅 native 目标）：导入域 .osz/.osk/.zip 解包（deflate feature，纯解压不打包） |
| [mooman214/fontdue](https://github.com/mooman214/fontdue) v0.9 | 字体光栅化（MIT/Apache-2.0）。stable 场景字体可手动选择或导入。自动模式优先在运行时从本机 `osu!ui.dll` 读取 Aller，只在内存中使用，不入库、不分发。读不到时依次尝试本机 Aller 和 Segoe UI，汉字用系统微软雅黑 |
| [RazrFalcon/ttf-parser](https://github.com/RazrFalcon/ttf-parser) v0.25 | 字体表解析（MIT/Apache-2.0；fontdue 本身也依赖它）：场景字体目录读 name/OS2 表、文字排版读 win 上升/下降与行距 |
| [gfx-rs/wgpu](https://github.com/gfx-rs/wgpu) v30.0.1 | 共享 GPU 渲染管线（MIT OR Apache-2.0）：WebView 预览（WebGPU 优先，`webgl` 提供 WebGL2 兜底）和原生离屏导出 |
| [microsoft/windows-rs](https://github.com/microsoft/windows-rs) 的 `windows-sys` v0.61.2 | Windows 结算日期使用系统时区和地区格式。选曲列表通过 `Win32_Graphics_Gdi` 查询主显示器刷新率（MIT OR Apache-2.0）。 |
| [zesterer/pollster](https://crates.io/crates/pollster/0.4.0) v0.4.0 | 原生 GPU 适配器及设备初始化（MIT OR Apache-2.0） |
| [rustwasm/wasm-bindgen](https://github.com/rustwasm/wasm-bindgen) 生态 | `wasm-bindgen` / `js-sys` / `web-sys` / `wasm-bindgen-futures`（MIT OR Apache-2.0）：wasm↔JS 胶水（`web-sys` 传 canvas、`wasm-bindgen-futures` 承载异步 gpuInit） |
| YAVSRG `prelude/tests/Data/*.osr`（MIT，随仓库分发） | 两条社区流传的公开 stable mania 回放，作解析 round-trip 测试夹具入库：`src-tauri/tests/fixtures/`（He He He、DONUT HOLE 两条回放）；其 .osu 谱面同源入库 |

## 只作教材（GPLv3 —— 禁止抄代码/搬素材，只看架构与思路）

| 来源 | 看什么 |
|---|---|
| [Wieku/danser-go](https://github.com/Wieku/danser-go) | 离线渲染管线架构（判定事件流→逐帧渲染→ffmpeg 管道→mux） |
| [YAVSRG/YAVSRG → interlude/](https://github.com/YAVSRG/YAVSRG) | 下落式渲染细节（`Features/Play/Playfield.fs`） |

## 只看格式（Apache-2.0 —— 不搬代码，解析器自行实现）

| 来源 | 看什么 |
|---|---|
| [realm/realm-core](https://github.com/realm/realm-core/tree/v20.1.2) | Realm 文件格式（lazer `client.realm` 为 file format 24）：只读解析谱面库、文件名↔哈希映射、已装皮肤、本地成绩。排行榜读取浮点列与空值（`array_basic_tpl.hpp`、`null.hpp`）、时间戳（`array_timestamp.hpp`）和链接到独立表的嵌入对象。旧文件升级后链接列表仍留着旧类型编号 13（`spec.cpp`、`table.cpp`，对照 v13.27.0 的 `column_type.hpp`） |

## 运行时读玩家本机（不入库、不分发）

| 来源 | 许可 | 用法 |
|---|---|---|
| [ppy/osu-resources](https://github.com/ppy/osu-resources) | CC-BY-NC 4.0；Torus、Torus-Alternate、Venera 字体另需商业授权 | lazer 渲染模式的贴图、音效、位图字体与 Classic/Retro 内置皮肤素材，运行时从玩家本机 lazer 安装的 `osu.Game.Resources.dll` 读取。禁止复制进仓库或随包分发；其中的着色器（如 `sh_ArgonBarPath.fs`）同属 CC-BY-NC，不搬代码，按画面效果自写 |
| 界面音效（osu-resources 的 `Samples/UI/`、`Samples/SongSelect/`、`Samples/Keyboard/`） | 同 osu-resources | 程序界面的悬停、点击、打字等音效：运行时从本机资源 DLL 读取，没装 lazer 就不播 |
| 选曲页的 logo、图标、头像与国旗（osu-resources） | 同 osu-resources | 运行时从本机资源 DLL 的 `Textures/Menu/logo.png`、`Textures/Icons/`、`Textures/Online/avatar-guest.png`、`Textures/Flags/` 读取 |
| lazer 用户数据目录 | 用户数据 | `client.realm` 与 `files/`（按 SHA-256 存放）：只读，不写、不改，不外传 |
| lazer 的本地化卫星程序集（`<语言>/osu.Game.Resources.resources.dll`） | CC-BY-NC 4.0（osu-resources 的编译产物） | lazer 模式的界面文字按玩家 lazer 的语言显示：运行时读其中的 `.resources` 翻译表，只取用到的条目放进场景规格，不入库、不分发 |
| osu-resources 的 Noto、Inter 位图字 | Noto：Apache-2.0（`Fonts/Noto/LICENSE.txt`）；Inter：SIL OFL 1.1 | lazer 的字体回退链（中文落到 Noto-CJK-Basic）。与其它 lazer 字体一样运行时从本机 `osu.Game.Resources.dll` 读取，不入库、不分发 |
| lazer 程序集（`osu.Game.dll`、`osu.Game.Rulesets.*.dll` 等） | MIT（ppy/osu 的编译产物） | 只读元数据里的类型表，判断布局 json 里的类型名能否解析、是否为可序列化组件；不复制、不分发 |

## 只参考公开思路（无 license —— 默认保留版权，代码与素材都不可搬）

| 来源 | 看什么 |
|---|---|
| [aleju03/mania-hub](https://github.com/aleju03/mania-hub) | 卷速还原公式（stable 帧内嵌卷速按有效 BPM 归一化，rate mod 需乘回）；回放缓存管线思路 |

## 其它

- [tosu](https://github.com/tosuapp/tosu) 仅参考 v2 WebSocket 的数据字段。转换器和示例独立实现，用户页面、字体和生成的图集留在本机。`clock.maniaReplayMask` 是按键适配扩展。
- [playwright-core](https://github.com/microsoft/playwright)（Apache-2.0）和 [pngjs](https://github.com/pngjs/pngjs)（MIT）仅供可选的 `tools/tosu/pack.cjs` 在本机控制 Edge 和拼接 PNG。渲染器不链接这些库，发布包不附带库或浏览器。

- [osu! skinning wiki](https://osu.ppy.sh/wiki/en/Skinning/skin.ini)：skin.ini `[Mania]` 段官方规格
- [AngelCode BMFont 二进制格式](https://www.angelcode.com/products/bmfont/doc/file_format.html)：lazer 的 Torus 等位图字（`.bin`）按此规格解析（`framework::bmfont`）
- [dotnet/runtime](https://github.com/dotnet/runtime)（MIT）的 `System.Resources.ResourceReader`：只看 `.resources` 二进制表的格式（`lazer::localisation` 自写解析器），不搬代码
- [ECMA-335](https://ecma-international.org/publications-and-standards/standards/ecma-335/)（Ecma 国际标准）：.NET 程序集的 PE/CLI 元数据格式，用来在 `osu.Game.Resources.dll` 里定位嵌入资源（ManifestResource 表）
- [Pillow](https://github.com/python-pillow/Pillow)（MIT-CMU/HPND）：仅开发期工具 `tools/default-skin/generate.py` 用它绘制内置默认皮肤，不随程序分发；文字用 Pillow 自带的 Aileron Regular 字体（CC0 1.0，作者 Sora Sagano），渲染进 PNG。内置默认皮肤全部图像由该脚本从零绘制，没有取用任何其它皮肤的像素
- [rsms/inter](https://github.com/rsms/inter)（SIL OFL 1.1，许可文本随附 `src/assets/fonts/OFL.txt`）：Inter 字体，UI 界面字体；本地打包可变字重 latin 子集 woff2（`@font-face` 在 `src/css/tokens.css`，CSP 未放宽）
- [UPX 5.3.1 许可证原文](https://github.com/upx/upx/blob/v5.3.1/LICENSE)：GPL-2.0-or-later，另有压缩程序分发例外；使用官方未修改的版本与解压桩、只用该桩解压程序且保留其版权声明时，压缩后的 EXE 可按自身许可分发。UPX 只作本地打包工具，不搬代码、不随包分发 UPX 本体。
- [FFmpeg](https://github.com/FFmpeg/FFmpeg/tree/e22a4510c982b048945052bd6a503475014b7ba0)：随包调用自编 Windows x64 精简版（LGPL-3.0-or-later），未启用 GPL、nonfree 或 libx264。作为独立进程负责 H.264/AAC、MP4 封装与音效解码；发布包附许可和[对应源码与构建说明](ffmpeg-source.txt)。
- [nv-codec-headers 13.0.19.2.0](https://github.com/FFmpeg/nv-codec-headers/tree/ced4f8eba3ba5dd431932cba17928f0dffdaeb2b)（MIT 式许可，声明随各头文件）：只供 FFmpeg 构建 NVENC，不在本项目里移植，不随包附驱动。
- [AMF 1.5.3](https://github.com/GPUOpen-LibrariesAndSDKs/AMF/tree/57ee0cfb0e1a08d9041f77435653794c1b012be0)（MIT，许可证另含标准相关声明）：只在 FFmpeg 构建时使用头文件，不随包附驱动。
- [Intel libvpl 2.17.0](https://github.com/intel/libvpl/tree/412c5cffe3022d5ebb8a955c3b30afe7bd2e3929)（MIT）：QSV 分发器静态链接进 FFmpeg，许可随包附带；不链接进渲染器。
- [BtbN FFmpeg-Builds](https://github.com/FFmpeg-Builds/FFmpeg-Builds/tree/7f2a6b1050d302144de8366afa37a75e46f326aa)（构建脚本 MIT）：用原 Windows x64 LGPL 版作瘦身前后的对照，并核对硬编依赖的版本。原包 FFprobe 仅开发期使用，不随新版分发。
- [LeoBlackMT/osumania_map_analyser](https://github.com/LeoBlackMT/osumania_map_analyser)（MIT）：只参考文档的组织方式与 README 骨架，不涉及代码与素材。
