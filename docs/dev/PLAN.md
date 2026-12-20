# PLAN.md — mania回放渲染器

本文只放两类内容：已锁定的决策，和还没完成的计划。已完成的工作在 [CHANGELOG.md](../../CHANGELOG.md)，待办在 [BACKLOG.md](BACKLOG.md)。

## 1. 产品定位

- **形态**：Tauri 单窗口小工具（Rust 后端 + vanilla JS/CSS 前端 + 单 EXE）。
- **核心体验**：`.osr` 拖入 → 谱面自动定位（按 MD5 查本机 stable / lazer 谱面库）→ 选皮肤 → 预览即所得 → 一键导出 mp4。
- **目标用户**：osu!mania 玩家。本地运行、不上传；皮肤自由；判定保真；预览与导出用同一条渲染代码。
- **分工**：AI 助手承担代码主力；维护者负责产品决策、实机验收和测试素材。

## 2. 已锁定的决策

| # | 决策 | 说明 |
|---|---|---|
| D1 | 技术栈 = Tauri 2 + Rust + vanilla JS | 骨架取自 Sisurtic/osu-skin-configurator（MIT） |
| D2 | 判定 = 移植 YAVSRG prelude（MIT，F#→Rust） | stable 判定窗口的完整实现，含边角案例 |
| D3 | 渲染器只写一遍 | 预览 = 渲染第 N 帧，导出 = 渲染全部帧，共用同一条渲染代码（"预览即所得"）。渲染层见 D11 |
| D4 | 出片 = ffmpeg 外部进程管道 | 随包精简版（h264 + aac） |
| D5 | HT / DT 是必须功能 | 判定窗不随 rate 变（只看 OD），时间轴 ÷ rate；音乐变速不变调，hitsound 在缩放后的时刻原速触发；卷速还原公式含 rate 项 |
| D6 | 画幅 16:9 | 舞台位置跟随皮肤的 `ColumnStart`（默认），或手动居中后平移，在播放页设置；前端预览自适应窗口，导出固定分辨率 |
| D7 | 不做 storyboard / 背景视频 | 支持谱面背景图；stable 模式的背景暗化在「播放」里调，lazer 模式读本机 lazer 的设置 |
| D8 | 皮肤兼容 = 三层回退 | ① 元素级回退链：模拟 stable 行为，缺图逐元素退默认 ② 内置默认皮肤（绿色主题）：`tools/default-skin/generate.py` 从零绘制并编进程序，覆盖全部已注册元素，任何 K 数都不会渲染失败；纯色占位块只在贴图解码失败时兜底 ③ 非阻塞提示：所选皮肤缺哪些元素、已由默认皮肤补齐。**皮肤栈**：可同时启用多个皮肤，逐元素从上往下找，元素整体（含动画帧）取自同一层；`[Mania]` 布局整段取自第一个含该键数段的皮肤；内置默认皮肤固定在最底层；结算页的 `x` 按最上层皮肤的 `ScorePrefix` 逐层找同名字形，缺失时省略 |
| D9 | 音频 = 离线混音 | 导出在采样级混合歌曲与音效；DT/HT 的保调变速由项目内的 Rust WSOLA 实现，预览与导出共用 |
| D10 | 许可 | 代码全链 MIT，GPL 来源只作教材；第三方皮肤素材不捆绑，内置默认皮肤为本项目脚本自绘 |
| D11 | 预览与导出的渲染层用 wgpu（GPU） | tiny-skia 保留为参照与兜底；导出复用同一 GPU 核心（原生离屏表面）；验证以视觉对照 + 抽样断言为主 |
| D12 | Auto 模式 = 合成按键流喂判定器 | 没有回放的谱面也能预览：按 lazer `ManiaAutoGenerator`（MIT）生成虚拟按键流，直接喂判定器，判定与渲染核心零改动。入口是拖入 `.osu` 或「Auto 谱面」按钮；拖入 `.osu` 时 rate 固定 1.0x，从回放切入时沿用回放倍率；卷速用默认值。Auto 谱面不能导出 |
| D13 | SV 分段滚动模型 | 分段"时间→距离"表贯穿全部 y 计算：每条红线开新段且绿线乘数重置，段速 ∝ 设置 × 红线 BPM × 绿线乘数；首条红线前的绿线段倒流；负 BPM 段停顿；红线 BPM 不钳，绿线乘数钳 0.01–10；小节线随之实现。坑见 [pitfalls §9](pitfalls/09-sv-rewind-direction-misread.md)、[§10](pitfalls/10-gpu-cpu-dual-impl-verify.md) |
| D14 | lazer 渲染模式 | 高级页「渲染模式」可选 osu!lazer，与 stable 并列：选曲片头、游玩、HUD、结算按 lazer 绘制，皮肤按 lazer 规则导入、解析与回退。① 基准版本 `2026.1117.0-lazer` ② 素材运行时读本机 lazer 安装的 `osu.Game.Resources.dll`（CC-BY-NC），不入库、不分发；没装 lazer 时该模式不可用并提示 ③ 渲染模式与回放来源互不绑定，计分仍跟随回放；打开回放时默认切到回放来源的模式并存入配置 ④ 皮肤栈等同插在 lazer 皮肤源链上的多层，最底层是 lazer 自身回退（有 legacy 层时先 Classic，最后 Triangles），不用内置的默认皮肤 ⑤ 只读解析 `client.realm`（谱面库、文件名↔哈希、已装皮肤、本地成绩）；realm-core（Apache-2.0）只看文件格式、不搬代码 ⑥ 画面视角是玩家游玩：不画 ReplayPlayer 专属的回放覆盖层（顶部滚动消息、回放设置齿轮），HUD 显隐、mod 显示、游玩内排行榜按没加载回放的 Player 处理，结算页按 SubmittingPlayer（多一个重试按钮）；stable 模式的结算页右上角同样画重试按钮 |
| D15 | 前端 lazer 风格界面 | 画布全屏；谱面信息、回放面板、播放栏、设置面板、导出卡片都是按需唤出的悬浮窗；字体用内置 Inter；没有倍速调节，回放按自身 mod 的倍率播放。规格见 [frontend-redesign-spec.md](frontend-redesign-spec.md) |
| D16 | 启动页的最近回放列表 | 启动页左侧是上传卡，右侧列出本机全部 mania 本地回放（含未导出的），新的在前、按谱面分组。数据源只读：stable 读 `Data/r/{谱面MD5}-{FileTime}.osr`（只解析头部，元数据取 `osu!.db`；不读 `Replays/` 里的导出副本），lazer 读 `client.realm` 的 mania 成绩及其回放文件；转谱不列。前端每 3 秒轮询这两处的修改时间，有变化再重扫；新回放在启动页置顶标 NEW，会话中弹右下角提示（导出中只提示、不打断）。组卡片显示谱面背景缩略图（进入视野才加载）。底栏的「回放列表」按钮可随时回到列表。从列表打开的回放，导出默认名为「玩家 - 艺术家 - 曲名 [难度] (日期).mp4」 |
| D17 | 界面动效、界面音效与回放搜索 | ① 动效仿 lazer：OutQuint 缓动，进场约 300 ms、退场约 180 ms；系统「减少动画」时全关 ② 界面音效读本机 lazer 安装里的音效，按 lazer 源码的规则选音效、微调音高、去抖；读不到 lazer 就静音，设置「高级」里有开关和音量 ③ 回放列表顶部有搜索框，按曲名、艺术家（含原文）、难度名、谱师、玩家搜，空格分词须全部命中；由后端过滤，所有回放都能搜到，搜索时新回放的检测照常 |

## 3. 架构概览

```
前端 src/（vanilla JS/CSS）
  画布全屏 + 悬浮窗；通过 Tauri IPC 调后端，预览由 WASM 模块在 WebGPU / WebGL2 上直绘
        │ Tauri IPC
Rust 后端 src-tauri/src/
  解析    osr（.osr）· osu（.osu）· osu_db / scores_db（osu!.db / scores.db）
          · skin（皮肤栈与回退链）· ini_reader
  判定计分 judge（stable 窗口、ScoreV1/V2、lazer）· score · mods
  装配    session（谱面 + 皮肤 + 变速 + 按键流装配成一次播放）· beatmap_resources · songselect_data
  绘制    gpu（wgpu：管线、draw list、HUD、结算、选曲）· render · hub · intro（stable 选曲片头）
          · text / fonts · framework（缓动、文本、变换、位图字）
  lazer   lazer / lazer_play：lazer 渲染模式——读本机 lazer 的数据与资源，
          按 lazer 规则绘制选曲、加载、游玩和结算场景
  导出    export（离屏渲染、编码器探测、音轨）· audio（解码、变速、滤波）
  外围    shell（配置、osu 路径、皮肤扫描、导入）· recent（最近回放列表）
          · content_cache · wasm
命令行   src-tauri/src/bin/：export-replay · render-frame · replay-check · skin-check
```

## 4. 未完成与已知限制

- 不支持 storyboard 和背景视频（D7）。
- Random（RD）回放不支持，打开时会提示。
- Auto 谱面只能预览，不能导出。
- 判定分析图等附属功能还只是想法。
- 批量导出（一次渲染多条回放）在最初的规划里，还没动手。

其余待办见 [BACKLOG.md](BACKLOG.md)。

## 5. 对账样本的要求

判定对账只能用真实成绩，需要的样本：

1. **各 OD 档的 SS 回放**——每个 note 都必须落 300g/300 窗，判定器差 1ms 就露馅，是最狠的样本。
2. **DT 回放**——验证 rate 项。
3. **带 LN 的回放**——验证 overhold 窗与头尾合并。
4. **4K 为主，加少量 7K**。
5. **高 BPM 谱**——卷速还原和渲染性能的压力测试。
6. **元素最不规范的皮肤**——三层回退的试金石。

样本放在 `testdata/`（不入库）。
