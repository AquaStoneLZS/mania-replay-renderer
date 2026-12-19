# mania回放渲染器（Mania Replay Renderer）

给 osu!mania 玩家的"即开即用"离线回放渲染器：拖入 `.osr` 回放、选好皮肤，直接导出 MP4 视频，不用打开游戏录屏。

An offline replay renderer for osu!mania: drop in a `.osr` replay, pick a skin and export an MP4 — no screen recording needed. Windows only; the UI is available in Chinese and English.

> 这是非官方的社区工具，与 ppy Pty Ltd（osu! 的开发者）无关。

## 功能

- 读取 osu! stable 与 osu!lazer 的回放，自动按谱面 MD5 在本机 stable 与 lazer 的谱面库里配对谱面。
- 按 stable 与 lazer 的规则重新判定与计分（ScoreV1 / ScoreV2 / lazer），支持 DT、HT、HR、EZ、Mirror 等 mod。
- stable 渲染模式：完整的皮肤回退链、多帧动画与光效、SV 变速、HUD、选曲片头和结算画面。
- osu!lazer 渲染模式（实验性）：按 lazer 的规则绘制选曲、加载、游玩与结算，素材从本机安装的 osu!lazer 读取。
- GPU 预览与导出共用同一条渲染代码，预览画面就是成片画面。
- 硬件编码导出（NVENC / AMF / QSV，没有时用 Windows 自带编码器），1080p / 720p，最高 240 fps。

## 下载与运行

1. 从 GitHub Releases 下载 `mania-replay-renderer-v<版本>.zip`，**完整解压**后运行 `mania-replay-renderer.exe`；`tools` 文件夹要和 exe 放在同一目录。
2. 需要 Windows 10/11 x64 和 WebView2 运行时（Windows 11 与近年更新过的 Windows 10 已自带）。
3. 建议本机装有 osu!（stable）并启动过一次；没有 stable 也能用，谱面会去导入的谱面包和本机 osu!lazer 里找；这时 stable 渲染模式只有内置默认皮肤，lazer 模式照常使用 lazer 的皮肤。

压缩包里附有更详细的 [使用说明](docs/release/使用说明.txt)。各版本的变化见 [CHANGELOG.md](CHANGELOG.md)。

## 打开回放

拖入 `.osr` 后，按回放里的谱面 MD5 依次查找 osu! stable 的 `osu!.db`、导入的谱面包和本机 osu!lazer 的谱面库。lazer 谱面的音频、背景和同包难度都从 lazer 的文件库只读取用。
没装 osu! stable 也能打开和导出回放，这时 stable 渲染模式只有内置默认皮肤（lazer 模式不受影响）。

## lazer 模式和皮肤

「设置 → 高级 → 渲染模式」可选 osu!lazer，需要本机装有 osu!lazer。游玩画面已按 lazer 的舞台布局与滚动绘制，并读取本机 lazer 的卷速等设置。Triangles、Argon 与 Legacy 皮肤的轨道元素、打击光和判定字都已按 lazer 画出。Legacy、Triangles、Argon 和 Argon Pro 皮肤可显示分数、准确率、连击、血条、歌曲进度和击打误差。Triangles 和 Argon 系列还可显示按键计数、歌曲密度图与实时 PP。游玩排行榜可读本机 lazer 的本地成绩，并显示当前回放的换位动画。游玩从 lazer 的起点开始，跳过前奏落在首个物件前 3 秒，画面上显示 lazer 的跳过按钮并在跳过时播放其确认音，休息段显示倒计时、当前准确率与评级，谱面要求时加上下黑边。回放时右上显示 mod 图标，顶部滚动 "Watching … play … on …"。低血量时屏幕两侧泛红，HUD 按 lazer 的显示模式淡入或隐藏。背景按 lazer 的压暗、模糊与休息时提亮显示，界面文字跟随 lazer 的语言。音轨按回放记录的倍率与"调整音高"设置变速或变调（NC、DC 也可播放），并按 lazer 的规则与音量播放打击音、NC 节拍音和喷泉音效，偏移默认跟随 lazer 的设置。

lazer 模式已有选曲、加载和结算画面，并带界面音效。选曲场景生成失败时回退到 stable 选曲画面。

这时皮肤页单独保存一份 lazer 模式的皮肤栈，没改过时跟随 lazer 当前用的皮肤。可选的皮肤包括 lazer 内置的五款皮肤、lazer 里已装的皮肤、在 lazer 模式下导入的皮肤，以及 stable 的皮肤文件夹。stable 文件夹第一次启用时按 lazer 的规则导入。栈下面由 lazer 按自己的规则补上 Classic 和 Triangles。
lazer 模式下导入的 `.osk` 和 stable 皮肤文件夹，按 lazer 的规则命名、去重并改写 skin.ini，存进本应用的数据目录。lazer 自己的数据只读，不会写入。

## 导出视频

打开回放后，点底栏的「导出 MP4」按钮，先在导出设置里选分辨率（1080p / 720p）、帧率（30 / 60 / 120 / 144 / 240）和视频码率（8 / 12 / 20 / 40 Mbps 或自定义 1–200 的整数），再选保存位置即开始导出；设置会记住上次的选择。导出沿用预览当前的皮肤、计分模式、判定条、背景暗化、轨道位置、全局偏移、单曲偏移、流速和本次录下的选曲动作。首尾没有 note 的纯音乐段按下方规则裁掉。

码率下方的「全力模式」首次默认关闭，之后记住上次选择。开启后，GPU 在传帧前把画面转成编码器需要的 NV12，减少 62.5% 的传输量，并让渲染和传帧并行。若 GPU 转色管线验证失败，仍会并行传输原始 RGBA。实际提速取决于硬件和场景，可能增加功耗并产生轻微色差。不改变预览、帧率、码率或音轨。

默认文件名取回放文件名，默认位置为上次导出的目录，首次为系统「视频」文件夹。导出时窗口被进度层遮住，可随时取消；导出中关闭窗口会先取消并清理临时文件再退出。完成后可直接打开所在文件夹。
Auto 谱面预览暂不支持导出。

### 偏移与流速

- 「设置 → 高级 → 全局偏移」默认读取当前 Windows 用户的 osu! stable 设置。手调范围为 ±300 ms，手调值随渲染器设置保存，点「跟随 osu!」恢复自动读取。
- 「设置 → 谱面 → 单曲偏移」在回放从 `osu!.db` 配到谱面时读取单曲偏移。手调范围为 ±1000 ms，手调值在当前谱面内有效，重新导入时重新读取自动值。
- 全局偏移为正时，音符相对音乐更早到达。单曲偏移为正时，音符相对音乐更晚到达。两者只调整原曲的播放位置。判定仍读取回放原时间轴。 [osu 官方 wiki 的偏移说明](https://osu.ppy.sh/wiki/en/Offset)
- 点预览底部的「流速」调整音符的下落速度（1–40），可随时恢复回放原值。直接打开谱面时，恢复到 Auto 的默认流速。

### 片头与判定条

- 在时间轴上点击最左侧的「选曲」段。点击曲包标题展开或收起，点击难度行或使用滚轮、上下键浏览难度。回车也能展开或收起。选曲操作按播放头时间记入本次回放，回拖后编辑会替换后续动作。片头结束时自动选回与回放配对的难度。
- 播放片头时，按配对谱面的 `PreviewTime` 从原速歌曲开始试听。没有有效试听点时从歌曲约 40% 处起播。进入游玩时定位到回放的游玩起点。
- 抽屉「播放 → 判定条」可选 UR 条、判定色条或关闭，并调整大小。GPU 预览和导出使用同一绘制。UR 条左早右晚，色条按判定顺序显示最近的结果。stable 模式的进度条样式可在回放面板选择：饼状（默认）、右上横条、右下横条、底部横条。
- 打开回放时，计分模式自动跟随回放本身：stable 回放带 ScoreV2 时为 V2，lazer 回放为 Lazer，其余为 V1。抽屉「播放 → 计分模式」只用来给当前回放换规则重判，下次打开回放不会沿用。
- 回放里的 mod 会自动识别并作用于判定：DT/NC/HT 改播放速率，HR/EZ 缩放判定窗口，Mirror 把谱面左右翻转（预览、导出和 `replay-check` 一致）。信息栏列出识别到的 mod；游玩画面右上与结算页按 stable 的顺序画 mod 图标，皮肤没有 `selection-mod-*` 图标时画缩写徽章。

### 场景字体

- 「设置 → 高级 → 场景字体」选择选曲页、游玩内排行榜和结算页文字用的字体，列出本机已安装的全部字体，默认 Segoe UI。文字按 stable 的排版规则摆放，换成 stable 原版字体 Aller 后与游戏里一致。
- Aller 不随软件分发。请自行下载 Aller（Regular、Light、Bold 三个文件），点「导入字体文件」导入后在列表里选择。导入的字体复制到应用数据目录，缺少游戏用的比例数字时会提示。
- 导出命令行用 `--font <字体家族>`，导入过的字体再加 `--font-dir <字体目录>`。

## 命令行导出

命令行工具 `export-replay`、`render-frame` 不在发布包里，需要从源码构建（`build-all.cmd -Tools`）。

```powershell
export-replay "<回放.osr>" "<皮肤目录>" "<输出.mp4>" --osu "<osu! 安装目录>"
```

默认按回放里的谱面 MD5 从 `osu!.db` 定位谱面，找不到时再查本机 osu!lazer 的谱面库。也可传 `--chart "<谱面.osu>"`，命令会校验它与回放是否配对。
计分默认 `v1`，可用 `--score-mode v2|lazer` 切换。`render-frame --replay … --score-mode …` 使用同一条 GPU 管线抓单帧。
渲染模式默认 `stable`。`--render-mode lazer` 使用和预览相同的 lazer 场景与皮肤规则，包括选曲、加载、游玩和结算。

`export-replay` 可用 `--score-meter error|colour|off` 与 `--score-meter-size <0.5..5>` 设置判定条；`--progress-bar pie|topright|bottomright|bottom` 选择 stable 进度条样式（饼状为默认，另三种为横条）。可用 `--intro-actions <JSON 文件>` 指定片头操作。文件内容为按时间排序的数组，每项包含片头内的 `timeMs`、从零开始的难度行号 `row` 和展开状态 `expanded`。

stable 模式下，抽屉的「播放 → 背景暗化」默认 100%，会记住上次设置。`export-replay` 和 `render-frame` 可用 `--bg-brightness` 指定游玩背景亮度，`0` 为全暗（默认），`1` 为全亮。
轨道位置默认跟随皮肤。两者都可用 `--stage center --stage-pan <osu 单位>` 改为居中后平移，与抽屉「播放」页的手动轨道位置一致；只给 `--stage-pan` 时按居中处理。

默认导出 1080p60、H.264 12 Mbps，可用 `--resolution 1080p|720p`、`--fps <1–240>`、`--bitrate <1–200 Mbps>` 改动。CLI 加 `--full-power` 启用全力模式，不读取界面的开关。画面一律按 1080p 渲染，720p 由 FFmpeg 缩小输出。音频为双声道 AAC-LC 48 kHz 192 kbps。
stable 模式的片头在第 4200 个谱面毫秒确认选曲，选曲界面在游玩画面上退场 1 秒。首个 note 很早时，会在原曲起播前铺开轨道，留出至少 1800 谱面毫秒。谱面要求更长的 `AudioLeadIn` 时按谱面设置。原曲从 0 ms 起播。皮肤带有确认音时在确认帧播放。谱面启用倒计时且前奏足够时，按拍点播倒计时。

stable 模式的游玩段到最后一个 note 离开画面后 1 秒结束，这 1 秒内歌曲先结束则取歌曲结尾。`--keep-music-edges` 保留余下的歌曲。曲中的长休息段不裁。

stable 结算占 6500 谱面毫秒。掌声在结算开始后 337 谱面毫秒起播，歌曲在前 300 谱面毫秒内线性降到 70% 音量，结算段结束时停止。使用 lazer 结算画面时，结算占 6500 真实毫秒，歌曲保持原有音量，播到歌曲或结算段结束。
DT 和 HT 的歌曲在预览和导出中都变速不变调，掌声原速播放。osu!lazer 渲染模式按回放记录的倍率与"调整音高"设置播放，NC 和 DC 也能播放；stable 渲染模式下 NC 升调、DC 降调，NC 另用皮肤的 nightcore 音效加鼓点。Random（RD）回放打开时提示不支持。
DT 和 HT 改变谱面时间推进的快慢。同一个流速设置下，note 每秒下落的距离相同，谱面本身的 SV 变化仍会影响落速。

导出程序从自身所在目录的 `tools/ffmpeg/ffmpeg.exe` 读取编码器，开发时可用 `--ffmpeg "<ffmpeg.exe>"` 指定路径。
进度显示在终端，按 Ctrl+C 取消。成品在编码完成后写入指定路径。

## 从源码构建

需要 Windows x64、Rust（stable-x86_64-pc-windows-msvc）、[wasm-pack](https://rustwasm.github.io/wasm-pack/) 和 WebView2 运行时；不需要 Node.js 和 tauri-cli。

```powershell
.\build-all.cmd
```

本地构建时，把自编 LGPL 版的 `ffmpeg.exe` 和 `LICENSE.txt` 放入仓库的 `tools/ffmpeg/`。`ffprobe.exe` 仅用于开发验收，不会随包分发。`build-all.cmd` 把构建产物放在 `temp/build-latest/`，Cargo 缓存保留在 `temp/build-cache/` 供下次增量编译。日常构建默认不做跨 crate 的 LTO、只编主程序，`-Tools` 连同开发 CLI 一起编，`-Dist` 是发版用的完整优化构建；`package-release.cmd` 只打包 `-Dist` 产物，并用 UPX 压缩发布包里的主程序副本。可用 `build-all.cmd -Test` 在发布前运行测试。[FFmpeg 复建与 UPX 准备](docs/dev/toolchain.md)

## 参与开发

- 开发文档的入口是 [docs/README.md](docs/README.md)：计划、待办、设计规格和踩过的坑都在 `docs/dev/`。
- 判定逻辑的正确性以对账为准：重判真实回放，与 `.osr` 头里记录的成绩逐项对比（`replay-check`）。
- 移植代码只从已核实的 MIT 来源搬；第三方依赖另行核对许可并登记。参考仓库的许可红线见 [docs/reference/sources.md](docs/reference/sources.md)。
- 用 AI 编码助手协作时的约定写在 [AGENTS.md](AGENTS.md)。

## 许可与致谢

本项目按 [MIT 许可](LICENSE) 发布。

判定与打分移植自 [YAVSRG/prelude](https://github.com/YAVSRG/YAVSRG)，`.osr` 解析参考 [rplpa](https://github.com/Wieku/rplpa)，应用骨架来自 [osu-skin-configurator](https://github.com/Sisurtic/osu-skin-configurator)，lazer 渲染模式移植自 [osu!lazer](https://github.com/ppy/osu) 与 [osu-framework](https://github.com/ppy/osu-framework)。它们的版权声明以及随包分发的字体、FFmpeg 的许可见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

lazer 模式用到的贴图、音效和字体（osu-resources，CC-BY-NC 4.0）只在运行时从你本机的 osu!lazer 读取，不包含在本仓库和发布包里。
