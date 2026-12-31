# 命令行工具

> 给开发者和 AI 编码助手看：四个命令行工具的用途和参数。它们不在发布包里，用 `build-all.cmd -Tools` 编出，产物在 `temp/build-latest/`。

## 从回放到成片

在仓库根目录用 PowerShell 运行。示例中的 `play.osr`、`map.osu` 和 `skin` 分别代表回放、录制时的谱面和皮肤目录。实际路径可以包含空格。将谱面音频留在原位置。

```powershell
.\build-all.cmd -Tools
.\temp\build-latest\replay-check.exe --songs ".\testdata\songs" --score-mode v1 --hub-max ".\testdata\play.osr"
.\temp\build-latest\export-replay.exe ".\testdata\play.osr" ".\testdata\skin" ".\temp\video.mp4" --chart ".\testdata\songs\map.osu" --score-mode v1
```

桌面版默认使用回放原有的计分模式。命令行默认使用 V1，核对 ScoreV2 或 lazer 成绩需显式指定 `--score-mode v2` 或 `--score-mode lazer`。画面风格由 `--render-mode` 单独决定。桌面版的补谱弹窗和临时曲包管理不在命令行中运行，使用 `--chart` 时请给出解包后的 `.osu` 文件。

两个渲染工具的 stable 场景文字默认优先使用本机 osu!stable 的 Aller。`--font` 可指定系统或 `--font-dir` 中的字体家族，例如 `--font "Segoe UI"`。指定字体不可用时按[自动选择规则](rendering.md#stable-场景字体)回退。默认皮肤来源控制贴图和 stable 默认打击音，不影响字体。

## export-replay：导出视频

```
export-replay <回放.osr | 谱面.osu> <皮肤目录> <输出.mp4> [选项]
```

给谱面时导出它的 Auto 演奏。`<皮肤目录>` 是皮肤栈，自上而下用 `;` 分隔。回放的谱面默认按 MD5 在 `osu!.db` 里定位，找不到再查本机 lazer。常用选项：

| 选项 | 作用 |
|---|---|
| `--osu <目录>` | osu! 安装目录 |
| `--chart <谱面.osu>` | 直接指定回放的谱面 |
| `--rate <0.5..2>` | Auto 演奏的倍率，默认 1；回放的倍率取自它的 mod |
| `--ffmpeg <路径>` | 指定 `ffmpeg.exe`，默认在程序同目录的 `tools/ffmpeg/` |
| `--render-mode stable\|lazer` | 渲染模式，默认 `stable` |
| `--stable-skin-source auto\|builtin` | 默认 `auto` 优先使用本机 stable 贴图，`builtin` 用绿色内置皮肤补图。自定义皮肤始终优先 |
| `--master-volume <0..1>` | 主音量，0 表示整个成片静音。三级音量按项跟随当前模式的客户端，无法读取时主音量为 0.5 |
| `--music-volume <0..1>` | 音乐音量，无法读取时为 1。0 仍保留游玩音效 |
| `--effect-volume <0..1>` | 效果音量，控制打击音、背景采样、NC 鼓点、掌声等。无法读取时为 0.25 |
| `--no-stable-beatmap-hitsounds` | 跳过谱面打击音和 Key 音，沿皮肤栈取音。仍会自动播放谱面内嵌的 `Sample`。只有 `auto` 会尝试本机 stable 默认音 |
| `--texture-mode hd\|sd\|sd-strict` | 默认 `hd` 优先高清图，`sd` 优先普通图且允许高清图回退。`sd-strict` 用于复现 stable 的 SD 模式，忽略外置皮肤的高清图。选图与分辨率无关 |
| `--score-mode v1\|v2\|lazer` | 计分模式，默认 `v1` |
| `--resolution WIDTHxHEIGHT`、`--fps <1..240>`、`--bitrate <1..200>` | 使用[预设分辨率](export.md)，如 `1024x768`、`1920x1200`。16:9 也支持 `720p`、`1080p`、`1440p`、`2160p`。默认 1080p60、12 Mbps，各规格按输出尺寸直接渲染 |
| `--supersample` | 输出高度低于 1080 像素时按同画幅渲染 1080 高的画面，再用 Lanczos 缩小。更高的分辨率忽略此选项 |
| `--full-power` | 全力模式 |
| `--score-meter error\|colour\|off`、`--score-meter-size <0.5..5>` | 判定条 |
| `--progress-bar pie\|topright\|bottomright\|bottom`、`--no-scoreboard` | 进度条、游玩内排行榜 |
| `--stage skin\|center`、`--stage-pan <osu 单位>` | 舞台位置：跟随皮肤，或居中后平移 |
| `--bg-brightness <0..1>` | 游玩背景亮度，`0` 全暗，`1` 全亮。省略时 stable 默认全暗，lazer 跟随本机设置 |
| `--skip follow\|off\|<秒>` | 前奏跳过：跟随回放、不跳、游玩开始后第 N 秒点击 |
| `--intro-actions <json>` | 片头动作 |
| `--keep-music-edges` | 带上游玩段之后剩余的歌曲 |
| `--font <字体>`、`--font-dir <目录>` | 场景字体 |

进度打印在终端，Ctrl+C 取消。

## render-frame：渲染单帧

```
render-frame <谱面.osu> <皮肤目录> <键数> <时刻 ms> <输出.png> [选项]
```

取帧时刻为谱面绝对毫秒，可为负数或小数。按成片帧号取样时，需先按[时间轴](export.md#时间轴与精确定位)换算倍率、片头和跳过区间。GPU 路径与预览、导出共用场景分段和时间精度。CPU 路径仅画游玩。

| 选项 | 作用 |
|---|---|
| `--replay <回放.osr>` | 先判这条回放：命中的音符消失，按住的长条身钉在判定线上 |
| `--auto` | 用合成的 Auto 按键流代替回放；与 `--replay`、`--scroll-from-replay` 互斥 |
| `--rate <倍率>` | `--auto` 的倍率；回放的倍率取自它的 mod |
| `--speed <单位/ms>`、`--scroll-from-replay` | 卷速：直接给，或从回放里的卷速标记还原 |
| `--width`、`--height` | 输出尺寸，默认 1920 × 1080。配 `--gpu` 时，16:9、16:10 和 4:3 按对应画幅布局。所有[预设分辨率](export.md)按输出尺寸直接渲染，其余诊断尺寸从高 1080 的帧缩放 |
| `--stage skin`、`--stage-pan <osu 单位>` | 舞台位置 |
| `--stable-skin-source auto\|builtin` | 默认 `auto` 优先使用本机 stable 贴图，`builtin` 用绿色内置皮肤补图。自定义皮肤始终优先 |
| `--texture-mode hd\|sd\|sd-strict` | 皮肤贴图选择规则同 `export-replay`，默认 `hd` |
| `--gpu` | 走 GPU 管线 |
| `--state-json <文件>` | 配合 GPU 取帧保存判定、分数、连击和排名等状态。选曲时返回尚未游玩的状态 |
| `--score-mode v1\|v2\|lazer`、`--render-mode stable\|lazer` | 计分模式、渲染模式 |
| `--bg-brightness <0..1>` | 游玩背景亮度，`0` 全暗，`1` 全亮。省略时 stable 默认全暗，lazer 跟随本机设置 |
| `--lazer-skin <id>` | lazer 模式的皮肤栈，`lazer:<guid>` 用 `;` 分隔；不给就用 lazer 的当前皮肤 |
| `--font <字体>`、`--font-dir <目录>` | 场景字体 |
| `--intro-actions <json>` | 片头动作 |
| `--bench <次数>` | 渲染多帧量性能（次数 ≥ 2） |

## replay-check：对账

```
replay-check [--songs <谱面目录>] [--score-mode v1|v2|lazer] [--hub-max] [--dump-grades] <回放.osr> ...
```

对每条 `.osr`：解析，按谱面 MD5 在谱面目录（默认 `testdata/songs`）里自动找到谱面，重判一遍，再和 `.osr` 头里记录的六档计数逐项比。

| 结论 | 含义 |
|---|---|
| `PASS` | 六档全部一致 |
| `PASS*` | 倍率不为 1，且只有 300g / 300 两档不同 |
| `FAIL` | 其它判定差异 |

- `--score-mode` 换计分规则；lazer 模式下会先打印分配前的六档 `raw` 和估算调整的尾判数。
- 批次末尾的 `exact` 只统计成功完成重判的回放。`checked` 是分母，`counts`、`score`、`max_combo` 分别统计六档、整数总分、最高连击完全一致的份数，`all` 要求三项同时一致。`PASS*` 不算六档完全一致。分数和连击差异不改变原有退出码。
- `--hub-max` 额外打印长条、持续连击、掉落和最大连击的统计。核对完整成绩时，以 `exact` 行的 `all` 为准。
- `--dump-grades` 打印逐事件的判定序列。`K` 为 V1 长条持续连击，`B` 为重复断连，两者都用 255 表示没有独立判定。
- `--sweep-od` 把 OD 从 0 扫到 10，看哪个 OD 能复现 stable 记录的结果。
- `--skip-check <HitPosition>` 核对前奏跳过的落点：拿回放里记录的跳转时刻和渲染器按谱面算出的落点比，要给皮肤的 `HitPosition`。
- 退出码：正常对账时，0 表示全部 `PASS` 或 `PASS*`，1 表示有 `FAIL` 或出错，2 表示用法错误。`--skip-check` 单独核对跳过时机，不输出 `exact`，跳过按钮或落点不一致时返回 1。

## skin-check：皮肤报告

```
skin-check <皮肤目录|builtin|stack> <键数>
```

加载一个皮肤目录，打印解析出的布局和每个元素找到与否。`builtin` 只查内置默认皮肤；用 `;` 分隔的列表按皮肤栈查，内置默认皮肤垫底，找到的元素标明来自第几层。退出码：0 = 加载成功，1 = 加载出错，2 = 用法错误。

---

[返回文档索引](../README.md)
