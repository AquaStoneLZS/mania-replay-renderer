# PLAN.md — mania回放渲染器（Mania Replay Renderer）

> 定稿于 2026-09-25 · 原讨论阶段产物；Phase 0/1/2 已实施，Phase L 进行到 L4（进度见 §5，已完成里程碑见 [CHANGELOG.md](../../CHANGELOG.md)）
> 一句话：给 osu!mania 玩家的"即开即用"离线渲染器——拖入 `.osr`，选皮肤，点一下，出 mp4。

---

## 1. 产品定位

- **形态**：Tauri 单窗口小工具（Rust 后端 + vanilla JS/CSS 前端 + 单 EXE）
- **核心体验**：`.osr` 拖入/选择 → 谱面自动定位（MD5 扫本地 Songs）→ 皮肤下拉选择 → 点"渲染" → 进度日志 → mp4 + [打开输出目录]
- **目标用户**：本人先用，打磨后发 Q 群小范围使用（非商用）
- **差异化**（对标 Miru / osr2mp4.com / ManiaReplayMaster）：本地运行不上传、皮肤自由（读用户自己的 Skins）、判定保真（stable 级对账）、预览即所得（预览和导出同一条渲染代码）
- **分工**：AI 承担代码主力；用户（WLlk2）负责产品决策、测试验收（提供真实回放测试集）、Q 群发行

## 2. 已锁定的决策

| # | 决策 | 说明 |
|---|---|---|
| D1 | 技术栈 = Tauri 2 + Rust + vanilla JS | 模板即 Sisurtic/osu-skin-configurator（MIT），UI 设计系统整套继承 |
| D2 | 判定 = 移植 YAVSRG prelude（MIT，F#→Rust） | stable 判定窗口完整实现，含边角案例；~2–3k 行 |
| D3 | 渲染 = tiny-skia（纯 Rust CPU 2D 光栅） | mania 一帧几百 sprite 足够；渲染器只写一遍：预览=渲第 N 帧回 webview，导出=全帧进 ffmpeg（预览即所得）。**D11 修订（2026-09-29）：预览/导出渲染层迁 wgpu——详见 D11 行** |
| D4 | 出片 = ffmpeg 外部进程管道 | 随包精简版（h264+aac），danser 同款做法 |
| D5 | **HT/DT 为必须功能** | 用户 92% DT 主修。判定窗不随 rate 变（只看 OD），时间轴÷rate；音乐时间拉伸（变速不变调），hitsound 不拉伸、在缩放后时刻原速触发；卷速还原公式必须含 rate 项 |
| D6 | 画幅：16:9 优先 | 舞台位置：**跟随皮肤 ColumnStart（默认）/ 手动（居中 + 平移滑块）**——播放页开关+滑块（批次二落地）；前端预览自适应窗口，导出固定分辨率 |
| D7 | v1 不做 storyboard / 背景视频 | 支持谱面背景图。stable 模式的背景暗化可在「播放」设置中调整，lazer 模式读取本机 lazer 设置。 |
| D8 | 皮肤兼容 = 三层回退 | ① 元素级回退链（模拟 stable 行为，缺图逐元素退默认）② 内置默认皮肤（2026-11-22 起：绿色主题，`tools/default-skin/generate.py` 从零绘制并编进程序，覆盖全部已注册元素，任何 K 数永不渲染失败；之前的纯色占位块只在贴图解码失败时兜底）③ 非阻塞提示（"所选皮肤缺 N 个元素，已由内置默认皮肤补齐"）。**皮肤栈**（2026-11-22，用户批准）：可同时启用多个皮肤，类似资源包——逐元素从上往下找，元素整体（含动画帧）取自同一层；`[Mania]` 布局整段取自第一个含该键数段的皮肤；内置默认皮肤固定在最底层。结算页的 `x` 按最上层皮肤的 `ScorePrefix` 逐层找同名字形，缺失时省略。 |
| D9 | 音频 = 离线混音 | 导出在采样级混合歌曲与音效。DT/HT 保调变速由项目的 Rust WSOLA 实现，预览与导出共用。[Phase 2 验收记录](../../CHANGELOG.md) |
| D10 | 许可 | 全链 MIT（骨架 + prelude + rplpa），GPL 接触面清零；第三方皮肤素材用户自备不捆绑（内置默认皮肤为本项目脚本自绘） |
| D11 | **预览/导出渲染层迁 wgpu（GPU）** | 目标 300fps 稳定 / 1% low ≥200（用户 300Hz 屏）；tiny-skia 保留为参照 + WebGPU 不可用时 fallback；验证从逐像素对账降级为视觉对照 + 抽样断言（用户已接受）；导出复用同一 GPU 核心（强化 D3 同码）。路线：测量基建 → wgpu spike → 全迁移 + HUD hub 层（分数/准度 hub 只在 GPU 管线上铺，不在 CPU 管线加） |
| D11 实施结论（2026-09-30） | **WebGPU-in-WebView 确认可用**：spike 四档二分后全链通，用户实机 300fps 稳定 / 1% low ≈299、画面与 CPU 版一致且抗锯齿观感更好；**原生表面兜底不需要**。默认管线已切 GPU（tier3 全量），CPU tiny-skia 保留 G 键切换（参照/fallback）。画质挂账：GPU 加 mipmap/各向异性后可进一步改善缩小走样（用户报告的 CPU"白边啃噬"在 GPU 已减轻） |
| D12 | **Auto 模式 = 合成按键流喂判定器（2026-10-01）** | 无有效回放的谱面也能预览：`judge::auto_key_events` 按 lazer `ManiaAutoGenerator`（MIT）公式生成虚拟按键流（tap 保持 20ms / LN 精确尾释放 / 同列挤压释放提前到间隔 90%），直接喂 `Processor`——判定与渲染核心零改动。入口：拖 `.osu` 或"Auto 谱面"按钮；rate：拖入 .osu 固定 1.0x，从回放切入沿用回放倍率（UI 倍速调节 2026-12-05 随 D15 删除），卷速用默认。判据：auto 流在真实谱面（1.0x 与 DT）全 PERFECT |
| D13 | **SV 分段滚动模型（2026-10-02 定案并实装，用户实机终审通过）** | 分段"时间→距离"表贯穿全部 y 计算（`NoteData.scroll`）；每红线开新段且绿线乘数重置，段速 ∝ 设置×红线BPM×绿线乘数；倒流域（首红线前绿线）= −乘数×0.3×基速真倒流（note 从判定线下方升起）；负 BPM 红线段=停顿；红线 BPM 不钳、绿线钳 0.01–10；barline 小节线随定案实现（`ColourBarline`/`BarlineHeight`）。验收摘要见 [CHANGELOG.md](../../CHANGELOG.md)，坑 [pitfalls §9](pitfalls/09-sv-rewind-direction-misread.md)/[§10](pitfalls/10-gpu-cpu-dual-impl-verify.md) |
| D14 | **lazer 渲染模式（2026-11-23 用户批准）** | 高级页"渲染模式"加 osu!lazer，与 stable 并列：选曲片头、游玩、HUD、结算的版式与动效按 lazer，皮肤导入、解析与回退按 lazer 规则。① **基准版本** = `2026.1117.0-lazer`（ppy/osu tag），行为对照与录像都以此版为准 ② **素材**运行时读用户本机 lazer 安装的 `osu.Game.Resources.dll`（CC-BY-NC，Torus/Venera 字体另需商业授权）：不入库、不分发；未装 lazer 时 lazer 模式不可用并提示 ③ **适用范围**：渲染模式与回放来源互不绑定，stable 回放也可用 lazer 画面；计分仍跟随回放。打开回放时默认切到回放来源的模式（lazer 回放 → lazer，未装 lazer 时与其余回放一样 → stable），并像手动选择一样存入配置，之后仍可手动切换（2026-12-18 用户要求） ④ **保留皮肤栈**：等同在 lazer 的皮肤源链上插入多层用户皮肤，每层按 lazer 规则解析；lazer 模式下最底层为 lazer 自身回退（有 legacy 层时先 Classic，最后 Triangles），不用绿色内置皮肤 ⑤ **片头复刻 lazer 新版选曲页** ⑥ **只读解析 `client.realm`**：谱面库、文件名↔哈希映射、已装皮肤、本地成绩；realm-core（Apache-2.0）只看文件格式、不搬代码 ⑦ **画面视角 = 玩家游玩**（2026-12-07 用户要求）：不画 ReplayPlayer 专属的回放覆盖层（顶部滚动消息、回放设置齿轮）；HUD 显隐、mod 显示、游玩内排行榜收起按没有加载回放的 Player 处理，结算页按 SubmittingPlayer（多一个重试按钮）；stable 模式结算页右上角同样画重试按钮。实施分四步，见 §5 Phase L |
| D15 | **前端 lazer 风格改版（2026-12-05 用户定稿，同日实施，待用户过目）** | 布局不变（画布全屏），界面部件改为按触发区唤出的悬浮窗：左上角谱面信息（只读，含按类别上色的 Mod 标签）、右边缘回放面板（边看边调的项）、底部播放栏；设置面板改从左侧滑出；导出进度改为右下角通知卡片、导出期间不锁界面；字体直接用内置 Inter；**彻底删除倍速调节**（拖入 .osu 的 Auto 预览固定 1.0x，D12 已同步）。规格已并入 [frontend-redesign-spec.md](frontend-redesign-spec.md) §1–§3 |
| D16 | **启动页最近回放列表（2026-12-17 用户批准）** | 启动页左侧保留上传卡，右侧列出本机全部 mania 本地回放（含未导出），新的在前，按谱面分组、点开展开各条回放，点击即走原打开流程。① **数据源**：stable 读 `Data/r/{谱面MD5}-{FileTime}.osr`（只解析头部，元数据取 osu!.db；不读 `Replays/` 导出副本），lazer 读 `client.realm` 的 mania 成绩及其回放文件；两边只读；转谱不列（打开流程也不支持）② **新回放发现**：前端每 3 秒轮询 `Data/r` 目录与 `client.realm` 的修改时间，有变化再重扫；启动页上新回放置顶标 NEW，会话中弹右下角提示（导出中只提示、不打断）③ 底栏加「回放列表」按钮，会话中可叠层回到列表 ④ 组卡片显示谱面背景缩略图（进入视野才加载）⑤ 从列表打开的回放，导出默认名为「玩家 - 艺术家 - 曲名 [难度] (日期).mp4」。规格见 [frontend-redesign-spec.md](frontend-redesign-spec.md) §2.1 |
| D17 | **界面动效、界面音效与回放搜索（2026-12-17 用户批准）** | ① **动效**：仿 lazer，统一 OutQuint 缓动，进场约 300 ms、退场约 180 ms；启动页离场/回来、回放列表叠层、分组展开收起、列表进场、设置分页、导出对话框、各类提示与加载卡都有过渡，按下控件轻微缩小；系统「减少动画」时全关 ② **音效**：直接读本机 lazer 安装里的界面音效（悬停、点击、标签、开关、下拉框、叠层、对话框、通知、打字、选曲展开与确认），按 lazer 源码的规则选音效、微调音高、去抖；读不到 lazer 就静音；设置「高级」里有开关和音量 ③ **回放搜索**：回放列表顶部搜索框，按曲名、艺术家（含原文）、难度名、谱师、玩家搜，空格分词须全部命中；后端过滤，所有回放都能搜到；搜索时新回放检测照常。规格见 [frontend-redesign-spec.md](frontend-redesign-spec.md) §1、§2.1、§2.2 |

## 3. 架构总览

```
┌─ Tauri 前端（继承 skin-configurator 设计系统）──────────────┐
│ 拖入 .osr │ 谱面自动配对状态 │ 皮肤下拉 │ 选项(倍速/分辨率/FPS) │
│ [开始渲染] → 进度帧数/ETA │ 时间轴预览(渲第N帧) │ i18n zh/EN │
└──────────────┬───────────────────────────────────────────┘
               │ Tauri IPC
┌─ Rust 后端 ───▼───────────────────────────────────────────┐
│ 解析: .osr(rplpa移植) + .osu(prelude移植) + skin.ini(骨架ini_reader) │
│ 判定: prelude 移植 → 判定事件流（含卷速还原、rate 缩放）      │
│ 绘制: wgpu GPU(默认)/tiny-skia CPU fallback 逐帧             │
│   （舞台/notes/LN/键压/判定浮动/HUD；两后端共用同一 draw list）│
│   ├─ 预览: 第 N 帧 → 前端画布（GPU wasm 直绘/CPU PNG 回传）  │
│   └─ 导出: 全帧 → raw 管道 → ffmpeg → 视频流（复用 GPU 核心） │
│ 音频: 音乐解码 → hitsound 按毫秒叠入 → DT/HT 拉伸 → 音频流   │
│ 合成: ffmpeg mux 视频+音频 → mp4                             │
└──────────────────────────────────────────────────────────┘
```

> **D11 落地注记（2026-10-01）**：预览默认走 wgpu GPU 管线，tiny-skia 为 fallback/参照；
> 验收摘要见 [CHANGELOG.md](../../CHANGELOG.md)。

## 4. 拼图与来源（调研结论 2026-09-24/25）

> 状态列为调研时点；截至 2026-09-30，输入/判定/皮肤/卷速各层均已移植落地（Phase 0/1 完成，见 CHANGELOG.md）。

| 层 | 拼图 | 来源 / 许可 | 状态 |
|---|---|---|---|
| 输入 | .osr 解析 | Wieku/rplpa (MIT) + prelude OsuReplay (MIT) | 待移植（量小） |
| 输入 | .osu 谱面解析 | prelude Formats/osu! (MIT) | 待移植 |
| 输入 | osu! 安装/Skins 定位 | skin-configurator osu_path.rs (MIT) | 直接搬 |
| 判定 | stable mania 窗口全套+边角案例 | prelude osu!mania.fs (MIT) | 待移植（核心） |
| 判定 | LN overhold/头尾合并 | 同上 | 待移植 |
| 判定 | 打分引擎（acc 权重/combo） | prelude Scoring ~2k 行 (MIT) | 待移植（最大单件） |
| 判定 | 对账方法论 | prelude OsuReplayReader.fs（重判真实回放 vs osu 记录） | 方法论照搬 |
| 皮肤 | skin.ini 解析（重复[Mania]段按 K 数区分） | skin-configurator ini_reader.rs (MIT) | 直接搬 |
| 皮肤 | 卷速还原（帧内嵌值×rate/BPM） | mania-hub 思路（无 license 只参考） | 已理解 |
| 壳 | UI 设计系统/i18n/配置/单实例/对话框 | skin-configurator (MIT) | 整套继承 |
| 参考 | 管线架构 | danser-go (GPL, 仅教材)；interlude Playfield (GPL, 仅教材) | 不抄码 |

## 5. 里程碑与验收标准

### Phase 0 — 判定核心（成败关键，无 UI）
- 移植 .osr/.osu 解析 + 判定窗口 + 打分引擎 → CLI 工具
- 对账工具：读本地 osu!（scores.db/osu!.db/Data/r），重判 mania 回放，逐项对比判定计数
- **验收：rate=1 真实回放判定计数 100% 一致（已达成，见 tests/judge.rs）；DT/HT 除已知开口外一致（LN 300g 边界，pitfalls §2——prelude 同案例亦 [Ignore]）**

### Phase 1 — 预览（给管线装上脸）✅ 已达成（2026-09-30/10-01 用户实机验收）
- 骨架改造（去预设逻辑）+ 皮肤加载（三层回退）+ 单帧渲染回传
- **验收：拖入 .osr，切换皮肤、拖动时间轴，画面即最终效果（同一渲染代码）——已达成**
- D11 追加：预览渲染层迁 wgpu（GPU 默认，300fps 达标）——验收摘要见 [CHANGELOG.md](../../CHANGELOG.md)；遗留开口见 [BACKLOG.md](BACKLOG.md)

### Phase 2 — 出片（成为"渲染器"的时刻）✅ 已达成（2026-11-18 用户过目成片验收）
- 全帧管道 → ffmpeg 编码 + 音频混音（含 DT/HT 拉伸）+ mux
- **验收：3 分钟谱出片 ≤ 2×实时；音画同步（抽帧核对 note 落键瞬间与音乐对齐）；DT/HT 成品与游戏内体验一致**

### Phase 3 — 打磨（发群标准）
- HUD 全量、画幅选项、批量渲染、i18n 完整、错误提示文案
- **验收：群友拿到文件夹，解压即用，零教学渲染成功**

### Phase L — lazer 渲染模式（2026-11-23 立项，决策见 D14）
- **L1 地基**（画面无变化）：渲染模式接进预览、导出与 CLI；读本机 lazer 资源 DLL（贴图、音效、Torus 位图字体）；只读解析 `client.realm`；补 osu-framework 绘制原语子集（缓动、圆角遮罩、边缘光、模糊、圆环进度、Triangles 背景、位图字）
  - **验收：stable 模式改前改后逐像素一致；lazer 回放经 realm 配上谱面、音频与背景；资源读出与原文件字节一致；每个原语有参数取自 lazer 源码的单测**
- **L2 皮肤**：每层按 lazer 规则解析（.osk/文件夹导入、skin.ini 元数据补全、skininfo.json、HUD 布局 json 及版本迁移）；lazer 已装皮肤从 realm 列出；五套内置皮肤（Argon、Argon Pro、Triangles、Classic、Retro）可作任意一层
  - **验收：最怪皮肤、带自定义布局的皮肤、混搭栈都不白屏；只启用一层时与 lazer 一致**
- **L3 游玩**：Argon/Triangles/Legacy 三套轨道元素、lazer 卷速与 SV、轨道居中；按布局 json 摆 HUD（排行榜读 realm 本地成绩）、跳过/休息段/回放覆盖层；打击音、DT 自定义倍率与"调整音高"
  - **验收：同一回放对照 lazer 实机录像抽帧；音画同步**
  - ✅ 2026-11-27 用户裁定完成：自动验证与用户过目、试听已通过，实机录像对照移至 BACKLOG 末尾
- **L4 片头与结算**：新版选曲页（carousel 读 realm 谱面库）、PlayerLoader 开场、结算页（准确率圆环、计数滚动、等第）与 UI 音效
  - **验收：动画时刻按源码常量断言 + 录像对照 + 用户过目**
  - 2026-12-01：L4.1–L4.4 代码完成，并补齐视觉 mod 遮罩、全部分组方式、收藏夹、详情页元数据楔形区、标题滚动与等第徽章底纹；待用户过目，实机录像对照在 BACKLOG 末尾

## 6. 测试素材清单（向 WLlk2 征集，Phase 0 启动时给）

1. **各 OD 档的 SS 回放**若干 —— SS 意味着每个 note 都必须落 300g/300 窗，判定器差 1ms 就露馅，最狠的验收样本
2. **DT 回放**一批 —— 验证 rate 项（92% DT 主修，这个最不缺）
3. **带 LN 的回放** —— 验证 overhold 窗与头尾合并
4. **4K 为主 + 7K 若干** —— 主修 K 数必须完美
5. **高 BPM（中位 285/峰值 420）谱** —— 卷速还原 + 渲染性能压力测试
6. 皮肤库里**最怪的 1–2 张皮肤** —— 三层回退的试金石

## 7. 开口（未决事项）

| 事项 | 状态 |
|---|---|
| HUD 元素清单 | 已提请用户确认（见对话记录提案） |
| 谱面 MD5 对不上的兜底 UX | 用户思考中 |
| lazer 回放支持 | ✅ 已立项（2026-11-23）：lazer 渲染模式见 D14 / §5 Phase L |
| stable 渲染模式的 NC/DC | ✅ 已实现（2026-12-02）：NC 为 DT 加升调、DC 为 HT 加降调（依据 osu 官方 wiki），NC 另用皮肤的 `nightcore-kick/clap/hat/finish` 发鼓点 |
| 判定分析图等附属功能 | 想法池（一鱼两吃判定器） |
| GPU 呈现路径选型 | ✅ 已定（2026-09-30）：WebGPU-in-WebView 实测 300fps/1%low≈299 达标，原生表面直出不需要 |
| 项目名 | ✅ 已定（2026-12-18）：mania回放渲染器，英文名 Mania Replay Renderer，仓库与 exe 名 `mania-replay-renderer` |
