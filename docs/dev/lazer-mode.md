# lazer 渲染模式

> 给开发者和 AI 编码助手看：lazer 渲染模式（可在「设置 → 画面 → 画面模式」切换）的设计约定——资源从哪来、皮肤怎么解析、场景与时间轴、音频规则。行为出处只有两种：**lazer 源码**（注明文件路径，基准 tag `2026.1117.0-lazer`）和 **lazer 实机录像对照**（基准版本下录制）。界面侧见 [frontend.md](frontend.md)，stable 模式的画面见 [rendering.md](rendering.md)。

## 1. 总则

- **画面**按 osu!lazer 的界面画：新版选曲片头（含 PlayerLoader）、游玩、结算。
- **渲染模式与回放来源互不绑定**。打开回放时默认切到回放来源的模式，之后仍可手动切换（[frontend.md](frontend.md) §13）。
- **计分跟随回放本身**：stable 规则的回放用 lazer 画面时，仍按 stable 的判定窗口打分。
- **行为照 lazer 源码移植**，连怪行为也照搬，比如长条松手后冻结长度。
- 预览（WASM）与导出（原生）共用 `src-tauri/src/lazer_play/` 里同一份场景代码。原生端负责解析皮肤、读本机设置与贴图字节，再交给场景绘制。

## 2. 资源来源

全部在运行时从本机 lazer 安装读取，不入库、不分发：

| 来源 | 取什么 |
|---|---|
| `osu.Game.Resources.dll` | 原版贴图、界面与游玩音效样本、Torus 位图字体（CC-BY-NC；Torus / Venera 需商业授权，界面字体因此不用它们） |
| `osu.Framework.dll` | FontAwesome、Roboto 字体 |
| `client.realm`（只读） | 谱面库、文件名 ↔ 哈希映射、已装皮肤、本地成绩 |
| `game.ini` 与 realm 里的规则集设置 | 卷速、下落方向、HUD 模式、DimLevel / BlurLevel、打击音量、皮肤 / 颜色 / 音效的查找开关等 |
| `framework.ini`（宿主存储） | 本地化、窗口模式、显示器和分辨率 |

桌面端可在启动页或「设置 → 资源库」指定含 `client.realm` 的数据目录。自动检测读取 `storage.ini` 的 `FullPath`，空值使用默认目录（lazer 源码 `osu.Game/Configuration/StorageConfigManager.cs`）。命令行工具始终自动检测。手选目录只改变数据读取位置，资源 DLL 仍从本机安装目录读取。

没装 lazer 时 lazer 模式不可用：启动回退 stable 并提示；已存的配置保留，装好后恢复。

预览切回 stable 时，即使处于 CPU 管线，也立即撤销 lazer 场景的纹理槽和模糊目标，释放独占解码图片、待用评级、换肤缓存及场景音效。stable 仍引用的像素和纹理继续使用。WASM 已扩大的线性内存可供后续解码复用，容量不随场景释放而减小。

再次切入 lazer 时，按当前皮肤栈重新请求场景，恢复片头动作，不改变计分模式。切换前尚未完成的请求不可覆盖当前画面。加载失败时，换肤沿用仍有效的场景；没有有效场景则提示并切回 stable，保留已保存的画面偏好。

[本机谱面库测试](../../src-tauri/tests/lazer_realm.rs)按谱包的 `Files` 核对音频。谱面写有音频名但包内未列出时，应解析为空。已列出的音频必须解析到正确的存储路径且文件存在。回放按存储哈希核对路径，文件确实缺失时检查最近列表已排除该条目。其他读取错误、解析失败和谱面 MD5 不符仍会报错。依据为 lazer 源码 `osu.Game/Beatmaps/BeatmapSetInfoExtensions.cs`、`osu.Game/Extensions/ModelExtensions.cs` 和 `osu.Game/Scoring/ScoreInfo.cs`。

## 3. 皮肤链

- **贴图模式**。跟随游戏和手动 HD 都沿用 lazer 自身的取图规则，Legacy 皮肤优先 `@2x`，谱面皮肤只按原名称查找。依据为基准版本的 lazer 源码 `osu.Game/Skinning/LegacySkin.cs` 与 `osu.Game/Skinning/LegacyBeatmapSkin.cs`。应用提供的手动 SD 选项只让外置 Legacy 皮肤优先使用本层普通图，缺失时仍可使用 `@2x`。内置资源和谱面皮肤维持原规则。预览与导出的分辨率均不参与选图。
- **皮肤栈**（[frontend.md](frontend.md) §8）是在 lazer 的皮肤源链上插入多层用户皮肤，每层按 lazer 规则解析。栈底垫 lazer 自身的回退——有 legacy 层时先 Classic，最后 Triangles——不用应用内置的默认皮肤。
- **游玩元素有三套渲染族**：Legacy（按 skin.ini 查找链）、Argon、默认的 Triangles。贴图与动画按 lazer 的 `GetTexture` / `GetAnimation` 规则从查找链取；判定动画只在提供它的那一层里找。
- [内置皮肤测试](../../src-tauri/tests/lazer_skin_chain.rs)按本机资源清单核对 Retro 的 Great 判定。Retro 自带 `mania-hit300.png` 时取本层 1 倍图，缺少时回退到 Classic 的 `mania-hit300@2x.png`。检查提供层、文件名和缩放倍数。依据为 lazer 源码 `osu.Game/Skinning/SkinManager.cs` 和 `osu.Game.Rulesets.Mania/Skinning/Legacy/ManiaLegacySkinTransformer.cs`。
- **HUD 组件按布局 json 摆放**：锚点、原点、位置、缩放、旋转；`UsesFixedAnchor` 为假时按位置推算最近的锚点。每套皮肤族有自己的默认布局。
- **自定义判定计数器**使用当前时刻的六档判定快照。普通版和 Argon 版都支持横排、竖排、隐藏最高判定和仅显示 Miss。依据为基准版本的 lazer 源码 `osu.Game/Screens/Play/HUD/JudgementCounter/{JudgementCounterDisplay,JudgementCounter}.cs` 和 `osu.Game/Skinning/Components/{ArgonJudgementCounterDisplay,ArgonJudgementCounter}.cs`。
- **自定义按键时长条**按每列的按下和松开时刻绘制。按住时条形增长，松开后保持长度向上移动，顶部逐渐淡出。`flow_duration` 按真实毫秒计，默认 500，可设 250–4000。`show_trigger_name` 控制 B1、B2 等标签，`accent_colour` 设置条形颜色。回拖时从已有的按键序列二分定位可见区间，保留更早开始的长按。组件锚在右上角时，mod 图标按完整组件高度避让，不随按键起伏。该组件单独兼容 `2026.1223.1-lazer`，依据为该版本的 lazer 源码 `osu.Game/Screens/Play/HUD/{FlowKeyCounterDisplay,FlowKeyCounter,KeyCounterActionTrigger}.cs` 和 `osu.Game/Screens/Play/HUDOverlay.cs`。
- 上述组件仅在 `MainHUDComponents.json` 的自定义布局中启用，不改变三套默认布局。旧版游戏程序集缺少类型时，[布局解析](../../src-tauri/src/lazer/skin/layout.rs)仅为 `osu.Game` 程序集中的这三个完整类型名提供兼容。其他无法解析的类型仍会使整份布局失效。
- **视觉 mod**（HD / FI / FL / Cover）的遮罩按 lazer 绘制。

## 4. 场景与时间轴

成片仍是选曲、谱面、结算三段（[frontend.md](frontend.md) §6）。lazer 模式的特殊之处：

- **选曲段** = 新版选曲 + PlayerLoader。加载页从进场起固定 2300 真实毫秒，随后进入游玩。会话把片头总长写进 `intro_ms`，前端时间轴与导出共用。
- **动画按真实毫秒计算**，DT 下不加速。carousel 面板的步进频率取本机刷新率的 4 倍（osu-framework `Platform/GameHost.cs` 里 `updateFrameSyncMode` 的 Limit2x 档）。
- **游玩起点** = min(0, 首物件 − 2000, 首物件 − AudioLeadIn, storyboard 最早事件)。
- **跳过目标** = 首物件 − 3000（`lazer_play/skip.rs`，对应 lazer 的 `SkipOverlay`）。lazer 回放不记录跳过：「跟随回放」对 lazer 回放不跳；stable 回放沿用它的点击时刻。
- **结算段** = 结算页 6500 真实毫秒（会话的 `outro_ms`，按倍率折算成谱面毫秒）。判定完成后 1050 真实毫秒推送结算页（lazer `Player.RESULTS_DISPLAY_DELAY` 的 1000 + 成绩面板的 50 ms 重复）；推送后游玩画面在结算页下方淡出。

片头动作的编辑与确认规则见 [frontend.md](frontend.md) §12。

## 5. 游玩画面

选择「跟随 osu!」时，从 `framework.ini` 读取窗口模式。窗口用 `WindowedSize`，全屏用 `SizeFullscreen`，无边框或全屏尺寸为 `9999x9999` 时取 `LastDisplayDevice` 对应显示器的物理像素。渲染器按主屏在前、其余屏幕按系统枚举顺序匹配。再读取 `game.ini`，当 `Scaling` 为 `Everything`、`ExcludeOverlays` 或 `Gameplay` 时，宽高分别乘以 `ScalingSizeX` 和 `ScalingSizeY`。整段视频采用游玩区比例，忽略位置偏移和界面缩放。依据为 lazer 源码 `osu.Framework/Configuration/FrameworkConfigManager.cs`、`osu.Game/Configuration/OsuConfigManager.cs`、`osu.Game/Graphics/Containers/ScalingContainer.cs`、`osu.Game/OsuGame.cs` 和 `osu.Game/Screens/Play/Player.cs`。

渲染器切换画幅时，按新宽度重新计算舞台和 HUD 的布局。选曲、加载和结算使用同一画布，选曲列表的点击位置和音效也按该画幅计算。

- **轨道颜色**与 stable 共用「设置 → 皮肤」里的手动配色。[游玩场景](../../src-tauri/src/lazer_play/scene.rs)只替换选中列的底色，手动 A 直接表示不透明度。跟随皮肤的列继续用原有底色。Argon 和 Argon Pro 保留圆角，Triangles 在手动半透明或全透明的列下方留出背景，保留列间黑色。Legacy 仅对皮肤定义的底色应用两次 Alpha。按键光效、物件和长条颜色独立于手动配色。皮肤默认画法依据为 lazer 源码 `osu.Game.Rulesets.Mania/UI/Components/{DefaultStageBackground,DefaultColumnBackground}.cs` 和 `osu.Game.Rulesets.Mania/Skinning/{Argon/ArgonColumnBackground,Legacy/LegacyStageBackground}.cs`。
- **回放视角 = 玩家游玩**：不画回放覆盖层（顶部滚动消息、回放设置齿轮）；HUD 显隐、mod 图标显示、游玩内排行榜的收起，都按「没加载回放的 Player」处理。旧版结算页在回放按钮旁多画一个重试按钮，stable 模式的结算页右上角同样画。新版结算页按回放布局保留观看回放按钮，隐藏重试。
- **卷速**：可见时长 = 11485 ÷ 卷速 × 倍率 × (768 − 判定线位置) ÷ (768 − 124.8)，钳在 1–11485（lazer `DrawableManiaRuleset.updateTimeRange`，移植在 `lazer_play/timing.rs`）。卷速设置范围 1–40、精度 0.1，前端的流速滑块同精度。
- **SV 滚动**用 lazer 的 Sequential 算法，以最常见的拍长为基准。
- **随机数**：lazer 用无种子随机的地方（打击光角度、判定环飞散方向等），改为按判定的（时间, 列）播种、按时间闭式计算。分布相同，而且任意跳帧结果一致（`lazer_play/judgement.rs`）。
- **背景暗化**默认跟随本机 lazer 的 `DimLevel`。在「快捷调整」中手动调整后，[游玩场景](../../src-tauri/src/lazer_play/scene.rs)按 `DimLevel = 1 − 亮度` 更新画面和加载页滑杆，点暗化数值旁的恢复按钮可撤销覆盖。模糊（`BlurLevel`）和休息段提亮（`LightenDuringBreaks`）仍跟随本机设置。不绘制故事板画面与背景视频（D7）。
- **失败层**（低血量时轨道变淡）和 **HUD 显示模式**（Never / HideDuringGameplay / Always）照 lazer。

### 5.1 lazer 回放的准确率与计分

- **判定**：计分模式为 lazer 时，单点与长条头按对称的半毫秒窗口判定，同列下一颗开始后不能再按上一颗。长条头尾各算一次，漏头也算 Miss；松键判定窗扩大到 1.5 倍，漏头或断条后尾判最高为 50。
- **ACC**：MAX / 300 / 200 / 100 / 50 / Miss 分别计 305 / 300 / 200 / 100 / 50 / 0 分，分母是已判数量 × 305。
- **分数**。连击份与准确率份相加后先取整，乘 mod 倍率后再取整，两次遇到正好半分都取偶数。原生 lazer 成绩使用扩展 JSON 的 mod 列表和设置，缺失或无法解析时沿用旧版位掩码。HT / DC 按速度向下取到十分位计算，默认 0.75 倍速的计分倍率约为 0.3。CL 和键数 mod 还要考虑成绩版本。依据为 lazer 源码（`2026.1117.0-lazer`）的 `osu.Game/Rulesets/Scoring/{ScoreProcessor,ScoreMultiplierCalculator}.cs` 与 `osu.Game.Rulesets.Mania/Scoring/ManiaScoreMultiplierCalculator.cs`。
- **依据**：lazer 源码 `osu.Game.Rulesets.Mania/` 下的 `Scoring/ManiaHitWindows.cs`、`Scoring/ManiaScoreProcessor.cs`、`UI/OrderedHitPolicy.cs` 和 `Objects/Drawables/Drawable{Note,HoldNote,HoldNoteTail}.cs`。

同一根长条的条身只判一次。首次过早松手会断连，重抓后再次过早松手仍会结束画面上的按住状态，但不会再次断连或扣血。漏头和条身掉落分别处理，尾判仍按松键时间结算。依据为 lazer 源码（`2026.1117.0-lazer`）的 `osu.Game.Rulesets.Mania/Objects/Drawables/{DrawableHoldNote,DrawableHoldNoteBody}.cs`。

**边界尾判的估算**。lazer 存回放时把按键时刻舍入到整数毫秒（`osu.Game/Scoring/Legacy/LegacyScoreEncoder.cs`），所以松键落在判定窗边界 ±0.5 ms 内的尾判，重判可能和当时差一档。渲染器的做法：

1. 先独立重判。
2. 只有原生 lazer 回放的成绩统计与文件头相符、并且所有档位差额都能由这类边界尾判在相邻两档间的移动解释时，才按时间均匀分配这些尾判，让计数对上。
3. 漏头、断条、强制到期不参与；有一处解释不通就整体放弃，保留原重判。

分配是渲染器的估算，不是逐键的原始记录：它不改按键时间，不覆盖结算的 ACC，也不保证总分逐分相同。`replay-check --score-mode lazer` 会同时打印分配前的六档 `raw` 和估算调整的尾判数 `inferred_releases`（见 [cli.md](cli.md)）。

## 6. 音频

- **倍率**：从 lazer 回放成绩 JSON 读取 `speed_change`。DT / HT 的 `adjust_pitch` 开启时用重采样变速并改变音高，关闭时用保调拉伸。NC / DC 分别固定 `1.5×` 和 `0.75×` 的音高，自定义速度再用保调拉伸补足。例如 `0.7× DC` 的保调倍率为 `0.7 / 0.75`。依据 lazer 源码 `osu.Game/Rulesets/Mods/{RateAdjustModHelper,ModNightcore,ModDaycore}.cs`。
- **混音增益**与 stable 画面共用[三级音量](audio.md)。歌曲走音乐音量，回放内的按键音、自动采样、倒计时与结算音等走效果音量。lazer 的 `HitsoundVolume` 只用于按键音与原有 NC 鼓点。
- 普通打击音不随倍率变调。谱面内的 `Sample` 按变速 Mod 的速度调整播放频率，独立于歌曲保调设置。依据为 lazer 源码 `2026.1117.0-lazer` 的 `osu.Game/Storyboards/Drawables/DrawableStoryboardSample.cs`、`osu.Game/Rulesets/Mods/ModRateAdjust.cs`。
- **偏移**默认跟随 lazer 的 AudioOffset 与平台偏移，再加谱面单独偏移。手动调整时，全局偏移取自「设置 → 音频」，单曲偏移取自「设置 → 音频」或「快捷调整」。
- **界面音效**读本机 lazer（[frontend.md](frontend.md) §16）。结算页音效由会话生成时刻表（`lazer_play/select/sounds.rs`），预览与导出共用同一份。

变速与重采样的实现在 [audio.md](audio.md)。

## 7. 选曲与结算要点

- **carousel** 读 realm 谱面库，分组与排序按本机 lazer 的设置。「按难度排序」时不按谱面集合并（lazer `ShouldGroupBeatmapsTogether`），每个难度一块独立面板；分组排序时只有选中项所在的组展开。
- **面板上的星数**随当前 mod 重算（150 ms 去抖，lazer `SongSelect.DIFFICULTY_CALCULATION_DEBOUNCE`）；排序仍用库里存的无 mod 星数。
- **试听**从谱面预览点起播、按当前倍率播放；确认时播确认音。
- **玩家显示名**取自「片头玩家资料」的名字，留空时用当前回放的玩家名。顶部工具栏、游玩排行榜的本人行和新旧结算页共用这个名字。工具栏头像单独设置，上传或清除头像不影响名字。其他玩家的名字保持原样。本地成绩匹配与去重仍使用原始回放信息，排名和判定不受影响。

### 7.1 结算页

lazer 模式的基准仍为 `2026.1117.0-lazer`。新版结算单独对照 `2026.1223.1-lazer` 的 **lazer 源码** `osu.Game/Screens/Play/ReplayPlayer.cs`、`osu.Game/Configuration/OsuConfigManager.cs` 和 `osu.Game/Screens/RankingV2/SoloResultsScreenV2.cs`。建立场景时读取本机 `game.ini` 的 `UseResultsV2`，默认关闭。GPU 预览与导出共用同一份[结算布局和成绩](../../src-tauri/src/lazer_play/select/results/mod.rs)。这个开关不改变计分规则，和 Score V2 判定相互独立。

| 条件 | 结算首屏 |
|---|---|
| 开关关闭、缺失或没有有效值 | 旧版 `SoloResultsScreen`，本谱的本地成绩列表中只显示一次当前回放的成绩 |
| 开关开启，全局皮肤栈任一层含自定义 `Results.json` | 记录警告，回退到旧版结算页 |
| 开关开启，使用 Argon、Argon Pro 或 Triangles 的默认布局 | 共享新版布局，左侧显示谱面、玩家、总分、判定统计和模组，右侧显示分段评级环与 Classic 评级图 |
| 开关开启，使用 Classic、Retro 或其他 Legacy 皮肤的默认布局 | 新版 Legacy 首屏，成绩面板、数字和评级图按皮肤栈取材，血量曲线取自回放 |

渲染器在 4:3 下把新版 Argon、Argon Pro 和 Triangles 的分数面板与评级圆一起等比缩小，避免总分挡住评级。顶栏与底栏仍铺满画面。16:10 和 16:9 保留原尺寸。

[布局选择](../../src-tauri/src/lazer/skin/chain.rs)跳过谱面皮肤，按全局皮肤栈顶层选取默认布局。游玩 HUD 的 `MainHUDComponents.json` 不影响这个选择。新版只绘制默认首屏及其入场动画，底栏按钮只作展示，不进入排名、更多统计或目录等扩展页。新版不为结算列表额外查询其他本地成绩。布局依据为上述新版的 **lazer 源码** `osu.Game/Skinning/{ArgonSkin,TrianglesSkin,LegacySkin,SkinnableContainer}.cs`。

- **资源回退**。本机缺少评级图时用文字显示评级。Legacy 的装饰图缺失时省略。[血量曲线](../../src-tauri/src/lazer/select/results.rs)从 `.osr` 的血量记录按 2 的幂次间隔抽取，最多保留 101 个点。没有有效记录时不画曲线，保留皮肤提供的图框。依据为上述新版的 **lazer 源码** `osu.Game/Screens/RankingV2/Legacy/LegacyRankingHealthGraph.cs`。
- **评级贴图**。新版结算独占的评级图在场景交接时保留压缩数据或解析后的缓存引用，首次进入结算时按 `lazer_final` 的实际评级解码并上传。拖回游玩后再次进入可复用，计分模式改变时按需补载。同文件另有用途时正常加载，避免其他元素缺图。预览与导出共用此路径。
- **游玩界面淡出**。新旧结算页共用 250 毫秒的淡出动画。直接跳入结算时，若提前查询成绩使 HUD 事件记录不全，[会话](../../src-tauri/src/session/lazer.rs)会先补全 HUD 历史。淡出期间动画继续播放，判定停在结算起点。
- **背景**沿用游玩结束时的暗化、休息提亮和本机模糊设置。只有旧版额外叠加模糊 10（`ResultsScreen.BACKGROUND_BLUR`）并把亮度降到一半。最后一次判定后隐藏空轨道的整列底色，让谱面背景透出。
- **音效**按布局从本机加载，缺失的样本跳过。音乐保持原音量。以推送结算页为零点，Argon 和 Triangles 在 240 毫秒开始滚分，290 毫秒开始填环，2740 毫秒显示评级，3285 毫秒播放掌声。Legacy 在启动入场动画时播放掌声。依据为上述新版的 **lazer 源码** `osu.Game/Skinning/IAnimatableSkinnable.cs`、`osu.Game/Screens/RankingV2/Argon/{ArgonTotalScorePanel,ArgonScoreRankDisplay,GradedCirclesV2}.cs`、`osu.Game/Screens/RankingV2/Legacy/LegacyRankingGrade.cs` 和 `osu.Game/Screens/RankingV2/SkinnableApplauseSample.cs`。

## 8. 与 stable 模式的差异（速查）

| 项 | stable 模式 | lazer 模式 |
|---|---|---|
| 皮肤栈底层 | 应用内置的默认皮肤 | lazer 自身回退（Classic → Triangles） |
| 背景暗化 | 默认全暗，可单独调整 | 默认跟随本机 lazer，可单独调整并恢复跟随 |
| 游玩 HUD、判定条、进度条 | 前端的「判定条」「进度条」设置 | lazer 的布局 json 与本机设置 |
| 片头 | stable 选曲页，固定 4200 谱面毫秒 | 新版选曲 + PlayerLoader（`intro_ms`） |
| 结算段 | 6500 谱面毫秒，皮肤掌声 | 6500 真实毫秒，按结算布局和评级安排界面音效与掌声 |
| NC / DC | 按 osu 官方 wiki 实现（NC 升调加鼓点） | 按回放成绩 JSON 的倍率与变调设置 |

---

[返回文档索引](../README.md)
