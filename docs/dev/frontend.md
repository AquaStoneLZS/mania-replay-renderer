# 前端界面规格

> 给开发者和 AI 编码助手看：前端现状——布局、各悬浮窗的行为、交互约定、动效与音效、样式与代码约定。改界面行为时同步本文。章节编号被代码注释引用（`frontend.md §N`），不要改动。lazer 渲染模式的画面约定见 [lazer-mode.md](lazer-mode.md)。

技术形态：Tauri 2 + vanilla ES Modules，零构建、零框架（wasm-pack 是唯一的构建环节）。CSP 保持 `default-src 'self'`，字体本地打包。

## 1. 设计原则

1. **全出血播放器式布局**：预览画布占满窗口；所有界面部件都是平时隐藏的悬浮窗，靠触发区唤出。
2. **实用性优先**：播放器级交互完备（播放 / 暂停、跳转、音量、循环、快捷键）。没有倍速调节，回放按其 Mod 的倍率播放。
3. **预览与导出同一渲染**：界面调好的参数（皮肤、计分模式、判定条、轨道、偏移等）在导出时整体快照交给后端，成片与预览一致。
4. **每项设置只在一处**：谱面信息只读；边看边调的项放回放面板；调一次的项放设置面板。
5. **模块化**：原生 ES Modules。加一个功能 = 加一个自包含的模块文件夹 + 在 `main.js` 注册一行。
6. **多语言**：zh / EN 双语，zh-CN 为基准。

## 2. 设计 tokens（osu!lazer 色系）

全部定义在 `src/css/tokens.css`。背景各层按 lazer 源码 `osu.Game/Overlays/OverlayColourProvider.cs` 的 Pink 配色（hue 333）计算，移植在 `src-tauri/src/lazer_play/select/colours.rs`。

### 颜色

| token | 值 | 用途 |
|---|---|---|
| `--osu-accent` / `-dim` / `-pressed` | `#ff66aa` / `#cc5288` / `#993e66` | 强调：滑块走过部分、开关、主按钮、选中态 |
| `--osu-bg` / `--osu-surface` / `--osu-surface-hover` | `#1c1719` / `#2a2226` / `#382e32` | 最深层 / 面板 / 悬停面（lazer background6 / 5 / 4） |
| `--osu-text` / `--osu-text-muted` | `#ffffff` / `#b8a8b4` | 主文字 / 标签文字 |
| `--osu-border`（= `--lz-bg3`）/ `--lz-bg2` / `--lz-light1` | `#46393f` / `#54454c` / `#e0b8ca` | 描边、滑轨底 / 「+N」Mod 标签底 / 次要文字 |
| `--lz-panel` | `rgba(28,23,25,0.94)` | 悬浮窗底色 |
| `--osu-danger` / `--osu-success` | `#e1333f` / `#66cc66` | 失败 / 完成 |
| `--osu-rank-ss` / `--osu-rank-s` | `#e8e8f2` / `#ffd76e` | 回放列表的等第徽章 |
| `--judge-300/200/100/50` | 金 / 绿 / 蓝 / 灰 | 判定色条（300g 走 CSS 渐变，miss 复用 danger） |
| `--lz-shear` / `--lz-unshear` | `skewX(∓11.31deg)` | 斜切：lazer `OsuGame.SHEAR.X = 0.2` = atan(0.2) |

### 圆角与时长

| token | 值 | 用途 |
|---|---|---|
| `--radius-panel` / `--radius-control` / `--radius-chip` | 12px / 8px / 999px | 圆角（部分卡片硬编码 10px） |
| `--dur-fast` / `--dur-fade` / `--dur-slow` | 150 / 200 / 300 ms | 常规过渡 |
| `--ease-out` / `--dur-in` / `--dur-out` | OutQuint 曲线 / 320 ms / 180 ms | 悬浮窗与面板的进出场 |

### 字体

Inter，本地打包的 woff2（OFL），可变字重 400–600。标题与重要数字用 600，正文 400–500；全局等宽数字（`font-feature-settings: "tnum"`）；中文走系统字体。

### Mod 类别色

取 lazer 源码 `osu.Game/Graphics/OsuColour.cs` 的 `OsuColour.ForModType`：

| 类别 | token | 色值 |
|---|---|---|
| 降难度 | `--mod-reduction` | `#b2ff66` |
| 升难度 | `--mod-increase` | `#ff6666` |
| 转换 | `--mod-conversion` | `#8c66ff` |
| 自动 | `--mod-automation` | `#66ccff` |
| 趣味 | `--mod-fun` | `#ff66ab` |
| 系统 | `--mod-system` | `#ffcc22` |

查不到类别的用 `--mod-unknown`（灰）。标签渲「柔和」版：底色 = 类别色 16% 混最深层，描边 = 类别色 75% 混黑，文字 = 类别色 60% 混白。

### 基础部件

滑块（4px 轨道 + 胶囊滑块头，走过部分由 `core/range-fill.js` 维护的 `--fill` 着色）、开关（描边胶囊，开为实心）、分段按钮（计分模式）、下拉框、斜切按钮（`.lz-sheared` 外框 + `.lz-unshear` 内容）、分区标题 `.lz-section-title`、小标题 `.lz-subtitle`。

## 3. 布局：全屏画布与悬浮窗

画布区 `#stage` 铺满窗口。两张子画布（CPU 2d / GPU wgpu）用 `object-fit: contain` 做 16:9 letterbox，同一时刻只显示一张。界面部件全部悬浮：

| 部件 | 位置 | 什么时候出现 |
|---|---|---|
| 谱面信息 `#info-wedge` | 左上角斜切面板 | 面板外框外扩 40px 的触发区；会话加载完成后自动出现 3 秒 |
| 回放面板 `#replay-panel` | 右上角卡片 | 右缘 40px 触发区 |
| 播放栏 `#dock` | 底部通栏，高 `--dock-h`（64px） | 底部 150px 带状触发区 |
| 设置面板 `#drawer` | 左侧滑出，止于播放栏上沿 | ⚙ 或 Ctrl+O |
| 导出任务卡片 `#export-cards` | 右下角，播放栏上方，每个任务一张 | 加入导出队列后 |
| 新回放提示 `#recent-toast` | 右下角 | 会话中出现新回放时 |

**什么时候消失**

- 光标离开触发区即淡出；在触发区内静止 2.5 秒也淡出（每秒复查一次，兜住暂停状态）。
- 光标停在悬浮窗上、或键盘焦点（`:focus-visible`）在其中时，不消失。
- Shift+Tab 一键显示 / 隐藏全部。

**什么时候常驻**

- 设置面板打开、或正在拖动时间轴时，播放栏常驻。
- 回放面板的图钉可以钉住它（不持久化）。
- 设置面板打开时谱面信息不弹出（两者在同一角）。

**z 层级**（由低到高）：画布 0 → 空状态 4 → 舞台 HUD 5 → 结算 20 → 消息提示 25 → 悬浮控件 30 → 导出卡片 31 → 设置面板 32 → 导出对话框 40。

## 4. 谱面信息与消息提示

### 谱面信息（`features/info`）

- 第一行是来源：回放 · 玩家 · 游玩时间；Auto 会话显示 Auto 预览。
- 第二行是曲名、艺术家、键数徽章、难度名、BPM。
- 下方一行 Mod 标签。

### Mod 标签

- **取哪些**：回放取成绩里的 mod 缩写——lazer 回放保持其 JSON 顺序，其余取 `.osr` 的 mod 位。mod 位里 stable 的双人显示为 DS，CO 指 lazer 的 Cover。Auto 会话显示一个 AT 标签（倍率不是 1.0x 时带倍率）。
- **排序**：降难度 → 升难度 → 转换 → 自动 → 趣味 → 系统 → 未知。
- **摆放**：3 个及以上互相叠放，悬停展开；超过 5 个折成「+N」，悬停显示全名；没有 Mod 时整行不显示。
- 倍率 Mod（DT / NC / HT / DC）在缩写下带倍率。

### 消息提示（`#status`）

`store.status` 是唯一的自由文本出口，以顶部浮动提示短暂出现后自动消失：

| 类型 | 停留 |
|---|---|
| 常规 | 3.5 秒 |
| 错误、警告 | 8 秒（错误带红色描边） |
| 导入等长任务 | 30 秒 |

点击即关。「就绪」、GPU 档位这类例行消息不显示。皮肤缺元素的提示已移除。

## 5. 回放面板（边看边调）

| 项 | 形态 | 行为 |
|---|---|---|
| 流速 | 滑块 + 可输入数值 + 「恢复默认」 | 范围 1–40；stable 取整数，lazer 取 0.1 精度。手调只覆盖当前谱面；恢复默认回到会话自带的设置（lazer 会话 = 本机 lazer 的卷速设置） |
| 背景暗化 | 0–100% 滑块 | 作用于 stable 画面；lazer 模式的背景明暗与模糊跟随本机 lazer 设置 |
| 皮肤 | 显示当前生效的最上层皮肤 | 点击打开设置并切到皮肤分区 |
| 计分模式 | V1 / V2 / V3 分段按钮 | 换规则会重判当前回放（判定层与 HUD 在会话内重建），不落盘。打开回放时跟随回放本身：stable ScoreV2 回放 → V2，lazer 回放 → V3，其余 V1 |
| 判定条 | UR 条 / 判定色条 / 关闭 | 作用于 stable 画面；lazer 模式的 HUD 由 lazer 布局决定 |
| 进度条 | 饼状 / 右上 / 右下 / 底部横条 | 同上 |

右上角的图钉钉住面板。

## 6. 播放栏与时间轴

**布局**：顶边是三段时间轴，下面一行控件——后退 5s、播放 / 暂停、前进 5s、时间读数、静音 + 音量滑条、循环开关、打开文件（.osr / .osu / .osz / .osk / .zip，与拖入同一路由）、回放列表、⚙ 设置、斜切的「导出 MP4」。

「导出 MP4」在回放和 Auto 会话里都可用；已有任务在导出时，新任务排队（§10）。

**三段时间轴**（`features/timeline`；段常量单源在 `core/segments.js`，必须与 wasm 侧相等）：

| 段 | 时长 |
|---|---|
| 选曲段 | stable 固定 4200 谱面毫秒；lazer 另含加载页，随会话而变 |
| 谱面段 | 弹性；前奏跳过剪掉的那段不占位 |
| 结算段 | stable 6500 谱面毫秒；lazer 按真实毫秒，随会话而变 |

- 段宽按真实时长比例，播放头走完全程。
- 拖拽统一 scrub，三段各自映射回歌曲轴。
- 时间读数走成片时间轴：当前时刻距选曲段起点，总时长 = 三段之和。

没有会话时播放栏照常浮现，只禁用传输控件（⚙ 仍可用）。

## 7. 设置面板（左侧滑出）

⚙ 或 Ctrl+O 开关；Esc、再点 ⚙、点面板外都能关闭。关闭时，皮肤分区里有未应用的草稿会一并应用。左侧图标栏四个分区，顶部是搜索框。

### 谱面

- 物件数：note × n、LN × n。
- 单曲偏移滑杆：−1000…+1000 ms，只作用于当前谱面，可恢复自动值。

### 播放

- **Auto 演奏开关**：回放 ↔ 该回放谱面的 Auto 会话互换，Auto 沿用回放倍率。纯谱面的 Auto 没有回放可回，开关禁用。
- **轨道**：跟随皮肤轨道位置（默认开）。关掉后出现轨道平移滑杆（osu 单位，±240，0 = 居中）。
- **前奏与画面**：
  - 跳过前奏：跟随回放 / 自定义时刻 / 不跳过，加一个时刻滑杆；不可跳的谱面整组禁用。
  - 显示排行榜开关。
  - 判定条大小滑杆：0.5–5×。

### 皮肤

见 §8。

### 高级

| 项 | 说明 |
|---|---|
| 环境 | osu! 目录、语言、导入包（.osz / .osk / .zip） |
| 渲染模式 | stable / lazer；没装 lazer 时其选项禁用 |
| 渲染管线 | 按钮，与 G 键是同一个开关 |
| 调试信息 | 管线 / FPS / 耗时 / 档位 / 延迟 / 构建 / 会话类型，2 Hz 轮询 |
| 界面音效 | 开关 + 音量；没装 lazer 时提示不可用 |
| 场景字体 | 本机字体 + 导入字体文件；导入 Aller 后自动选中 |
| 全局偏移 | −300…+300 ms，可恢复「跟随 osu!」；lazer 模式跟随 lazer 的偏移设置 |
| 片头玩家资料 | 名字 / pp / 准确率 / 等级 / 头像。名字留空 = 回放玩家名，其余留空不画；保存后重建会话生效 |
| 复制诊断信息 | 按钮。把浏览器标识、预览管线、版本与系统、是否找到 stable / lazer、渲染模式和日志末尾复制到剪贴板；用户目录写成 `%USERPROFILE%` |

### 搜索

按可见文字跨分区过滤：

- 分区标题命中 → 显示整区；小标题命中 → 显示整组；行命中 → 保留它的小标题。
- 命中当前隐藏的行（比如关着开关时的「轨道平移」）时，改为显示解锁它的开关。
- 皮肤的「应用」栏永不被滤掉。

### 保存

设置项按字段合并保存进 `config.json`（键如 `stage_follow_skin`、`score_meter`、`bg_brightness`、`ui_sounds`、`render_mode`、`scene_font`、`profile_*`、`export_*`），保存失败以消息提示显示。播放音量与静音存 localStorage。

## 8. 皮肤栈

- **模型**（`features/skins`，资源包式）：已启用的列表就是皮肤栈——上层优先，逐元素从上往下找，内置默认皮肤固定在最底层。
- **草稿与应用**：所有编辑只改草稿；点「应用」或关闭设置面板时一次性提交，「还原」则放弃。stable 的草稿提交是轻量换肤：会话重建、播放头保留、不停止播放。重建串行化，重建中再编辑会合并成随后一次重建。
- **stable 栈**（config `skin_stack`）：列出 osu! 目录下的全部皮肤文件夹，大小写不敏感搜索；点击或 ↑/↓ + Enter 上栈。已启用的行可以拖拽或用 ↑/↓ 排序、✕ 移除；磁盘上消失的皮肤自动离栈。
- **lazer 栈**（config `lazer_skin_stack`，未设 = 跟随 lazer 当前皮肤）：列表含内置皮肤、lazer 已装皮肤、导入的皮肤，以及 stable 文件夹（首次启用即按 lazer 规则导入副本）；lazer 自动在栈底垫 Classic / Triangles。lazer 栈不重建会话，直接重置游玩场景。
- 回放面板的皮肤按钮显示的是已应用栈的最上层。

## 9. 启动页：空状态与最近回放

没有会话时显示启动页，分左右两栏；会话中也可以经「回放列表」叠层显示（见本节末）。

### 左栏：拖放卡片

暗底、自绘的淡粉三角形装饰和几条轨道竖线，圆形上传图标，主文案「选择回放文件，或拖到这里」，两侧配渐变短线，支持格式 `.osr / .osu / .osz / .osk / .zip`。整张卡片可点；拖入文件时全画布出现虚线高亮框。

### 右栏：最近回放列表（`features/recent`，lazer 选曲风格的斜切卡片）

- **数据**：后端 `recent_replays_list` 扫描本机 stable（`Data/r` 下的本地回放：只解析头部，元数据取 `osu!.db`，不读 `Replays/` 里的导出副本）与 lazer（`client.realm`）的 mania 回放（转谱不列），新的在前；初次 200 条，滚到底且 `hasMore` 时再加 200 条。
- **分组**：按谱面 MD5 分组、按最新一次游玩排序。组卡片显示背景缩略图（进入视野才请求，按 MD5 缓存，上限 300）、艺术家 - 曲名、[难度]、键数、星数、来源徽章（stable / lazer）、最近游玩的相对时间、回放数；谱面不在库里时显示 MD5 前缀。
- **展开**：同时只展开一组。回放行显示等第徽章（X 显示为 SS，XH / SH 银色）、分数、准确率（两位小数）、最大连击、Mod 标签（沿用 §4 的类别色）、玩家、相对时间。点行即打开，与拖入走同一条打开流程（同样受换肤与导出的闸约束）。
- **筛选**：全部 / stable / lazer。
- **搜索**：按曲名、艺术家（罗马音与原文）、难度名、谱师搜；空格分词须全部命中，不区分大小写，可与来源筛选叠加。只匹配谱面元数据，所以谱面不在库里的回放搜索时不列出。停止输入 200 ms 后由后端带 `query` 全量过滤，所以前几页以外的回放也搜得到，结果同样分页。搜索期间旧结果变暗保留，框旁显示「找到 N 张谱面」。
- **新回放发现**：每 3 秒轮询 `recent_replays_poll`（窗口隐藏时不轮询），`generation` 变化就重拉列表；后端读取失败时按 3 秒起、逐次翻倍、最长 60 秒的间隔重试。上次列表里没有、比上次最新一条还新、且来源前后两次都读取正常的条目算新回放（首次拉取和更换 osu! 目录后只建立基线）。启动页上置顶标 NEW 并短暂高亮；会话中在右下角提示「新回放：曲名 [难度] · 分数」，点击打开，8 秒后自动消失，导出进行中只提示、不可点。
- **不可用**：两边都找不到时给出说明和「去设置」（打开设置的高级分区并定位 osu! 目录）；单边读取失败只显示一行提示，另一边照常列出。
- **导出默认名**：从列表打开的回放默认存为 `玩家 - 艺术家 - 曲名 [难度] (YYYY-MM-DD HHmm).mp4`（本地时间；Windows 非法字符替换为 `_`，主名最长 150 字）。拖入的回放沿用 `.osr` 文件名；Auto 会话存为 `Auto - 艺术家 - 曲名 [难度].mp4`。

### 叠层

播放栏的「回放列表」按钮（没有会话时禁用）在当前会话上叠层显示整个启动页：打开时停止播放、收起设置面板，其余界面元素置为 inert；Esc、× 或选中一条回放后关闭，期间按键不传给播放快捷键。

## 10. 导出

- **入口**：换肤期间点「导出 MP4」，会等已应用的皮肤全部加载完再打开设置；等待期间换了回放则放弃打开。
- **设置对话框**：原生模态 `<dialog>`，其余窗口连同键盘一并 inert。可选项：
  - 分辨率：2160p / 1440p / 1080p / 720p，默认 1080p。
  - 帧率：30–240。
  - 码率：8 / 12 / 20 / 40 / 80 Mbps 预设，或自定义 1–200 的整数。
  - 全力模式：加速导出，可能增加功耗与轻微色差。

  对话框打开期间 `store.exporting` 为真，快捷键与拖入全部让路。设置、码率、全力模式记在 `config.json`（`export_height` / `export_fps` / `export_bitrate_mbps` / `export_full_power`）。
- **开始**：选好保存位置后对话框关闭，任务加入队列，右下角多一张任务卡片，窗口照常可用——加入时已把全部参数交给后端，之后改预览不影响成片，也可以接着打开别的回放再加任务。队列规则见 [export.md](export.md) §1。
- **任务卡片**：新的在下，多到超过窗口高度六成时可滚动。每张显示文件名、进度（「排队中」，或阶段与「帧数 · 剩余时间」估算）和细进度条；排队中或运行中 × 为取消，取消后卡片消失；完成或失败后手动关闭（完成时整卡可点击，或 Tab 聚焦后回车打开所在文件夹；失败时红色描边并显示原因）。
- **流程事件**：preparing → mixing → rendering（进度 + ETA）→ finalizing → done / error，经 Tauri channel 流式推送。

## 11. 加载与缓冲

- **加载卡片**（`core/loading.js`）：打开回放 / 谱面、应用皮肤时出现在画面中央——标题、进度条、当前阶段（读取 → 构建预览 → 启动 GPU；lazer 会话追加「加载 lazer 场景」）。后端没有细粒度进度，进度条按阶段推进、阶段内缓慢爬升，完成后淡出。
- **缓冲门**（`#buffer-overlay`）：结算 / 选曲的皮肤家族还在后台分片热更新时进入对应段，画布上盖一层模糊背景和「正在缓冲…」，家族就绪后自动揭幕。
- **音频**：歌曲按需解码后进 AudioWorklet 变速（支持约 10 分钟以上的长曲）；音量走 GainNode；循环到尾时按开关决定是否重播。

## 12. 播放语义

- **倍率**：回放按其 Mod 的倍率播放（lazer 回放读成绩 JSON 的 `speed_change` / `adjust_pitch`，含 NC / DC）。拖入 `.osu` 的 Auto 固定 1.0x；从回放切入的 Auto 沿用回放倍率。界面上只在 Mod 标签下显示倍率，没有倍速控件。
- **前奏跳过**：播放页三选一——跟随回放（默认）、游玩开始后第 N 秒点击、不跳过。成片剪掉「点击 → 落点」那段谱面时间，时间轴按剪后的时长显示，拖进剪掉的段会吸到落点。
- **片头动作编辑**：播放头在选曲段时（回放会话、GPU 管线），GPU 画布可以聚焦——滚轮或 ↑/↓ 在回放谱面所属的谱面集内切换难度，Enter 切换展开（不记为动作），点击切换难度；到游玩起点按回放难度自动确认。动作存 `introActions` / `lazerIntroActions`，随导出重放。
- **渲染管线**：GPU（WebGPU 优先，WebGL2 兜底）为默认；按 G 或高级页的按钮切回 CPU 参照管线；GPU 出错时自动落回 CPU 并提示原因。选曲 / 结算场景只有 GPU 绘制，CPU 管线停在游玩画面并提示一次。
- **性能 HUD**（D 键）：画布左上角显示 FPS、帧耗时、采集 / 提交耗时、档位与精灵数。

## 13. 渲染模式

- **渲染模式**（高级页下拉框，config `render_mode`）：`stable` 或 `lazer`，决定画面按哪个游戏的界面来画。lazer 需要本机装有 osu!lazer；启动时没装就回退 stable 并提示（已存的配置保留，装好后恢复）。
- **跟随回放**：打开回放时默认切到回放来源的模式（lazer 回放 → lazer，其余 → stable），像手动选择一样存入配置，之后仍可手动切换。
- **计分与画面解耦**：计分永远跟随回放本身。lazer 渲染模式的设计约定见 [lazer-mode.md](lazer-mode.md)。

## 14. 交互约定

### 快捷键

输入框 / 下拉框聚焦时全部让路；导出设置对话框与最近回放叠层打开期间，键盘被独占。

| 键 | 行为 |
|---|---|
| `Space` | 播放 / 暂停（焦点在按钮上时让给原生激活；dock 按钮点击后自行 blur） |
| `←` / `→` | ±5s；加 `Shift` 为 ±1s |
| `Home` / `End` | 跳到游玩起点 / 结算段起点 |
| `G` | 渲染管线 GPU / CPU |
| `D` | 性能 HUD 显隐 |
| `Tab` | GPU 画布聚焦且在游玩段时，显隐游玩内排行榜 |
| `↑` / `↓` / `Enter` / 滚轮 | 选曲段编辑片头动作（§12） |
| `Ctrl+O` | 设置面板开 / 关 |
| `Esc` | 逐层关闭：最近回放叠层（先清空搜索）→ 设置面板 |
| `Shift+Tab` | 全部悬浮窗显示 / 隐藏（焦点在控件上时让给反向 Tab） |
| `Ctrl+F` / 直接打字 | 聚焦回放搜索框（启动页可见时） |

### 拖放路由（`features/drop`，Tauri webview 事件）

多文件时依次匹配：`.osr` 回放 → `.osz` / `.osk` / `.zip` 导入 → `.7z` 明确不支持 → `.osu` Auto 预览。

所有打开流程都要过会话重建互斥闸（`core/session-gate.js`）：重建进行中来的新打开会被丢弃（重试即可）；皮肤应用则等闸空闲，保证换肤草稿不丢。

### 焦点

dock 按钮、滑块、开关等点击后自行 blur，保证 Space 始终是播放 / 暂停。GPU 画布只在选曲段可以聚焦（片头编辑）。悬浮窗隐藏时对指针 inert。

## 15. 动效（`src/css/motion.css`，最后加载）

- **时长与缓动仿 lazer**：OutQuint 缓动，进场约 300 ms、退场约 180 ms。
- **机制**：显示 / 隐藏仍由各模块切 `[hidden]` 或类名；CSS 用 `transition-behavior: allow-discrete`（退场播完再隐藏）和 `@starting-style`（入场起始值）补过渡。位移用独立的 `translate` / `scale` 属性，不覆盖元素原有的斜切等 `transform`。
- **各处**：
  - 启动页打开回放时，上传卡往左、列表往右滑出淡出；回来时反向滑入。
  - 回放列表的前 12 张卡片在新列表出现时（首次加载、换筛选、搜索出结果）从右依次滑入，间隔 28 ms；动画中列表重绘的话，新节点接着原进度播（负 delay）。
  - 展开分组时，回放行的高度从 0 展开（`interpolate-size`）并依次滑入；收起时先折叠再移除。
  - 设置面板换页：新页淡入上移。
  - 导出对话框：遮罩淡入，卡片从 0.95 倍放大。
  - 各提示与加载卡：滑入淡入，退场更快。
- **按下反馈**：按钮、标签、卡片、回放行按下时轻微缩小（0.94 / 0.985）。

## 16. 界面音效（`core/sfx.js`）

- **样本来源**：后端 `lazer_ui_samples` 一次读出本机 lazer `osu.Game.Resources.dll` 里的界面样本（CC-BY-NC，不入库不分发）。没装 lazer 或设置关闭时静音；高级页有开关与音量（默认开、25%，config `ui_sounds` / `ui_volume`）。走独立的 AudioContext，不进回放音频与导出。
- **规则**照 lazer 源码（`osu.Game/Graphics/UserInterface/HoverSounds.cs`、`HoverClickSounds.cs`、`HoverSampleDebounceComponent.cs`、`OsuTextBox.cs`，`osu.Game/Audio/SamplePlaybackHelper.cs`）：
  - 悬停播 `UI/{套}-hover`，点击播 `UI/{套}-select`；缺的落到 `default` 套。
  - 音高：悬停随机 ±2%，点击 ±1%。
  - 去抖：悬停 20 ms；按住鼠标不响。
  - 套别由 `data-sfx` 属性或控件类别决定：dock 按钮 `button`，设置侧栏 `button-sidebar`，标签页 `tabselect`，其余 `default`。
- **其它音效**：

  | 场景 | 样本 |
  |---|---|
  | 开关 | `UI/check-on` / `UI/check-off` |
  | 下拉框 | `dropdown-open` / `dropdown-close` |
  | 文本框输入 | `Keyboard/key-press-1..4` 随机；删除 `key-delete`（去抖 15 ms） |
  | 设置面板、回放列表叠层 | `UI/overlay-pop-in` / `out` |
  | 导出对话框 | `UI/dialog-pop-in` / `out`；确认 `dialog-ok`，取消 `dialog-cancel` |
  | 新回放提示 | `notification-default` |
  | 导出完成 / 失败 | `notification-done` / `notification-error` |
  | 分组展开 / 收起 | `SongSelect/select-expand`（收起用 `UI/default-select`） |
  | 打开回放行 | `SongSelect/confirm-selection` |

## 17. 减少动画与无障碍

- `prefers-reduced-motion: reduce` 时，CSS 全局关掉所有过渡与动画（`tokens.css`）；加载卡的进度条跳档不爬升，列表动画改成直接显隐。
- 无障碍：
  - `data-i18n` 的静态文案和动态文案都带 `aria-label` / `title`，随语言刷新。
  - 开关是真实的 checkbox（视觉隐藏，由 `.switch-ui` 呈现），标签整行可点。
  - 进度条带 `role="progressbar"` 与 `aria-valuenow`；消息提示 `role="status"`；错误 `role="alert"`。
  - 设置分区和最近回放的标签用 `role="tablist"` + `aria-selected`；图钉 / 循环 / 静音用 `aria-pressed`；搜索计数 `aria-live="polite"`。
  - 键盘焦点可见（`:focus-visible` 描边）。

## 18. i18n 约定

- `src/js/locales.js`：每语言一个扁平键表，加一个 `_name` 元数据项。zh-CN 是基准（未知键回退 zh-CN，再回退键名），en 镜像全部键。键按功能域加前缀（`dock.*`、`drawer.tab.*`、`skins.*`、`recent.*`、`export.*`、`error.*` 等）。
- `src/js/i18n.js`：`t(key, vars)` 做占位符替换；`data-i18n` 扫描静态 HTML。启动时已存的语言优先，否则跟随浏览器语言；切换语言写 `config.json`。
- 专有名词（Mod 全名、等第）各语言保持一致。

## 19. 样式与代码约定

### CSS（`src/css/`，按序加载）

`tokens.css`（§2）→ `layout-v2.css`（布局与 z 层级）→ `components-v2.css`（控件与各部件）→ `recent.css`（最近回放）→ `motion.css`（动效，最后）。

命名：部件前缀类（`.dock-*`、`.drawer-*`、`.recent-*`、`.skin-*`、`.export-*`）；lazer 通用件用 `lz-` 前缀；状态类 `is-shown` / `is-current` / `is-active` / `is-expanded` / `is-filtered-out` / `is-leaving` 等。

### JS 模块（`src/js/`）

| 目录 | 内容 |
|---|---|
| `core/` | 宿主代码：`store.js`（单一状态源，同步订阅）、`ipc.js`（Tauri invoke 的唯一出口 + 错误本地化）、`loop.js`（wasm 宿主、帧渲染、音画伺服时钟、CPU / GPU 管线、transport 契约 toggle / seek / nudge / scrub* / editIntro）、`keys.js`、`segments.js`（三段时间轴常量与剪切换算，必须与 wasm 相等）、`session-gate.js`（会话重建互斥闸）、`loading.js`、`log.js`（页面错误、`console.error` / `warn` 和错误提示写进诊断日志）、`sfx.js`、`range-fill.js`、`dom.js`（`el()` 轻量工厂）、`tempo-worklet.js`（歌曲变速的 AudioWorklet） |
| `features/` | 功能模块：`drop`（拖放与打开流程）、`import`、`player`（dock 的传输控件）、`timeline`、`info`、`skins`、`settings`、`drawer`、`chrome`（悬浮窗唤出）、`export`、`recent` |
| `main.js` | 用注册表统一拉起各模块 |

- 模块契约：`{ id, init(ctx), onState(state) }`。跨模块的服务挂在 `ctx` 上（`transport` / `audio` / `gpu` / `perf` / `flow` / `sessions` / `skins` / `drawer` / `chrome` / `settings` / `exporter`）。
- store 的订阅是同步广播：顺序敏感的写法（比如先切画布再渲染）依赖这一点，新增模块不要假设它是异步的。

---

[返回文档索引](../README.md)
