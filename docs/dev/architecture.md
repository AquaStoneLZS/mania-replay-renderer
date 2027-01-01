# 架构

> 给开发者和 AI 编码助手看：仓库怎么分、一次播放从打开到成片经过哪些模块、前后端怎么接、哪些设计选择已经定死。各部分的细节在 [judging.md](judging.md)（判定与计分）、[rendering.md](rendering.md)（stable 画面）、[skin.md](skin.md)（皮肤）、[lazer-mode.md](lazer-mode.md)（lazer 渲染模式）、[frontend.md](frontend.md)（前端界面）。

## 1. 项目一览

- **运行环境**为 Windows 10 / 11 x64 和 WebView2。Tauri 单窗口主程序内嵌前端和 WASM，导出另用随包的 `tools/ffmpeg/ffmpeg.exe`。
- **播放入口**包括本地回放、回放与配套谱面联合打开、单独打开谱面演示 Auto。无需游戏客户端即可用内置皮肤或渲染器皮肤库导出 stable 画面。详见 §4。
- **约束**：本地运行，不上传用户文件。程序只在检查更新时访问 GitHub（D18）。判定保真，预览与导出用同一条渲染代码。
- **分工**：AI 助手承担代码主力；维护者负责产品决策、实机验收和测试素材。

## 2. 仓库布局

```
mania-replay-renderer/
├── src/                      前端（vanilla JS/CSS）：画布、悬浮窗、设置面板
│   ├── js/core/              宿主代码：状态、渲染循环、快捷键、时间轴、音效
│   ├── js/features/          功能模块：拖放、时间轴、设置面板、皮肤栈、导出、最近回放……
│   ├── css/                  tokens → 布局 → 部件 → 最近回放 → 动效
│   ├── video-presets.json    导出窗口和原生端共用的分辨率表
│   └── index.html
├── src-tauri/                Rust 后端
│   ├── src/                  库与主程序（模块划分见 §5）
│   │   ├── commands/         桌面命令与应用状态
│   │   ├── session/          会话装配、判定推进、场景准备、音效和时序
│   │   ├── bin/              命令行工具：export-replay、render-frame、replay-check、skin-check
│   │   └── assets/           内置默认皮肤及选曲标签译文
│   ├── icons/                程序图标：icon.svg 是源文件，icon.ico 随包
│   ├── capabilities/         Tauri 权限声明
│   └── tests/                集成测试
├── tools/                    构建与打包脚本、许可原文生成、内置默认皮肤生成、FFmpeg 构建脚本
├── docs/                     文档，入口 [docs/README.md](../README.md)
├── testdata/                 测试素材（不入库）
└── temp/                     临时产物与构建输出（不入库）
```

构建入口是根目录的 `build-all.cmd`，打包发布包用 `package-release.cmd`；环境与工具链见 [toolchain.md](toolchain.md)。

## 3. 两个宿主，一套核心

渲染核心（皮肤、判定、绘制）是一份 Rust 库，编成两份来用：

| | 预览 | 导出 |
|---|---|---|
| 跑在哪 | WebView 里的 WASM 模块（`wasm.rs`） | 原生后端（`export/`）；命令行 `export-replay` 走同一套 |
| 数据怎么进 | 先传入谱面、回放与游玩所需资源，选曲和结算部分贴图按需加载 | 原生端直接读文件 |
| 每一帧 | GPU 预览用 `framePrepareGpu` 准备场景，再调用 `gpuDraw` | 离屏逐帧渲染，管道交给 ffmpeg |
| 画到哪 | 优先 WebGPU，其次 WebGL2，均不可用时由 CPU 预览游玩段 | 原生离屏表面 |

[渲染设置](../../src/js/core/render-settings.js)从界面状态提取渲染模式、计分模式、轨道位置、HUD 和跳过选项。回放预览、Auto 和换肤重建通过 WASM 的 `applySettings` 交给 [RenderSettings::apply_to](../../src-tauri/src/session/settings.rs)，桌面导出和命令行导出也调用这个方法。预览和导出共用自动识别或手动选择的画幅，分别设置实际绘制高度。贴图模式在读取皮肤时确定，导出默认复用预览的模式，支持仅本次覆盖。背景亮度、手动卷速和轨道颜色在预览接管新会话时应用，切换客户端后可以更新。音频偏移只影响播放时钟。播放中单项调整仍调用相应的设置方法，无需重建会话。

GPU 管线（`gpu/`）两边共用。tiny-skia 的 CPU 渲染器（`render/`）保留为预览的兜底和对照参照。

### 预览会话交接

打开回放、打开 Auto 和同曲重建都由 `core/loop.js` 的 `setSession` 交接。新会话先完成配置、元数据解析和轨道设置，再接管可复用的 GPU 渲染器。准备阶段失败时，创建方释放候选会话，旧会话继续持有原曲包与画面。交接成功后，播放循环撤销旧音效、清理旧帧并释放旧会话，再将路径、曲包、模式和场景状态一起通知订阅者。这样同步订阅者第一次读到新会话时，也能读到与它匹配的路径。

选曲场景数据与选曲贴图分开处理。预览和导出都由 `RenderSession::set_songselect` 解析场景数据。缺失或格式错误时，WASM 向调用方返回错误，候选会话不能接管。场景内的本地成绩可以为空。可选贴图在交接后分批上传，单张损坏不阻止其余贴图加载。

会话重建和 GPU 初始化各自串行执行。异步任务在等待后检查当前会话，单个会话之内还要区分场景请求和音效批次。新的 lazer 场景取代旧请求时，打开、播放和导出改为等待最新场景。旧的文件读取和声音解码可以继续完成，返回值不再写入当前播放队列。

打开回放或 Auto 时若已有会话重建，入口会拒绝重复打开。已确认的字体或目录变更要等当前会话交接完成，再由皮肤模块重建。重建期间的连续设置请求可以合并，字体配置写入按选择顺序执行。导出入口等待已确认的设置变更、画面比例检测、皮肤重建和当前 lazer 场景。尚未确认的系统选择框不占用这段等待。

### 预览换肤时的贴图缓存

同一条回放更换 lazer 皮肤时，只重载 lazer 场景。贴图按文件内容复用，文件改名、多个元素共用同一张图或字形页都能沿用已解码的像素和 GPU 槽位。同名图片换了内容则重新取图。普通皮肤、背景和延迟加载的结算图继续使用会话自己的上传队列。

新场景读完全部缓存标记后，WASM 才轮换贴图缓存。当前场景需要的图片全部保留，已经退出场景的图片最多额外保留 32 MiB 解码像素、512 张，优先留给刚换下的皮肤。只由这份缓存持有的内容键带 `lazer:` 前缀，仅供 `lazer_play_scene` 使用，以免延迟加载的普通皮肤图片拿到中途失效的标记。更换回放时，上一场景的图片可供新会话复用一次，建会话失败时保留原缓存。

GPU 在场景变化后的首次绘制时，对照上次实际上传的内容和槽位，释放不再使用的纹理，只上传缺少的图片。连续换肤而中途没有绘制时，跳过中间场景的上传。正常播放每帧只检查场景版本，沿用原设备和管线。

[退出 lazer 画面](lazer-mode.md)会结束场景交接和换肤缓存的保留期。预览立即清理场景纹理及模糊目标，无需等待下一次 GPU 绘制。

## 4. 一次播放的路径

1. **打开**：`prepare_replay` 解析回放并校验按键帧。只给回放时按 stable、自有库、lazer、外部只读目录查找，索引命中后复核原始字节的 MD5，过期或不可用时继续查。显式提供素材时只在这些素材中查找，依次尝试单张谱面、文件夹中的谱面、曲包。原始字节包含 BOM 和换行符。随附的 `.osk` 单独保留，匹配成功后按返回的 `scoreMode` 和本机 lazer 可用性决定目标画面。皮肤的检查、安装和来源标识见 [skin.md](skin.md) §1。
2. **装配**　预览和导出各自负责查库、定位谱面和持有临时曲包。[共享输入](../../src-tauri/src/play_input.rs)按原始字节核对回放指定的谱面，去掉 BOM 后解析文本。回放和 Auto 都检查模式与键数，回放还要能还原列顺序。两端共用配套资源、皮肤栈、选曲数据和场景字体的生成逻辑。预览将谱面文本、可选的回放字节与首批资源交给 WASM，其余贴图按场景延迟传输。原生导出直接把已解析的谱面、回放和开场资源交给同一个[会话构造器](../../src-tauri/src/session/builder.rs)。
3. **判定**：按键流过判定器（`judge`），得到逐物件的判定事件；HUD 上的分数、连击、血量由 `hub` 从事件流算出。
4. **绘制**：预览走 WASM 模块，导出走原生离屏渲染，画出来的是同一帧。
5. **成片**：时间轴分三段——选曲片头、游玩、结算；导出时画面交给 ffmpeg 编码，音轨由 `audio` 混好。

没有回放时走 Auto 模式（D12），预览和导出都支持：按 lazer 的 `ManiaAutoGenerator` 生成虚拟按键流，喂给同一个判定器，判定与渲染核心零改动。可以直接打开 `.osu`、导入单难度谱面包，或从「全部谱面」选择难度。

[谱面库位置](../../src-tauri/src/commands/storage.rs)由配置中的 `library_path` 和 `library_external` 决定。写入曲包和更改库位置共用一把锁。迁移只复制索引中的曲包目录，校验谱面 MD5 和每个文件的 SHA-256 后保存配置。保存配置失败会回滚本次创建的文件。成功后只清理已登记、且两端内容仍与校验时相同的原文件。旧库没有资源清单时保留未登记文件并提醒。外部目录只读，移除来源只改配置。

[统一索引](../../src-tauri/src/commands/library/)在首次浏览时构建。stable 读取 `osu!.db`，lazer 只读 `client.realm` 和哈希资源，自有库读取 `index.json`，外部目录按修改时间和大小复用元数据。各来源内部按曲包分组，相同 MD5 合并难度和来源，共有难度连接不同来源的曲包。同名曲包可以独立存在。搜索、过滤、排序和分页都在后端完成。展开难度时检查文件是否存在，播放和导出沿用同一谱面路径。

[临时曲包](../../src-tauri/src/commands/temporary.rs)在应用数据目录的 `cache/beatmaps` 下各有独立工作目录和文件锁。外包和内嵌一层的曲包共用解包额度。匹配后只保留命中的曲包，返回路径和 `tempId`。预览重建和导出共用 `play_input`，从选定文件所在目录或 lazer 文件存储取配套资源与同包难度。保存时按完整文件清单和内容去重，冲突则另建目录，索引写入失败回滚本次复制。保存不会重定向正在使用的路径。

预览、场景加载、保存和导出各自持有曲包引用。最后一个引用释放时清理工作目录。异常退出的残留由下次启动后台回收，只处理目录名和归属标记均符合约定且能独占加锁的目录。

## 5. 模块地图

后端模块都在 `src-tauri/src/` 下：

| 模块 | 做什么 |
|---|---|
| `osr` `osu` | `.osr` 回放与 `.osu` 谱面的解析（mania 子集） |
| `osu_db` `scores_db` | 读 stable 的 `osu!.db`（MD5 → 谱面路径）和 `scores.db`（本地成绩，只读） |
| `mods` | 回放的 mod 位掩码 → 判定、计分、画面各自要用的开关 |
| `columns` | 由随机种子算出 Random 回放的列顺序，见 [judging.md](judging.md) §1 |
| `judge` `score` `hub` | 判定、准确率、HUD 的分数 / 连击 / 血量，见 [judging.md](judging.md) |
| `beatmap_resources` | 把谱面文本对应到旁挂文件（音频、背景图） |
| `session.rs` | 会话入口、设置变更、逐帧场景分派 |
| `session/builder` `session/settings` | 统一装配回放和 Auto，应用公共渲染设置 |
| `session/history` | 按输入帧的实际生效时间查询成绩、区间事件与原物件的最近变化，供音效与结算共用 |
| `session/gameplay` `session/timing` `session/audio` | 推进判定与 HUD 历史、计算播放区间和跳过时机、生成音效事件 |
| `session/selection` `session/stable` `session/lazer` `session/cpu` | 选曲数据与交互、两套场景的绘制指令、CPU 帧准备 |
| `play_input` | 校验回放和谱面，统一回放与 Auto 的倍率、日期、谱面集、配套资源、皮肤栈与选曲数据 |
| `commands/` | Tauri 命令按职责分为设置、谱面库、皮肤、预览、导出、最近回放 |
| `skin` `ini_reader` | 皮肤加载与 skin.ini 解析，见 [skin.md](skin.md) |
| `render` `gpu` | CPU 单帧渲染器；预览与导出共用的 wgpu 管线，见 [rendering.md](rendering.md) |
| `intro` `songselect_data` `text` `fonts` | stable 的选曲片头、选曲页数据、场景文字与字体 |
| `framework` | osu-framework 的一个子集（缓动、文本、变换、位图字），lazer 画面的绘制基础；原生和 WASM 都编 |
| `lazer` | 读本机 lazer：安装位置、`client.realm`、资源 DLL、皮肤 |
| `lazer_play` | lazer 渲染模式的场景：选曲、加载、游玩、结算，见 [lazer-mode.md](lazer-mode.md) |
| `audio` | 歌曲按需解码、变速不变调（WSOLA）、短 WAV 音效升采样、lazer 的低通 / 高通滤波 |
| `export` | 导出：输入与视频时钟、编码器探测、一次导出任务、任务队列、音轨 |
| `shell` | 应用外壳：配置、osu 路径、皮肤扫描、导入、诊断日志（应用数据目录 `logs/`，每个进程一个文件，保留最新 5 个；发布版的 stderr / stdout 也写进它） |
| `recent` | 启动页的最近回放列表（读 stable 的 `Data/r` 与 lazer 的 `client.realm`，只读） |
| `content_cache` | 原生端与预览之间的内容寻址缓存：按文件字节的 MD5 复用已解码的图片和字体 |
| `wasm` | WASM 预览宿主 |
| `bin/` | `export-replay` 导出、`render-frame` 渲染单帧、`replay-check` 对账、`skin-check` 检查皮肤 |

前端的模块划分（`core/` 与 `features/`）见 [frontend.md](frontend.md) §19。

## 6. 前后端怎么接

前端只通过 Tauri IPC 调后端，命令由 [lib.rs](../../src-tauri/src/lib.rs) 注册，实现在 [commands/](../../src-tauri/src/commands/)：

| 组 | 命令 |
|---|---|
| 环境 | `osu_detect_path` `osu_resolve_path` `lazer_installed` `osu_global_offset` `game_aspect_ratio` |
| 库与资源 | `skins_list` `skin_ini_read` `skin_sound_read` `library_info` `library_change` `songs_list` `song_thumb` `song_diffs` `scores_list` `fonts_list` `fonts_import` `lazer_skins_list` `lazer_skin_import_folder` `lazer_sample_read` `lazer_ui_samples` `inspect_skin_import` `install_skin_import` `import_package` |
| 预览会话 | `prepare_replay` `release_beatmap` `save_beatmap` `preview_load_bytes` `preview_load_chart` `scene_fonts` `lazer_play_scene` |
| 导出 | `export_start` `export_cancel`（进度经 Tauri channel 流式推送） |
| 最近回放 | `recent_replays_list` `recent_replays_poll` `recent_replay_thumb` |
| 配置 | `config_load` `config_save` |
| 诊断 | `log_write` `diagnostics_text` |

预览的数据面不走 IPC：字节经 `preview_load_bytes` 交给 WASM 模块后，之后每帧直接调 `WasmPreview` 的 `frame`。它对外的方法分四类——建会话（`new` / `new_auto`）、设置（初始化用 `applySettings`，之后按项更新）、编辑片头动作（`edit_intro` / `restore_intro`）、出帧（`frame_prepare` 及 GPU 绘制一组）。

## 7. 设计决策

编号稳定不变，代码注释按 `D 编号` 引用（如 `decision D3`）。每条一句话，细节在链接的文档里。

| # | 决策 | 要点 | 详见 |
|---|---|---|---|
| D1 | 技术栈 = Tauri 2 + Rust + vanilla JS | 骨架取自 osu-skin-configurator（MIT） | — |
| D2 | 判定 = 移植 YAVSRG prelude（MIT，F#→Rust） | stable 判定窗口的完整实现，含边角案例 | [judging.md](judging.md) |
| D3 | 渲染器只写一遍 | 预览 = 渲染第 N 帧，导出 = 渲染全部帧，共用同一条渲染代码 | §3、[rendering.md](rendering.md) |
| D4 | 出片 = ffmpeg 外部进程管道 | 随包精简版（h264 + aac） | — |
| D5 | HT / DT 是必须功能 | 判定窗随规则、OD、难度 Mod 和倍率计算，见 [judging.md](judging.md) §2。DT / HT 音乐保调，卷速还原考虑倍率 | [rendering.md](rendering.md) |
| D6 | 预览和导出共用画幅，默认跟随 osu!，可固定为 16:9、16:10 或 4:3 | 舞台位置跟随皮肤的 `ColumnStart`（默认）或手动居中后平移 | [rendering.md](rendering.md) |
| D7 | 不绘制故事板画面或背景视频 | 支持谱面背景图和内嵌音频事件 | [rendering.md](rendering.md) |
| D8 | 皮肤兼容 = 三层回退 | 元素级回退链（含本机 stable 与绿色内置皮肤）、渲染兜底、缺元素提示 | [skin.md](skin.md) |
| D9 | 音频 = 离线混音 | 导出在采样级混合歌曲与音效；DT/HT 的保调变速由项目内的 Rust WSOLA 实现，预览与导出共用 | — |
| D10 | 许可 | 项目与移植代码采用 MIT 许可，GPL 来源只作教材。随包依赖和 FFmpeg 分别附带许可，第三方皮肤素材不随包分发 | [sources.md](../reference/sources.md) |
| D11 | 预览与导出的渲染层用 wgpu（GPU） | tiny-skia 保留为参照与兜底；导出复用同一 GPU 核心 | §3 |
| D12 | Auto 模式 = 合成按键流喂判定器 | 没有回放的谱面也能预览和导出 | §4 |
| D13 | SV 分段滚动模型 | 分段「时间→距离」表贯穿全部 y 计算 | [rendering.md](rendering.md) |
| D14 | lazer 渲染模式 | 选曲片头、游玩、HUD、结算按 lazer 绘制，皮肤按 lazer 规则导入、解析与回退 | [lazer-mode.md](lazer-mode.md) |
| D15 | 前端 lazer 风格界面 | 画布全屏，界面部件是按需唤出的悬浮窗 | [frontend.md](frontend.md) |
| D16 | 启动页的最近回放列表 | 列出本机 stable 与 lazer 的 mania 本地回放 | [frontend.md](frontend.md) §9 |
| D17 | 界面动效、界面音效与回放搜索 | 动效与音效仿 lazer；界面音效读本机 lazer 安装 | [frontend.md](frontend.md) §9、§15、§16 |
| D18 | 更新只提醒，启动检查可关，也可手动检查 | 关闭后启动不发更新请求。发布包是解压即用的 zip，未签名的 exe 自行替换容易被杀毒软件误报，因此程序不提供下载或安装功能 | [frontend.md](frontend.md) §9 |

## 8. 已知限制

设计上不做的，或目前不支持的：

- 使用静态谱面背景，不绘制故事板和背景视频（D7）。谱面内嵌的背景采样由[音频模块](audio.md)调度。
- 完整 lazer 画面需要本机安装。预览和导出支持的结算布局见 [lazer-mode.md](lazer-mode.md)。
- 部分长条补按、判定窗口边界和血量曲线仍有误差，见[对账基准](judging.md#长条对账基准与限制)。
- 还原不了列顺序的 Random（RD）回放：没有随机种子，或 stable 的 Random 与 Mirror 同开，打开时会提示（[judging.md](judging.md) §1）。

---

[返回文档索引](../README.md)
