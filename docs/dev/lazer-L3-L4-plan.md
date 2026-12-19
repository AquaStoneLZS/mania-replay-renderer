# lazer 渲染模式 L3 / L4 详细计划

> 2026-11-25 整理。决策见 [PLAN D14](PLAN.md) 与 §5 Phase L。本文是 L3、L4 两步的展开，用于排期和过目。
> 行为出处只引 **lazer 源码**（基准 tag `2026.1117.0-lazer`，osu-framework `2026.1117.0`）或 **lazer 实机录像对照**。
> 标"待读源码确认"的条目，目前只看过文件清单或只知大意，动手前要逐行读源码。

## 0. 现状与基准

- 本机 lazer 版本是 `2026.1117.0-lazer`，与对照基准一致。
- 截至 2026-12-01，L1 地基、L2 皮肤及 L4 选曲、加载、结算和衔接代码已完成，待用户过目。L3 游玩已于 2026-11-27 由用户裁定完成。仍需录像对照的项目见 [BACKLOG](BACKLOG.md)。[L3 完成记录](../../CHANGELOG.md) · [L4 补齐验证记录](../../CHANGELOG.md)
- 本机 lazer 设置中与 L3、L4 相关的取值，已能从 `game.ini` 和 realm 读出：

| 设置 | 本机值 | 影响 |
|---|---|---|
| mania 卷速 | 31 | 下落速度 |
| 下落方向 | Down | 舞台朝向 |
| 按节拍着色 | 关 | note 颜色 |
| 背景压暗 DimLevel | 1.0 | 背景全黑 |
| 背景模糊 BlurLevel | 0 | 无模糊 |
| 休息时提亮 | 开 | 休息段背景 |
| HUD 显示模式 | Always | HUD 常显 |
| 排行榜 | 开 | 游玩内排行榜 |
| 按键计数 KeyOverlay | 关 | 按键计数器 |
| 回放覆盖层、展开控制面板 | 都开 | 右侧回放面板（2026-12-07 起不画，见 L3.4 末尾） |
| 低血量时轨道变淡 | 开 | 失败层 |
| 打击音量 | 0.8 | 打击音 |
| 谱面皮肤 / 颜色 / 音效 | 开 / 开 / 关 | 查找链与打击音 |
| 音频偏移 | −140 ms | 音画对齐 |
| 当前皮肤 | ChiZeSQR（Legacy） | 判定线位置 32，全部组件走 Legacy |

## 1. 共同原则

1. **同一份场景代码**：预览（WASM）与导出（原生）都走 `lazer_play`。原生端只负责解析皮肤、读设置和读贴图字节，再交给场景。
2. **按源码移植，不做"改进"**：缓动、时长、颜色、锚点照抄。lazer 的怪行为也照抄，例如长条松手后冻结长度。
3. **随机数**：lazer 用无种子随机数的地方（爆炸光的角度、判定环的飞散方向等）改成带种子、按时间闭式计算，保证同分布、可任意跳帧，并在注释里说明。
4. **计分跟随回放**（D14 ③）：判定与分数来自现有判定器，lazer 场景只决定画法。
5. **素材许可**：osu-resources（CC-BY-NC）、Torus/Venera 字体、osu.Framework.dll 里的 FontAwesome 和 Roboto，一律运行时从本机 lazer 安装读取，不入库、不分发。
6. **每步验证**：
   - 单测断言源码常量。
   - stable 四帧逐像素回归（He He He 夹具：选曲、游玩两帧、结算）。
   - 全量 `cargo test -j 2`。
   - 用 `render-frame --render-mode lazer` 抽帧目测。
   - 最终与 lazer 实机录像抽帧对照，由用户过目。
7. **提交**：一步一个提交，提交在 main，不 push。

## 2. 原始工作量估计（2026-11-25）

以 L3.1 为 1 个单位：

| 步骤 | 状态 | 相对工作量 |
|---|---|---|
| L3.1 舞台、滚动、Triangles 元素 | ✅ 已提交 | 1 |
| L3.2 Legacy 与 Argon 元素，打击光，判定字 | 刚开头 | 1.5～2 |
| L3.3 HUD（含 PP、游玩内排行榜） | 未开始 | 2～3 |
| L3.4 覆盖层、休息段、背景 | 未开始 | 1 |
| L3.5 音频（打击音、自定义倍率、变调） | 未开始 | 1 |
| L4.1 新版选曲页 | 代码已提交，待用户过目 | 2～3 |
| L4.2 PlayerLoader 开场 | 代码已提交，待用户过目 | 1 |
| L4.3 结算页 | 代码已提交，待用户过目 | 1.5～2 |
| L4.4 UI 音效与场景衔接 | 代码已提交，待用户过目 | 0.5～1 |

L3 剩余约 6～8 个单位，L4 约 5～7 个单位。和录像对照后的返工没算在内。

---

## 3. L3 游玩

### L3.1 舞台、滚动、Triangles 元素（✅ e20533a）

已做：
- **舞台**：按 1024×768 缩放（DrawSizePreservingFillContainer，Minimum 策略）后居中；不使用 `ColumnStart`，与 lazer 相同。
- **几何**：列宽、列间距、判定线位置、上下留白取自查找链。
- **滚动**：
  - 可见时长 = 11485 ÷ 卷速 × 倍率 × (768 − 判定线位置) ÷ (768 − 124.8)，再限在 1～11485。
  - 预览流速滑块可临时覆盖当前谱面的卷速，导出沿用手调值。lazer 源码 `osu.Game.Rulesets.Mania/Configuration/ManiaRulesetConfigManager.cs` 配置卷速范围 1～40、精度 0.1，滑块与显示采用同样的精度。面板上的数值可点选后直接输入，回车或失焦生效，按同一范围夹取、按同一精度取整（stable 模式取整数）。恢复默认读取本机 lazer 的 mania 卷速。
  - SV 用 Sequential 算法，以最常见拍长为基准；分段长度先收窄成 float 再累加，与源码一致。
  - 控制点去重、同一时刻红绿线的取舍，照 LegacyBeatmapDecoder。
- **小节线**：按 BarLineGenerator 生成，含主次线和 150 ms 淡出。
- **物件状态**：
  - note 命中即消失，miss 后 150 ms 淡出（Easing.In）。
  - 长条按住时头停在判定线、身体截短；开始后松手，冻结在当时的长度；尾判定后整体消失或淡出。
- **Triangles 默认元素**：列背景与按键闪光、判定线、按键区（图标缩放动画）、note（光晕）、长条身体（中间"挖洞"的发光和按住时的明暗交替）、小节线。
- **设置读取**：`game.ini` 加 realm 的 mania 规则集设置（realm 读取器补了整数列）。
- **接线**：预览通过 `lazer_play_scene` 命令取场景；导出和 `render-frame` 共用同一套场景代码。

遗留，并入后续步骤：
- 打击光、判定字、轨道 combo 未做。
- 按节拍着色未做。本机没开，排在 L3.2 末尾。
- 场景交给预览之前，新会话的第一帧仍画 stable 舞台，会闪一下。L3.2 里改成在 lazer 场景就绪前不画游玩帧。

### L3.2 Legacy、Argon 元素，打击光，判定字

#### L3.2a 贴图与字体交接（基础设施）

- **规格结构**：
  - `SceneSpec` 加一张贴图表 `textures: Vec<TextureRef{key, scale}>`。
  - 动画写成 `Anim{frames, frame_length}`，帧按序号引用贴图表。
  - 加 `legacy: Option<LegacyStage>`（每列和全舞台的 Legacy 查表结果）和 `judgements`（6 档判定各由谁画）。
- **原生端取贴图**：按 lazer 的规则从查找链取。
  - 单张贴图走 `GetTexture`。
  - 动画走 `GetAnimation`：先找 `名字-0` 帧序列，再退回单张；帧来自同一来源（FindProvider）；帧长按调用处的参数，未给时为 1000/60。
  - 判定动画只在提供它的那一层里找，与 `ManiaLegacySkinTransformer.getResult` 一致。
- **交给预览**：`lazer_play_scene` 返回规格加贴图字节（base64）。WASM 端解码后用 `GpuSkin::add_dynamic` 上传，同一文件只上传一次。导出端直接传字节。
- **字体**：
  - Torus（`OsuFont.Default`）读 `osu.Game.Resources.dll` 的位图字（L1 已有解析和排版），补上字形页贴图的上传。
  - FontAwesome（Argon note 上的 AngleDown 图标）读 `osu.Framework.dll` 的 `Fonts/FontAwesome5/FontAwesome-Solid.fnt` 和字形页。`.fnt` 若是文本格式，需要补解析。
- **通用动画求值器**：`framework::transforms::Track` 从只支持单个数值推广到颜色、二维向量、边缘光参数（osu-framework `Interpolation.ValueAt` 的各重载）。补上 `Loop`、`Delay`、`FlashColour`。

#### L3.2b Legacy 组件（你当前皮肤走这条线，优先）

源码目录 `osu.Game.Rulesets.Mania/Skinning/Legacy/`：

| 组件 | 文件 | 要点 |
|---|---|---|
| 列元素共用 | `LegacyManiaColumnElement.cs` | 回退名后缀：中间特殊列用 S；其余按离边距离的奇偶取 1 或 2 |
| note | `LegacyNotePiece.cs` | `NoteImage{列}` 或 `mania-note{后缀}`；按列宽等比缩放，高度可由 `WidthForNoteHeightScale` 指定；上卷时翻转 |
| 长条头、尾 | `LegacyHoldNoteHeadPiece.cs`、`LegacyHoldNoteTailPiece.cs` | 头缺图退 note，尾依次退头、退 note；尾朝向反转；头 miss 或掉落后 60 ms 变暗灰 |
| 长条身 | `LegacyBodyPiece.cs` | `NoteBodyStyle`：Stretch 直接拉伸，否则纵向放大 32800÷高度；帧长 30 ms，只在按住时播放；按住时显示 `lightingL`（帧长 max(1000/60, 170÷帧数)，淡入 80 ms，松手后淡出 120 ms）；miss 后变灰 |
| 列背景 | `LegacyColumnBackground.cs` | `mania-stage-light` 按 `LightFramePerSecond` 播放；`LightPosition`、`ColourLight`；按下即亮，松开时 250 ms 内淡出并纵向压扁 |
| 舞台背景 | `LegacyStageBackground.cs` | 左右舞台图按舞台高度拉伸；每列背景色与列线：线宽 ×0.74，右线需版本 ≥ 2.4 或是最后一列；颜色按"透明度用两次"的兼容规则 |
| 判定线 | `LegacyHitTarget.cs`、`HitTargetInsetContainer.cs` | `mania-stage-hint` 纵向 ×0.9×1.6025；判定线 1 单位高、透明度 0.9、颜色不允许全透明 |
| 按键 | `LegacyKeyArea.cs` | 抬起图与按下图；松开时延迟 80 ms 才切回；`KeysUnderNotes` 时画到 note 下面 |
| 打击光 | `LegacyHitExplosion.cs` | `lightingN`，帧长同上，不循环；80 ms 淡入后 120 ms 淡出；按 `ExplosionScale` 缩放，叠加混合 |
| 舞台前景 | `LegacyStageForeground.cs` | `mania-stage-bottom` ×1.6，贴底 |
| 小节线 | `LegacyBarLine.cs` | `BarlineHeight`（默认 1.2）、`ColourBarline` |
| 判定字 | `LegacyManiaJudgementPiece.cs` | 帧长 50 ms 循环；按 `ScorePosition` 与判定线的关系选锚点；淡入 20 ms、停 160 ms、淡出 40 ms；命中和 miss 各有一组缩放序列，miss 加 ±5.73° 随机旋转 |

验证：
- 本机 21 款 stable 皮肤、36 款 lazer 皮肤在 4K、7K 下出帧不崩。
- ChiZeSQR 在 4K DT 回放上抽帧，最后与 lazer 录像对照。

#### L3.2c Argon 组件

源码目录 `osu.Game.Rulesets.Mania/Skinning/Argon/`：

- **note 与长条头**：`ArgonNotePiece`、`ArgonHoldNoteHeadPiece`。高 42，圆角 3.4，下部 82% 为强调色渐变，底部有圆条；note 上是 AngleDown 图标，长条头上是 20×5 的圆条。
- **长条尾**：`ArgonHoldNoteTailPiece`。
- **长条身**：`ArgonHoldBodyPiece`，强调色压暗 0.6。
- **按住层**：`ArgonHoldNoteHittingLayer`。叠加混合，对齐到 160 ms 的节拍点，在 80 ms OutSine 与 80 ms InSine 之间循环。
- **列背景**：`ArgonColumnBackground`。压暗 3、透明度 0.8，按键闪光规则与默认版相同。
- **判定线**：`ArgonHitTarget`。高 42×0.82，叠加白色 0.3。
- **按键区**：`ArgonKeyArea`。
  - 背景闪色、判定线颜色与边缘光、上下图标的缩放和边缘光，都有过渡；按下 70 ms，松开 800 ms。
  - 这块画在每列最顶层。
- **打击光**：`ArgonHitExplosion`。强调色向白色插值 0.8，光晕半径 60、圆度 40；200 ms 内淡出。
- **判定字**：`ArgonJudgementPiece`。
  - Torus 28 号字、字距 10、叠加混合，位置 Y = −180。
  - 命中时 1.8 s 内放大到 1.4；miss 时缩放、下落并旋转。
  - 命中还有环形爆炸：小环 3 或 4 个、大环 4 个，按判定档决定飞散距离。
  - ArgonPro 的 Great 以上不显示判定字。
- **舞台背景**：`ArgonStageBackground` 为空。

#### L3.2d 默认（Triangles）剩余部分

- **打击光** `DefaultHitExplosion`：
  - 大光晕从 0.8 宽在 200 ms 内展到 5 倍，400 ms 淡出。
  - 主光晕在 200 ms 内放大到 1.4。
  - 两条细光柱各有 ±15° 随机角度，改为带种子随机。
- **判定字** `DefaultManiaJudgementPiece` 及基类 `DefaultJudgementPiece`：25 号字；命中弹性放大后缩小淡出，miss 缩放、下落、旋转。

#### L3.2e 打击光与判定字的事件来源

- 从判定器事件里取每次判定的列、时刻和档位。
- 打击光按 lazer 的规则只在命中时触发，长条头尾也算（`Column.OnNewResult`）。
- 判定字只显示最近一次（`Stage.OnNewResult` 先清空再加）；长条本体的判定不显示（`DisplayResult = false`），头和尾的判定才显示。
- lazer 判定档的映射（Perfect/Great/Good/Ok/Meh/Miss）与现有判定器的 300g/300/200/100/50/miss 一一对应。

#### L3.2f 收尾

- **按节拍着色**：`ControlPointInfo.GetClosestBeatDivisor` 加 `BindableBeatDivisor.GetColourFor`。
- **新会话第一帧**：lazer 场景就绪前不画游玩帧。
- **不做的**：HD、FI、FL、Cover 等视觉 mod 的遮罩记进 BACKLOG；Random mod 需要回放里的种子，也记进 BACKLOG。

L3.2 验收：
- 三套元素的抽帧都有源码常量单测。
- stable 四帧逐像素一致。
- 等你提供录像后，与 lazer 实机录像逐帧对照。

### L3.3 HUD

#### 布局与摆放

- **来源**：组件来自 `MainHUDComponents` 目标。全局布局和 mania 规则集布局各一份。
  - 用户布局 json（L2 已能解析）优先，没有时用皮肤的默认布局。
  - 每层各自的 transformer 对 mania 有专门的默认布局。
- **摆放规则**：按 `SerialisedDrawableInfo` 摆放：锚点、原点、位置、缩放、旋转、宽高，以及 `UsesFixedAnchor`（为假时按位置自动推算最近的锚点）。
- **默认布局里的组件**：

| 皮肤 | 组件 |
|---|---|
| Argon | 楔形装饰两块、分数、血条、准确率、PP、歌曲进度、按键计数、等第显示 |
| Argon 的 mania 布局 | 排行榜在 (36, 115)；mania combo 顶部居中、Y=200、不显示标签；左右两个误差条，右侧水平翻转 |
| Triangles | 默认 combo、分数、准确率、血条、歌曲进度、按键计数、PP，以及排行榜和两个误差条 |
| Legacy（含 Classic） | 分数、准确率、歌曲进度、血条 |
| Legacy 的 mania 布局 | `LegacyManiaComboCounter`、排行榜、`LegacyBarHitErrorMeter` |

#### 组件（源码多在 `osu.Game/Screens/Play/HUD/`）

| 类别 | 组件 |
|---|---|
| 分数、准确率、combo | Argon / Default / Legacy 各版，`ArgonManiaComboCounter`、`LegacyManiaComboCounter`（按 `ComboPosition`、combo 字体前缀，断连时变色） |
| 血条 | `ArgonHealthDisplay`（含背景与条两部分）、`DefaultHealthDisplay`、`LegacyHealthDisplay` |
| 歌曲进度 | Argon / Default / Legacy 各版，含进度图 |
| 误差条 | `BarHitErrorMeter`、`ColourHitErrorMeter`、`LegacyBarHitErrorMeter` |
| 其他计数 | 按键计数（`KeyOverlay` 关时不显示）、等第显示、`UnstableRateCounter`、`BPMCounter`、判定计数器（`JudgementCounterDisplay`） |
| 装饰与文字 | `ArgonWedgePiece`、`TextElement`、`BeatmapAttributeText`、`SkinnableSprite`、方框元素等 |
| mod 显示 | `ModDisplay` / `SkinnableModDisplay` |
| PP | `ArgonPerformancePointsCounter`、`TrianglesPerformancePointsCounter` |
| 排行榜 | `DrawableGameplayLeaderboard`、`DrawableGameplayLeaderboardScore` |

- **PP**：移植 `osu.Game.Rulesets.Mania/Difficulty/` 下的难度计算（Strain、两个 Evaluator、预处理、`ManiaDifficultyCalculator`）和 `ManiaPerformanceCalculator`。
  - 计数器按 lazer 的做法，在每次判定后用到当前时刻为止的难度属性重算。具体机制待读源码确认。
  - 结果用 lazer 自己算出的星数和 pp 做抽样对账。
- **游玩内排行榜**：
  - 读 realm 的成绩表，需要给 realm 读取器补浮点、日期、嵌入对象列。
  - 按 `SoloGameplayLeaderboardProvider` 的规则取本地成绩并排序。
  - 当前玩家一行随分数实时换位，带动画。
- **需要网络的组件**：头像、国旗、观战列表等，按 lazer 离线时的样子画，或者不画并提示。具体以源码为准。
- **未实现的组件类型**：跳过不画，界面上给出不阻塞的提示，并记进 BACKLOG。

L3.3 验收：
- Argon、Triangles、ChiZeSQR 三套 HUD 抽帧与 lazer 录像对照。
- PP、星数与 lazer 自算值抽样对账。
- 排行榜读出的本地成绩条数与 lazer 选曲页一致。

### L3.4 覆盖层、休息段、背景

- **背景**：
  - 谱面背景按 DimLevel 压暗、BlurLevel 模糊（L1 的模糊层），本机压暗 1.0，就是全黑。
  - 不做 storyboard 和背景视频（D7）。
- **跳过按钮** `SkipOverlay`：
  - 按钮外观、进度和淡入淡出照源码。
  - 跳转时刻按 lazer 规则计算。lazer 回放是否记录跳过，以及 stable 回放在 lazer 画面下怎么跳，待读源码确认。
  - 沿用播放页现有的"跟随回放 / 自定义时刻 / 不跳过"开关。
- **休息段** `BreakOverlay` 与 `Break/` 目录：
  - 剩余时间圆环与数字、箭头、休息信息（准确率、等第）。
  - 休息时背景提亮（`LightenDuringBreaks`），HUD 在休息段的显隐按源码。
  - 需要先补谱面休息段的解析；stable 排行榜那条待办也依赖它。
- ~~**回放覆盖层** `ReplayOverlay` / `ReplaySettingsOverlay` / `PlaybackSettings`：顶部 Y=96 滚动消息与右侧回放控制面板。~~ 2026-12-07 用户要求渲染成玩家游玩的画面，整层不画（见本节末尾）。
- **失败层** `FailingLayer`：低血量时画面边缘变红，受 `FadePlayfieldWhenHealthLow` 控制。
- ~~**Kiai 喷泉** `KiaiGameplayFountains`：受 `StarFountains` 设置控制，本机开着。~~ 2026-12-05 用户决定不做：画面与 `fountain-shoot` 音效一并移除。
- **HUD 显示模式**：Never、HideDuringGameplay、Always 的切换逻辑照 `HUDOverlay`；"按住以打开菜单"按钮在回放里是否显示，待读源码确认。

L3.4 验收：带休息段、能跳过前奏的回放抽帧与录像对照。

2026-11-26 读源码后的修正与已批准决策（D1–D7 均按推荐）：
- 起点 = min(0, 首物件−2000, 首物件−AudioLeadIn, storyboard 最早事件)；跳过目标 = 首物件−3000；轨道在首物件−2000 前直接跳、无黑幕。
- lazer 回放不记录跳过；"跟随回放"对 stable 回放沿用其点击时刻，对 lazer 回放不跳。跳过按键盘键处理，按钮出现 1 秒后无鼠标移动即淡出。
- 右侧回放面板平时收起，只露齿轮；ReplayPlaybackControlsExpanded 只管面板内"播放"组。HUD 在回放里不因休息段隐藏；"按住打开菜单"按钮不可见。
- 2026-12-07 用户要求：回放渲染成玩家游玩的画面（PLAN D14 ⑦）。对照 lazer 源码 `osu.Game/Screens/Play/{ReplayPlayer,SubmittingPlayer,Player,HUDOverlay}.cs` 改动如下：
  - 不画回放覆盖层（滚动消息与齿轮），`ReplaySettingsOverlay` 设置不再读取。
  - mod 显示按 `HUDOverlay` 没有加载回放的分支：开场显示 2000 ms，再 200 ms 线性淡出（真实时间）。
  - `Player.updateGameplayState`：休息段、开始前与分数完成后之外都算"正在游玩"。HUD 为 HideDuringGameplay 时游玩中隐藏、其余时间显示，切换 300 ms OutQuint（真实时间）。
  - 游玩内排行榜的 CollapseDuringGameplay（布局 json 里按 `ToSnakeCase` 存为 `collapse_during_gameplay`，缺省开）在游玩中收起：右层宽度 500 ms OutQuint 缩到头像半宽，分数部件 200 ms 淡出、展开时 500 ms 淡入（HUD 的真实时间）。
  - "按住打开菜单"按钮的显隐与回放无关，仍不可见（本机 AlwaysShowHoldForMenuButton 关、光标不动）。
- 已提交：e593ec9（起点、跳过、休息段、storyboard 时间）、4d5579e（本地化与 Noto 回退）、L3.4b 背景、L3.4c 跳过按钮（含片尾按钮与 submit-select 确认音，2026-11-27 用户要求一并做）、L3.4d 休息段覆盖层与黑边、L3.4e 回放覆盖层与 mod 显示、L3.4f 失败层/喷泉/HUD 显示模式、L3.4g 收尾（自动验证已完成）。L3.4 待录像对照。

### L3.5 音频

- **倍率与变调**：
  - 从 lazer 回放附带的成绩 JSON 读 DT、HT、NC、DC 的 `speed_change` 和 `adjust_pitch`，替换现在固定的 1.5 / 0.75。
  - 开调整音高：变速同时变调（重采样）；关：保持音高的变速（现有拉伸）。
  - NC/DC 的节拍音效（NightcoreBeatContainer 一类）待读源码确认后补上。
  - 现在 lazer 回放带 NC/DC 时预览直接报错，这一步解除。
- **打击音**：
  - mania 在按键时播放该列最近物件的音效（`GameplaySampleTriggerSource`）；长条有滑动音效。
  - 取样按查找链：谱面音效关时不用谱面自带音效（本机关）；Legacy 皮肤用自己的音效；Argon、Triangles 读资源 DLL 里的 `Samples/Gameplay/...`。
  - 音量按 `HitsoundVolume`（本机 0.8）以及物件和控制点的音量。
- **偏移**：
  - 默认跟随 lazer 的 `AudioOffset`（本机 −140）和谱面单独偏移（realm 的 BeatmapUserSettings），播放页已有的偏移设置改过就以改过的为准。
  - `FramedBeatmapClock` 的平台偏移是否计入，待读源码确认。
- **混音**：走现有的离线混音管线，按毫秒排列。

L3.5 验收：
- 打击音时刻与 lazer 录像的音轨做互相关对齐。
- 开、关调整音高各导出一段，听感与 lazer 一致。

2026-11-27 读源码后的修正与已批准决策（四项均按推荐）：stable 渲染模式继续拒绝 NC/DC；音量照 lazer 混音器（音乐为 1，打击音 × 音效 ÷ 音乐 × 打击音音量，宿主存储 framework.ini）；平台偏移计入；打击音只做 lazer 模式。打击音不随倍率变调（只有 storyboard 音效吃频率调整）。
- 已提交：c08a626（L3.5a 倍率与 mod 图标）、5985bd0（L3.5b 变速变调与 NC/DC）、1f93f38（L3.5c–e 打击音、NC 节拍音、皮肤链音效查找）、L3.5f（偏移、确认音与喷泉音效）。用户已试听开、关调整音高的成片，实机录像对照仍在待办。[L3 完成记录](../../CHANGELOG.md)

---

## 4. L4 片头与结算

### L4.1 新版选曲页

源码在 `osu.Game/Screens/Select/`，lazer 新版选曲已合并到这里：

- **主体**：`SoloSongSelect`、`SongSelect`。
- **carousel**：`BeatmapCarousel` 和三个 `BeatmapCarouselFilter*`，面板 `Panel`、`PanelBeatmapSet`、`PanelBeatmap`、`PanelBeatmapStandalone`、`PanelGroup*`、`PanelSetBackground`、`PanelLocalRankDisplay`。
- **左侧**：
  - 标题楔 `BeatmapTitleWedge`（难度、统计、收藏）。
  - 元数据楔 `BeatmapMetadataWedge`（成功率、评分分布、标签）。
  - 排行榜楔 `BeatmapLeaderboardWedge` 与成绩行 `BeatmapLeaderboardScore`。
- **筛选与底栏**：`FilterControl`，底栏 `Screens/Footer/` 与 `FooterButton*`。
- **数据**：carousel 读 realm 谱面库，按本机的分组（RankedStatus）与排序（Difficulty）设置排列；选曲按本机 `BeatmapDetailTab` 打开详情或排行榜。本地范围读本地成绩，在线范围按离线访客显示空榜。
- **需要网络的信息**：工具栏默认显示离线访客。可在应用的「片头玩家资料」填写姓名和头像，保存后立即重建会话，显示在右上角并用于导出。游玩次数和收藏数显示 `-`，在线评分和失败率隐藏。
- **开场动作**：预览里用滚轮、上下方向键或点击切换同一谱面集的难度。Enter 和分组标题不记动作，最后回到回放难度自动确认。工具栏时钟以打开回放时的本地时间为起点，预览和导出共用。
- **背景**：选中谱面的背景。

2026-11-28 读源码后的修正与已批准决策：
- 本机设置：按上架状态分组、按难度排序、不含转谱、星数范围为默认（不筛选）、无收藏夹筛选、选曲背景不模糊、本地排行按分数。
- 按难度排序时不按谱面集合并（`ShouldGroupBeatmapsTogether`），每张图一块 `PanelBeatmapStandalone`；分组时只有选中项所在的组展开。
- 面板上的星数随当前 mod（回放的 DT）重算，排序仍用库里存的无 mod 星数。
- 顶部工具栏和在线信息按离线状态绘制。填写片头玩家资料时，工具栏用本地设置覆盖访客头像和名称。lazer 源码 `osu.Game/Overlays/Toolbar/ToolbarUserButton.cs` 的常驻资料只有姓名和头像，统计变化提示默认透明。排行榜和本地等第仍来自成绩记录。联网录像的差异记入录像对照待办。
- 2026-12-04 用反馈截图对应的《Sakura Trip 1.15x》核对本地姓名和头像。按 lazer 源码的工具栏布局，同一行放姓名和 32 单位的圆角头像。抽取预览 WebGPU 和原生 Vulkan 的同一帧，工具栏 RGB 通道最大差为 2 色阶。
- 开场从进入选曲页开始（楔形区滑入、音乐从预览点渐入），总长与 stable 选曲段相同，最后确认、按 `OnSuspending` 退场；PlayerLoader（L4.2）完成前直接进游玩。
- 片头动作编辑现在就做：只在回放谱面所属谱面集的各难度间切换，音乐与背景不变，最后回到回放谱面再确认。
- 右下角 logo 画节拍脉动与频谱；频谱用自算 FFT 近似 lazer 的音频库，记入近似清单。
- 分组按本机设置显示，已支持基准版 lazer 的 17 种方式。
- 进度：L4.1a 谱面库读取、筛选、排序、分组（`src-tauri/src/lazer/carousel.rs`）。
- 进度：L4.1b carousel 面板与滚动（`src-tauri/src/lazer_play/select/`，原生端 `src-tauri/src/lazer/select.rs`）。面板进出依赖历史，从上一块面板位置展开，按后进先出复用面板。步间按时间补齐，步进频率见 L4.1e。面板 DT 星数假定难度计算零耗时，在 150 ms 去抖后到达。
- 进度：L4.1c 标题与难度信息、详情头部、本地排行已接入共用场景。Joker 的 38 条本地成绩与游玩内排行逐行核对一致，选曲相关单测 30 项通过。用 release `render-frame` 对 Joker 出 1920×1080 的 250 ms 与 2200 ms 两帧，核对了成绩行进场、剪切、国旗、访客头像、S 等第配色及三项排行控件。lazer 源码 `Users/CoverBackground.cs` 对无封面网址的成绩使用黑色渐变，`Scoring/Legacy/ScoreInfoExtensions.cs` 对 mania 的两种分数显示模式均保留标准化总分。翻译键见 `Localisation/BeatmapLeaderboardWedgeStrings.cs`。
- 2026-11-28 用户确认：片头编辑只记录难度切换，Enter 和分组标题不产生动作；到游玩起点自动确认。工具栏时钟从打开回放的本地时间开始，预览和导出共用起点。
- 进度：L4.1d 筛选栏、底栏、离线工具栏和 logo 进入共用场景。选曲相关单测 36 项通过，Joker 的 release 出帧按 1920×1080 和 1440×1080 核对筛选值、底栏按钮、工具栏左右锚点和 logo 频谱。lazer 源码 `Rulesets/Mods/ModRateAdjust.cs` 只在指定了非默认速度时显示扩展数字；Joker 默认 DT 显示 DT 图标，mania 分数倍率为 `1.00x`。频谱近似及待核项见 BACKLOG。
- 进度：L4.1e 背景、试听、时间基准、片头动作编辑、去抖与退场接入共用场景。选曲段的场景时间改按真实毫秒（视频时间）计算，DT 下动画不再快 1.5 倍；试听从预览点前 30 ms 起播，按倍率播放并循环，音量 800 ms OutQuint 渐入。carousel 按用户机器上 lazer 更新线程的频率步进：osu-framework 源码 `Platform/GameHost.cs` 的 `updateFrameSyncMode` 在 Limit2x 下为刷新率的 4 倍，本机 165 Hz 屏即 660 Hz。新面板是否在屏幕内，按 lazer 源码 `Graphics/Carousel/Carousel.cs` 的 `updateDisplayedRange` 以面板上次绘制的位置判断，不含上下延伸区。用 Joker 的测试动作（片头 1650 ms 切到 Reg-3 再切回）出帧核对：长距离滚动途中面板在屏幕上、滚动停下后与默认画面一致，选曲相关单测 50 项通过。

- 进度：L4.1f 全量 444 项通过、2 项忽略，正式构建与 Joker DT 的出帧、成片音画核对通过，stable 夹具四帧逐像素一致。应用内操作、导出入口和实机录像对照待验，画面待用户过目。[选曲片头验证记录](../../CHANGELOG.md)

### L4.2 PlayerLoader 开场

- **源码**：`PlayerLoader`、`BeatmapMetadataDisplay`、`PlayerLoaderDisclaimer`（含癫痫警告），以及 `PlayerSettings/` 下的 `VisualSettings`、`AudioSettings`、`InputSettings` 面板。
- **画面**：曲目信息卡、加载转圈、右侧设置面板、背景的压暗与模糊过渡、进入游玩的过渡；时长与缓动照源码常量。
- **时间轴**：在选曲与游玩之间加一段 PlayerLoader 场景，接进现有的场景时间轴，预览与导出都按它算总时长。
- 进度：L4.2 代码完成（`src-tauri/src/lazer_play/select/loader/`，原生端 `src-tauri/src/lazer/select/loader.rs`）。回放加载页按 `ReplayPlayerLoader` 处理，片头 = 选曲 4200 谱面毫秒 + 加载页 2300 真实毫秒（每条声明 +500），按倍率换成谱面毫秒；会话的 `intro_ms` 同时供导出时间轴和前端时间轴使用，stable 不变。画面：曲目卡（logo 外框、标题、艺术家、缩略图与转圈、难度名与星数、来源和谱师、mod）、右侧三组设置、左侧声明、旧版返回按钮、底栏按钮依次下沉、工具栏在进入游玩时上滑；背景先模糊到 15、灰到 0.8，进游玩后按用户压暗与模糊过渡，视差按更新频率阻尼回落；Player 入场为 0.7→1 缩放、先透明 250 ms 再淡入；加载页在游玩画面下方淡出。音频：试听放到进入游玩，加载页期间按 `AudioFilter` 加低通与高通。近似见 BACKLOG 的 L4.2 条目，验证见 [加载页验证记录](../../CHANGELOG.md)。

### L4.3 结算页

- **用哪个界面**：`ReplayPlayer.CreateResults` 创建的是旧版 `SoloResultsScreen`（`osu.Game/Screens/Ranking/`），以它为准。`RankingV2/` 下另有可皮肤化的 `SoloResultsScreenV2`，基准版本的回放流程里没有用到，先不做（待读源码确认是否有入口）。
- **展开面板**：
  - 顶部 `ExpandedPanelTopContent`：头像、玩家名。
  - 中部 `ExpandedPanelMiddleContent`：
    - 准确率圆环动画 `AccuracyCircle`、`GradedCircles`、`RankBadge`、`RankText`。
    - 分数滚动 `TotalScoreCounter`。
    - 统计 `HitResultStatistic`、`ComboStatistic`、`AccuracyStatistic`、`PerformanceStatistic`（用 L3.3 的 PP）。
    - 日期 `PlayedOnText`。
- **其他**：
  - 面板列表 `ScorePanelList`、`ScorePanel`：左侧收起的本地成绩面板。
  - 按钮：回放里不显示重试；2026-12-07 起按游玩后的结算（`SubmittingPlayer`）在回放按钮后加 300 宽的绿色重试按钮。
  - 背景：谱面背景。
- **动画时刻**：按源码常量断言。
- 2026-11-30 读源码后的确认：`RankingV2/` 在基准 tag 中不存在，只有旧版 `SoloResultsScreen`。回放进入结算时 `player` 存在且不是机器人，面板按 `withFlair` 播放完整动画。`ScreenStack.Push` 先把结算页设为当前屏再挂起 Player，`Player.fadeOut` 因此不改背景：用户压暗保留，结算页加模糊 10、整屏灰到 0.5。结算页不隐藏覆盖层，工具栏 500 ms 滑回，旧版返回按钮弹出；底栏是 #333 条和回放、收藏夹、收藏三个按钮。成绩列表按选曲页的范围（本机为本地）和精确 mod 设置取本地成绩，回放成绩只出现一次，按总分排序，左右是收起面板。
- 进度：L4.3 代码完成（场景端 `src-tauri/src/lazer_play/select/results/`，原生端 `src-tauri/src/lazer/select/results.rs`）。展开面板：40 → 360×586 的 200 ms 缩放，300 ms 后上下层分开、内容 50 ms 淡入；头像与用户名、标题与艺术家、准确率圆环（背景环、渐变指针 3000 ms OutPow10、分级圆 800 ms、徽章按 `inverseEasing` 依次出现并闪光、等第字 1950 ms 出现带发光与闪光）、总分滚动、星数与难度图标与 mod、统计项每隔 200 ms 出现并滚动、底部日期。收起面板：名次、头像、用户名、六档判定、最大连击、准确率、难度图标与 mod、总分与等第。结算段时长、游玩到结算的衔接和音效留给 L4.4。近似见 BACKLOG 的 L4.3 条目，验证见 [结算页验证记录](../../CHANGELOG.md)。

### L4.4 UI 音效与场景衔接

- **音效**：选曲、PlayerLoader、结算的界面音效读资源 DLL，例如结算页计数滴答、等第出现的音效。具体文件名待读源码确认。
- **衔接**：选曲 → PlayerLoader → 游玩 → 结算的切换过渡，与现有导出时间轴合并。
- 2026-11-30 读源码确认的音效：选曲页每次激活面板都播 `SongSelect/select-difficulty`（`playActivationSound` 的去抖从不记录播放时刻，实际不去抖），确认时另播 `SongSelect/confirm-selection`；排行每次 `SetScores` 对可见行在 200 + 30·i ms 播 `SongSelect/leaderboard-score`（声像 −0.3，频率 0.98–1.02）。加载页与游玩入场没有新音效。结算页：进场 `UI/overlay-pop-in`、头像区 `Results/score-panel-top-appear`；准确率圆环 443 ms `swoosh-up`（音量 0.4），450–1950 ms 逐帧节流的 `score-tick`（间隔 18 → 300 ms、频率 1 → 1 + 准确率、音量 0.6 → 1，OutSine 3000 ms），徽章 `badge-dink`（第六个为 `-max`，频率 +0.05 递增），1950 ms 等第冲击，2495 ms 掌声（音量 0.8，B 及以上先找皮肤的 `applause`）。首个展开面板在加载前就已展开，不播 `score-panel-focus`。
- 进度：L4.4 代码完成。游玩段在判定完成后 1050 真实毫秒推送结算页（会话 `duration_ms`），推送后 250 ms 游玩画面在结算页下淡出。按 lazer 源码 `BreakTracker.cs`，判定完成后进入休息状态，开启休息提亮时背景在 800 ms 内减轻 30 个百分点的压暗。结算复用这张背景，再做亮度减半和模糊。lazer 结算段为 6500 真实毫秒（会话 `outro_ms`，前端时间轴同步），音乐不压低，不再混 stable 皮肤掌声。界面音效由会话生成 cue 表（`lazer_play/select/sounds.rs`，原生端 `lazer::select::ui_sounds`），导出与预览共用，cue 新增频率字段。近似见 BACKLOG 的 L4.4 条目，验证见 [音效与衔接验证记录](../../CHANGELOG.md)。
- 2026-12-03 用《Shikanoko Norinori Koshitantan [UwU]》1× 和《Reg-5 Joker》DT 回放核对流速与结算衔接。流速 16、32 的音符位置有变化，判定时刻一致，恢复默认后的帧逐像素还原。两条回放的结算首帧承接游玩末帧的背景亮度，预览 WebGPU 与原生 Vulkan 采样帧的 RGB 通道中超过 99.98% 相差至多 1 色阶。DT 成片抽帧确认使用 32，四段音轨和调整前的成片对齐到采样点。`build-all.cmd -Test` 通过，画面待用户过目。
- 2026-12-04 撤回取消片尾提亮的修改。该修改使《Break 1.3x》在本机 100% 背景压暗的设置下整段结算背景全黑。lazer 源码 `Player.cs`、`BackgroundScreenStack.cs` 和 `ResultsScreen.cs` 显示，推入结算页时会沿用休息状态的背景，再在其上做结算压暗和模糊。按过目反馈，渲染器从最后一判完成的画面起停止绘制空轨道的整列底色，这是对 lazer 原版的局部调整。
- 2026-12-04 用反馈截图对应的《Break 1.3x (Jack) [0.9x Rate]》核对预览和导出。结算首帧延续游玩末帧的背景亮度，模糊和亮度减半后仍能看到谱面背景。用该回放的 1× 和《Reg-5 Joker》的 DT 验证滑块 32.0、32.1 与恢复默认，手调会改变音符位置，判定记录一致，恢复后逐像素还原。MP4 抽帧确认使用手调值，四段音轨与修复前成片对齐到采样点。画面待用户过目。
- 2026-12-04 用同一条《Break 1.3x (Jack) [0.9x Rate]》验收轨道底色。片尾提亮初期和结算前的抽帧中，轨道底色区域与单独绘制的谱面背景逐像素一致，判定圈仍可见。MP4 抽帧同样移除了矩形，抽检的四段音轨偏移均为 0 个采样点。`build-all.cmd -Test` 通过，画面待用户过目。

### 补齐批次（2026-12-01）

L4.4 之后补齐了游玩段 HD/FI/Cover 遮罩与 FL 手电筒、realm 字符串列表与收藏夹解码、结算页收藏夹按钮、carousel 全部 17 种分组方式、详情页签元数据楔形区、左栏标题与艺术家滚动，以及 carousel 与结算页的旧版 Triangles 徽章底纹。[lazer 补齐批次验证记录](../../CHANGELOG.md)

L4 验收：动画时刻有源码常量断言，录像对照，用户过目。

---

## 5. 需要你提供的录像

在 lazer `2026.1117.0` 下录制，1080p60，尽量少压缩：

1. **皮肤对照**：同一个回放（最好是带长条、有休息段、能跳过前奏的 DT 回放），分别在 Argon、Triangles、ChiZeSQR 下完整录一遍，从选曲开始，到结算动画结束为止。
2. **自定义倍率**：一条 HT 或非 1.5 倍的 DT 回放，开、关"调整音高"各录一段。
3. **选曲页**：在 `2026.1117.0-lazer` 用同一张 Joker 谱面并开启 DT，录制从进入选曲到开始游玩，途中切换一次难度。离线录制便于对照访客工具栏。

L3.2 不需要等录像就能开工。录像用于最后的对照。

## 6. 风险与未决

- **工作量**：HUD 和选曲页的组件多，最容易超出估计。
- **字体**：FontAwesome 的 `.fnt` 若是文本格式，需要补解析器；Torus 的字形页上传要新写。
- **realm 列类型**：排行榜要的浮点、日期、嵌入对象列还没解码过，需要对照 realm-core 的格式（只看格式，不搬代码）。
- **WebGPU / WebGL2 性能**：Argon 的边缘光和遮罩在预览里能否维持帧率，要在应用里实测。
- **判定差异**：现有判定器的 lazer 窗口族与 lazer 的长条规则不完全相同时，画面状态（变灰、冻结时刻）会和录像有细小差异，按录像逐条核对。

## 7. 可选的缩范围顺序

想早点用上时，按这个顺序做，前两项做完就能试用：

1. L3.2b Legacy 元素（你的 ChiZeSQR）。
2. L3.3 里的 Legacy HUD（分数、准确率、进度、血条、mania combo、误差条、排行榜）。
3. L3.4 覆盖层，L3.5 音频。
4. L4 结算，然后 PlayerLoader，然后选曲页。
5. Argon、Triangles 元素与 HUD，PP 计数器。
