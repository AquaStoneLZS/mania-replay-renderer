# mania回放渲染器（Mania Replay Renderer）

[下载最新版](https://github.com/AquaStoneLZS/mania-replay-renderer/releases/latest) · [更新记录](docs/release/发布说明.md) · [使用说明](docs/release/使用说明.txt) · [English](README_EN.md)

在 Windows 上把 osu!mania 回放或谱面演示导出为 MP4。支持 osu!stable 和 osu!lazer 回放，可以换肤、调整流速、预览和排队导出。回放、谱面、皮肤和视频都在本机处理。

> 本项目由 AI 编写，是非官方社区工具，与 ppy Pty Ltd 无关。

## 快速开始

1. 在 [Releases](https://github.com/AquaStoneLZS/mania-replay-renderer/releases/latest) 的 **Assets** 中下载 `mania-replay-renderer-v<版本>.zip`，完整解压后运行 `mania-replay-renderer.exe`。保留旁边的 `tools` 文件夹。需要 Windows 10 / 11 x64 和 WebView2 运行时。
2. 根据手里的文件选择打开方式。

   | 手里的文件 | 打开方式 |
   |---|---|
   | 本机已有游戏成绩 | 从「最近的回放」点选成绩，或拖入 `.osr`，程序按谱面 MD5 查找录制时的版本。 |
   | 回放和谱面，没装游戏 | 一起拖入一份 `.osr` 和配套的 `.osz`、`.osu` 或谱面文件夹。可同时带上 `.osk` 皮肤。 |
   | 只有谱面 | 拖入 `.osu` 或 `.osz`，或在「全部谱面」中选一个难度，播放 Auto。 |

3. 移到右边缘打开「快捷调整」，切换皮肤、流速和单曲偏移。拖动时间轴预览，再点底栏「导出 MP4」，选择分辨率、帧率、码率和保存位置。导出期间可以继续添加任务。

**画面模式和计分模式可以分开选。** 未安装游戏时可以用 stable 画面和内置皮肤。完整的 lazer 画面需要本机安装 osu!lazer。对照原成绩时，在「快捷调整 → 更多回放选项」恢复回放原有的计分规则。

## 画面与导出

- stable 画面支持多层皮肤、逐元素补图、多帧动画、光效、SV 变速、选曲片头和结算。lazer 画面支持选曲、加载、游玩、结算和部分自定义 HUD。开启新版结算后，支持 Argon、Argon Pro、Triangles 和 Legacy 默认布局的首屏。自定义 `Results.json` 会回退到旧版结算。
- 预览和导出共用绘制逻辑。预览默认使用 GPU，可切换到 CPU 预览游玩段。导出需要可用的 GPU，支持 NVENC、AMF 和 QSV 硬件编码。
- 画幅默认跟随所选客户端，识别失败时使用 16:9。在「设置 → 画面」可固定为 16:9、16:10 或 4:3。导出最高 240 fps。
- 支持 ScoreV1、ScoreV2 和 lazer 计分，以及 DT、NC、HT、DC、HR、EZ、Mirror 和 Random 等 Mod。特殊情况见[注意事项](#注意事项)。

## 没装游戏，手里有回放和谱面

把 **一份 `.osr` 和配套谱面一起拖进窗口**，也可以在打开文件时多选。支持多份 `.osu`、`.osz` 和谱面 `.zip`，还可以拖入谱面文件夹。渲染器会查找录制时完全一致的难度和版本，使用 stable 画面和内置皮肤即可导出。

也可以同时带上 **传统皮肤 `.osk`**。一套会替换当前画面的顶层皮肤，保留下层。多套会全部导入，并打开「设置 → 皮肤」，在列表顶部高亮，方便你自己选。没有安装 osu!stable 时，皮肤自动保存到渲染器皮肤库，重启后仍可用。

- 只打开回放时会先查本地谱面库。缺谱时直接在弹窗补充文件或文件夹。选错版本可以重试，取消会回到原来的暂停位置。
- 随回放打开或补充的曲包仅供临时使用。想保留时，展开左上角「详情」，点「保存到谱面库」。当前播放位置和排队中的导出保持不变。
- 单个谱面和文件夹按原位置读取。请把歌曲音频留在谱面指定的位置，导出完成前保留回放和原文件。缺少歌曲音频时只能预览。

## 没有回放也能做谱面演示

在启动页或播放栏的「回放与谱面」中选择 **全部谱面**。这里列出 stable、lazer、已导入的谱面和外部目录中的原生 mania 谱面。展开曲包，点击难度即可预览 Auto 并导出视频。

「最近的回放」和「全部谱面」都能搜索曲名、艺术家、难度名和谱师。点搜索框右侧的筛选按钮可选键数和星数范围，也可以直接输入 `4K stars>=5 stars<6` 查找 5 星到不足 6 星的 4K 谱面。`sr=5.51` 匹配显示为 5.51★ 的难度，单独输入数字仍按文字搜索。星数取自本机游戏库。筛选星数时，勾选「包含未知星数」可保留没有星数记录的谱面。

- 拖入 `.osu` 直接预览原文件。单独拖入 `.osz` 会保存到渲染器自己的谱面库。只有一个 mania 难度时直接打开 Auto，多个难度时自动定位并展开曲包。以后从「全部谱面 → 已导入」打开。
- **设置 → 资源库** 可以查看占用空间，迁移到空文件夹、改用新位置并把原库保留为只读来源，或接回已有的渲染器谱面库。默认位置是 `%LOCALAPPDATA%\com.osr.replay-renderer\library`。
- 制谱时可以把工作目录添加为外部只读目录。程序直接读取 `.osu` 和配套文件。保存修改后点「全部谱面」里的刷新按钮，移除目录时原文件保留。

## 快捷键

输入框聚焦时，播放快捷键暂停响应。

| 操作 | 方法 |
|---|---|
| 播放 / 暂停 | `Space` |
| 快退 / 快进 | `←` / `→`（±5 秒），加 `Shift` 为 ±1 秒 |
| 跳到游玩起点 / 结算段 | `Home` / `End` |
| 打开 / 关闭设置 | `Ctrl+O` |
| 显示 / 隐藏全部悬浮窗 | `Shift+Tab` |
| 显示 / 隐藏游玩内排行榜 | `Tab`（游玩段内） |
| 切换 GPU / CPU 渲染 | `G` |
| 显示 / 隐藏性能信息 | `D` |
| 搜索回放 | `Ctrl+F`，或在启动页直接打字 |
| 关闭当前面板（设置中有搜索词时，先清空搜索） | `Esc` |

## 注意事项
1. **打不开或直接退出**：多半是缺 WebView2 运行时，请先安装微软的 WebView2 Evergreen 引导程序。
2. **导出不可用**：确认压缩包是完整解压的，`tools\ffmpeg` 和 exe 在同一目录。
3. **lazer 渲染模式不可用**：需要本机装有 osu!lazer，没装时程序会退回 stable 模式并提示。
4. **没有硬件编码器**：程序会尝试 Windows 自带的 Media Foundation 编码器。若所有编码器都不可用，请降低分辨率或帧率，并检查显卡驱动。
5. **判定和分数**会根据谱面和回放按键重新计算。在同一批真实回放中，六档判定、总分和最高连击都与原成绩一致的有 15,360 / 15,606 份 stable V1 和 242 / 242 份 ScoreV2。部分长条、补按和判定窗口边界仍有偏差。对照原成绩时，请在「快捷调整 → 更多回放选项」选择录制时的计分模式。详见[对账结果与限制](docs/dev/judging.md#长条对账基准与限制)。
6. **暂不支持**：storyboard 和背景视频；没有随机种子的 Random（RD）回放，以及同时开了 Mirror 的 stable RD 回放（打开时会提示）。
7. **反馈问题**欢迎提 issue，写明 Windows 版本、显卡、osu! 版本（stable / lazer）、渲染模式和复现步骤，并附上「设置 → 性能与诊断 → 复制诊断信息」的内容（发布前看一遍，文件名里可能带玩家名）。回放、谱面和皮肤是个人数据，请不要提交进仓库。提交 PR 前请先读[贡献指南](CONTRIBUTING.md)。

## 设置说明

**设置 → 资源库** 可指定游戏目录。stable 选含 `osu!.exe` 或 `osu!.db` 的文件夹，lazer 选含 `client.realm` 的数据目录。升级时把新版完整解压到新目录即可，设置和默认资源库保存在 `%LOCALAPPDATA%\com.osr.replay-renderer`。删除该目录前请备份需要保留的谱面和皮肤。

**设置 → 性能与诊断 → 预览显存与内存** 显示预览资源的估算值。驱动缓存、窗口合成和导出任务不在统计范围内。

按 `Ctrl+O` 打开设置，滚动浏览全部八个分区，或点左侧图标直接跳转。也可以直接输入关键词，例如搜「偏移」就能同时找到单曲偏移和全局偏移。各项设置的详细说明见[使用说明](docs/release/使用说明.txt)。

「设置 → 皮肤 → 默认皮肤来源」默认选「自动（优先 osu!stable）」。选曲、游玩和结算先用你启用的皮肤，再从本机 osu!stable 补图。没有安装 stable 或某张图不可用时，会用程序内置的绿色皮肤补齐。喜欢原来的配色可以选「渲染器内置（绿色）」。这个选项不影响 lazer。

stable 选曲片头会读取本机的语言、原语言显示和键数分组设置。同一曲包的难度共用一张缩略图，游玩时仍用各自的背景。难度旁的评级取自本机谱面库，部分皮肤的评级图会盖住钢琴图标。「设置 → 玩家资料」可选填全球排名，留空就隐藏，程序不会联网查询排名。

「设置 → 性能与诊断 → 预览分辨率」只影响预览。预览卡顿时可调低至 720 或 540 像素高，仍可导出 4K 视频。「设置 → 皮肤 → 皮肤贴图」默认跟随 osu!，也可手动选高清（HD）或普通（SD）。

视频默认按所选分辨率直接渲染，保留预览的贴图模式。即使只改过皮肤里的 `@2x` 图片，也可以用高清贴图导出原生 720p。在导出窗口展开「高级选项」可开关全力模式、临时更换贴图模式，或为低于 1080 像素高的视频开启超采样。

「设置 → 画面 → 轨道颜色 (RGBA)」默认跟随当前皮肤。可统一调色，也可以按轨道编号单独改颜色和不透明度。osu!stable 和 osu!lazer 共用手动配色，4K、7K 等键数分别记忆逐轨配色。想透出谱面背景时，请把「快捷调整」中的「背景暗化」调到 100% 以下。设置只保存在渲染器里，预览和导出都会生效。

## 命令行导出

命令行工具需从源码构建，发布包只提供桌面程序和导出所需的 FFmpeg。以下示例从仓库根目录运行，使用配套谱面和指定的皮肤目录。

```powershell
.\build-all.cmd -Tools
.\temp\build-latest\export-replay.exe ".\play.osr" ".\skin" ".\video.mp4" --chart ".\map.osu" --score-mode v1
```

将第一个参数换成 `.osu` 并去掉 `--chart` 即可导出 Auto。命令行默认按 V1 计分。更多参数及单帧绘制、成绩对账、皮肤检查见[命令行工具](docs/dev/cli.md)。

## 隐私
- 回放、谱面和皮肤都在本机处理，不会上传，也不收集使用统计。
- 本工具只在检查更新时访问 GitHub。默认启动时自动检查，近期查过就会复用本机记录。可在「设置 → 关于」关闭自动检查，之后只有手动检查时才会联网。程序只提醒，不会自动下载安装。
- 运行日志保存在本工具数据目录的 `logs` 文件夹（只保留最近 5 个），同样不会上传。
- 本工具只读访问 osu!stable 的 `osu!.db` 和 `Data/r`，以及 osu!lazer 的 `client.realm` 和资源文件。
- 检测到 osu!stable 时，导入传统皮肤前可选择渲染器皮肤库或游戏的 `Skins` 目录。只有选择后者才会写入游戏目录。lazer 画面使用的导入副本和导入的字体保存在本工具的数据目录。

## 从源码构建
需要 Windows x64、Rust（stable-x86_64-pc-windows-msvc）、[wasm-pack](https://rustwasm.github.io/wasm-pack/) 和 WebView2 运行时；构建无需 Node.js 和 tauri-cli。运行前端测试需要 Node.js。

```powershell
.\build-all.cmd
```

- 把自编的 LGPL 版 `ffmpeg.exe` 和 `LICENSE.txt` 放进仓库的 `tools/ffmpeg/`，构建方法见 [docs/dev/toolchain.md](docs/dev/toolchain.md)。
- 产物在 `temp/build-latest/`。默认只编主程序；`-Tools` 连命令行工具一起编，`-Dist` 是发版用的完整优化构建，`-Test` 在构建后运行测试。
- 开发文档从 [docs/README.md](docs/README.md) 进入；用 AI 编码助手协作时的约定写在 [AGENTS.md](AGENTS.md)。

## 贡献指南
见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 参考内容
- [osu!lazer](https://github.com/ppy/osu) 与 [osu-framework](https://github.com/ppy/osu-framework)（MIT）：lazer 渲染模式的移植源，也是 mania 判定规则的官方旁证。
- [YAVSRG → prelude](https://github.com/YAVSRG/YAVSRG)（MIT）：stable mania 判定窗口与打分引擎的移植源，以及用真实回放对账的方法。
- [rplpa](https://github.com/Wieku/rplpa)（MIT）：`.osr` 二进制格式的解析参考。
- [osu-skin-configurator](https://github.com/Sisurtic/osu-skin-configurator)（MIT）：应用骨架、Tauri 布局和 skin.ini 解析。
- [osu! skinning wiki](https://osu.ppy.sh/wiki/en/Skinning/skin.ini)：skin.ini `[Mania]` 段的规格与皮肤元素的回退规则。
- [danser-go](https://github.com/Wieku/danser-go)、[interlude](https://github.com/YAVSRG/YAVSRG)（GPL，只作架构与渲染的教材，未使用其代码）。
- [mania-hub](https://github.com/aleju03/mania-hub)（无 license，只参考公开思路）：卷速还原公式。
- [osumania_map_analyser](https://github.com/LeoBlackMT/osumania_map_analyser)（MIT）：文档结构与 README 骨架的参考，未使用其代码。

## 许可
本项目按 [MIT 许可](LICENSE) 发布，移植来源的版权声明和随包分发的字体、FFmpeg 的许可见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

lazer 渲染模式用到的贴图、音效和字体（osu-resources，CC-BY-NC 4.0）只在运行时从你本机的 osu!lazer 读取，不包含在本仓库和发布包里。
