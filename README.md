# mania回放渲染器（Mania Replay Renderer）
**[English](README_EN.md) | 中文**

本仓库是一个纯 AI 打造的 osu!mania 离线回放渲染器。拖入 `.osr` 回放、选好皮肤，直接导出 MP4，不用打开游戏录屏。支持 osu!stable 与 osu!lazer 的回放，画面风格和计分规则可以分开选。仅支持 Windows，界面有中文和英文。

> 非官方的社区工具，与 ppy Pty Ltd（osu! 的开发者）无关。

## 主要特性
- **两个版本的回放**：读取 osu!stable 与 osu!lazer 的回放，按谱面 MD5 自动在本机的 stable 和 lazer 谱面库里配对谱面，也认已导入的谱面包和外部只读目录。
- **重新判定与计分**：按 stable 或 lazer 的规则重判（ScoreV1 / ScoreV2 / lazer），支持 DT、NC、HT、DC、HR、EZ、Mirror、Random 等 mod。
- **stable 渲染模式**：皮肤的逐元素回退链、多帧动画与光效、SV 变速、HUD、选曲片头和结算画面。
- **lazer 渲染模式**使用本机安装的 osu!lazer 素材绘制选曲、加载、游玩和结算（实验性）。自定义 HUD 支持按键时长条以及普通版和 Argon 版判定计数器。
- **皮肤自由**　支持皮肤文件夹和 `.osk`，可叠加多套皮肤。stable 模式优先从本机客户端补齐缺失的贴图，内置皮肤提供保底。
- **预览即所得**　GPU 预览和导出共用绘制逻辑。拖动时间轴就能检查画面，游玩段也可切换到 CPU 预览。
- **硬件编码导出**：NVENC / AMF / QSV，支持 16:9、16:10 和 4:3，最高 240 fps。
- **导出队列**：导出时可以接着加任务，按顺序逐个完成。没有回放的谱面也能导出 Auto 演奏。
- **最近回放**：启动页列出本机 stable 与 lazer 的 mania 本地回放，可按谱面分组、筛选和搜索。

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

## 快速开始
1. 从 [Releases](https://github.com/AquaStoneLZS/mania-replay-renderer/releases/latest) 下载 `mania-replay-renderer-v<版本>.zip`，**完整解压**后运行 `mania-replay-renderer.exe`。`tools` 文件夹要和 exe 放在同一目录。
2. 需要 Windows 10 / 11 x64 和 WebView2 运行时。导出视频需要可用的 GPU。
3. 已安装游戏时，先运行一次以建立谱面库。没有安装游戏也可以导入谱面，使用 stable 画面和内置皮肤。lazer 画面需要本机安装 osu!lazer。
4. 把 `.osr` 拖进窗口，或在启动页的回放列表里点选一条回放。未找到目录时，点「重新检测」或手动选择文件夹。stable 选含 `osu!.exe` 或 `osu!.db` 的安装目录，lazer 选含 `client.realm` 的数据目录。也可以在「设置 → 资源库」中更改。
5. 鼠标移到右边缘，在「快捷调整」里换肤、调流速和单曲偏移。换肤只替换最上层，叠加顺序在「设置 → 皮肤」中管理。预览和导出默认跟随当前渲染模式对应的 osu! 游玩画幅，识别失败时使用 16:9。可在「设置 → 画面」固定为 16:9、4:3 或 16:10。关闭设置后拖动时间轴预览。点底栏的「导出 MP4」，选分辨率、帧率、码率和保存位置。
6. 更细的用法（导出设置、偏移、判定条、场景字体、命令行参数）见[使用说明](docs/release/使用说明.txt)。各版本的变化见[更新记录](https://github.com/AquaStoneLZS/mania-replay-renderer/releases)。

输入框聚焦时，播放快捷键暂停响应。

| 操作 | 方法 |
|---|---|
| 播放 / 暂停 | `Space` |
| 快退 / 快进 | `←` / `→`（±5 秒），加 `Shift` 为 ±1 秒 |
| 跳到游玩起点 / 结算段 | `Home` / `End` |
| 打开 / 关闭设置 | `Ctrl+O` |
| 显示 / 隐藏全部悬浮窗 | `Shift+Tab` |
| 显示 / 隐藏游玩内排行榜 | `Tab`（GPU 预览游玩段） |
| 切换 GPU / CPU 渲染 | `G` |
| 显示 / 隐藏性能信息 | `D` |
| 搜索回放 | `Ctrl+F`，或在启动页直接打字 |
| 关闭当前面板（设置中有搜索词时，先清空搜索） | `Esc` |

## 注意事项

- stable 画面支持上卷皮肤，也会根据回放还原 HD、FI 和 FL 遮罩。遮罩的渐变和过渡时间为近似值。
- **音量**。在「设置 → 音频」中分别调整主音量、音乐音量和效果音量。三项默认跟随对应客户端，读不到时分别使用 50%、100%、25%。底部滑块调节主音量，影响预览和导出。临时静音按钮只影响预览。
- **打击音和 Key 音**。两种画面都支持皮肤、谱面和音符指定的 Key 音。stable 可关闭「使用谱面打击音」改用皮肤音，lazer 沿用本机设置。谱面 `[Events]` 中的 `Sample` 会按谱面时间自动播放，不用按键，也不受该开关影响。要只听歌曲，把效果音量调到 0%。两种画面都不会额外叠加机械键盘声。
1. **打不开或直接退出**：多半是缺 WebView2 运行时，请先安装微软的 WebView2 Evergreen 引导程序。
2. **导出不可用**：确认压缩包是完整解压的，`tools\ffmpeg` 和 exe 在同一目录。
3. **lazer 渲染模式不可用**：需要本机装有 osu!lazer，没装时程序会退回 stable 模式并提示。
4. **没有硬件编码器**：程序会尝试 Windows 自带的 Media Foundation 编码器。若所有编码器都不可用，请降低分辨率或帧率，并检查显卡驱动。
5. **判定和分数**会根据谱面和回放按键重新计算。在同一批真实回放中，六档判定、总分和最高连击都与原成绩一致的有 15,360 / 15,606 份 stable V1 和 242 / 242 份 ScoreV2。部分长条、补按和判定窗口边界仍有偏差。对照原成绩时，请在「快捷调整 → 更多回放选项」选择录制时的计分模式。详见[对账结果与限制](docs/dev/judging.md#长条对账基准与限制)。
6. **暂不支持**：故事板画面、独立 `.osb` 文件的音效和背景视频；没有随机种子的 Random（RD）回放，以及同时开了 Mirror 的 stable RD 回放（打开时会提示）。
7. **反馈问题**欢迎提 issue，写明 Windows 版本、显卡、osu! 版本（stable / lazer）、渲染模式和复现步骤，并附上「设置 → 性能与诊断 → 复制诊断信息」的内容（发布前看一遍，文件名里可能带玩家名）。回放、谱面和皮肤是个人数据，请不要提交进仓库。提交 PR 前请先读[贡献指南](CONTRIBUTING.md)。

## 设置说明
按 `Ctrl+O` 打开设置，滚动浏览全部八个分区，或点左侧图标直接跳转。也可以直接输入关键词，例如搜「偏移」就能同时找到单曲偏移和全局偏移。各项设置的详细说明见[使用说明](docs/release/使用说明.txt)。

升级时把新版完整解压到新目录即可，设置和默认资源库保存在 `%LOCALAPPDATA%\com.osr.replay-renderer`。删除该目录前请备份需要保留的谱面和皮肤。

「设置 → 皮肤 → 默认皮肤来源」默认选「自动（优先 osu!stable）」。选曲、游玩和结算先用你启用的皮肤，再从本机 osu!stable 补图。没有安装 stable 或某张图不可用时，会用程序内置的绿色皮肤补齐。喜欢原来的配色可以选「渲染器内置（绿色）」。这个选项不影响 lazer。

stable 选曲片头会读取本机的语言、原语言显示和键数分组设置。同一曲包的难度共用一张缩略图，游玩时仍用各自的背景。难度旁的评级取自本机谱面库，部分皮肤的评级图会盖住钢琴图标。「设置 → 玩家资料」可选填全球排名，留空就隐藏，程序不会联网查询排名。

lazer 画面跟随本机 osu!lazer 的新版结算页开关。开启后，GPU 预览和导出支持 Argon、Argon Pro、Triangles 和 Legacy 的默认首屏。使用自定义 `Results.json` 时会回退到旧版结算。

「设置 → 性能与诊断 → 预览分辨率」只影响预览。预览卡顿时可调低至 720 或 540 像素高，仍可导出 4K 视频。「设置 → 皮肤 → 皮肤贴图」默认跟随 osu!，也可手动选高清（HD）或普通（SD）。

**设置 → 性能与诊断 → 预览显存与内存** 显示预览资源的估算值。驱动缓存、窗口合成和导出任务不在统计范围内。

视频默认按所选分辨率直接渲染，保留预览的贴图模式。即使只改过皮肤里的 `@2x` 图片，也可以用高清贴图导出原生 720p。在导出窗口展开「高级选项」可开关全力模式、临时更换贴图模式，或为低于 1080 像素高的视频开启超采样。

「设置 → 画面 → 轨道颜色 (RGBA)」默认跟随当前皮肤。可统一调色，也可以按轨道编号单独改颜色和不透明度。osu!stable 和 osu!lazer 共用手动配色，4K、7K 等键数分别记忆逐轨配色。想透出谱面背景时，请把「快捷调整」中的「背景暗化」调到 100% 以下。设置只保存在渲染器里，预览和导出都会生效。

## 命令行导出
命令行工具需从源码构建，发布包只提供桌面程序和导出所需的 FFmpeg。以下示例从仓库根目录运行，使用配套谱面和指定的皮肤目录。

```powershell
.\build-all.cmd -Tools
.\temp\build-latest\export-replay.exe ".\play.osr" ".\skin" ".\video.mp4" --chart ".\map.osu" --score-mode v1
```

将第一个参数换成 `.osu` 并去掉 `--chart` 即可导出 Auto，倍率用 `--rate` 调整。回放未指定 `--chart` 时，默认按 MD5 从 `osu!.db` 定位谱面，找不到时再查本机 osu!lazer。

| 参数 | 作用 |
|---|---|
| `--render-mode stable\|lazer` | 渲染模式，默认 `stable` |
| `--master-volume`、`--music-volume`、`--effect-volume` | 分别指定主音量、音乐和音效，取值 0～1。未指定的项跟随对应客户端 |
| `--no-stable-beatmap-hitsounds` | stable 逐键音改用皮肤打击音，保留自动播放的背景采样 |
| `--score-mode v1\|v2\|lazer` | 计分模式，默认 `v1` |
| `--resolution WIDTHxHEIGHT`、`--fps`、`--bitrate` | 支持[预设分辨率](docs/dev/export.md)，如 `1600x1200`、`1920x1200`。16:9 也可写 `720p`、`1080p`、`1440p` 或 `2160p`。默认 1080p60、H.264 12 Mbps |
| `--full-power` | 启用全力模式：GPU 侧转 NV12，减少传输量 |
| `--score-meter`、`--score-meter-size`、`--progress-bar` | 判定条与进度条样式 |
| `--stage center`、`--stage-pan` | 轨道位置：居中后平移 |
| `--bg-brightness` | 游玩背景亮度，`0` 全暗，`1` 全亮。省略时 stable 默认全暗，lazer 跟随本机游戏设置 |
| `--ffmpeg` | 指定 `ffmpeg.exe`，默认在程序同目录的 `tools/ffmpeg/` |

完整参数见 `export-replay --help` 或[命令行工具](docs/dev/cli.md)。进度显示在终端，Ctrl+C 取消。

## 隐私
- 回放、谱面和皮肤都在本机处理，不会上传，也不收集使用统计。
- 本工具只在检查更新时访问 GitHub。默认启动时自动检查，近期查过就会复用本机记录。可在「设置 → 关于」关闭自动检查，之后只有手动检查时才会联网。程序只提醒，不会自动下载安装。
- 运行日志保存在本工具数据目录的 `logs` 文件夹（只保留最近 5 个），同样不会上传。
- 本工具只读访问 osu!stable 的 `osu!.db` 和 `Data/r`，以及 osu!lazer 的 `client.realm` 和资源文件。
- 检测到 osu!stable 时，导入传统皮肤前可选择渲染器皮肤库或游戏的 `Skins` 目录。只有选择后者才会写入游戏目录。lazer 画面使用的导入副本和导入的字体保存在本工具的数据目录。

## 从源码构建
需要 Windows x64、Rust（stable-x86_64-pc-windows-msvc）、[wasm-pack](https://rustwasm.github.io/wasm-pack/) 和 WebView2 运行时。构建无需 Node.js 和 tauri-cli。运行前端测试需要 Node.js。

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
