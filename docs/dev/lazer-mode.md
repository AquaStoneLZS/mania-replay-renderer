# lazer 渲染模式

> 给开发者和 AI 编码助手看：lazer 渲染模式（设置「高级 → 渲染模式」可切换）的设计约定——资源从哪来、皮肤怎么解析、场景与时间轴、音频规则。行为出处只有两种：**lazer 源码**（注明文件路径，基准 tag `2026.1117.0-lazer`）和 **lazer 实机录像对照**（基准版本下录制）。界面侧见 [frontend.md](frontend.md)，stable 模式的画面见 [rendering.md](rendering.md)。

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
| `framework.ini`（宿主存储） | 本地化等 |

没装 lazer 时 lazer 模式不可用：启动回退 stable 并提示；已存的配置保留，装好后恢复。

[本机谱面库测试](../../src-tauri/tests/lazer_realm.rs)按谱包的 `Files` 核对音频。谱面写有音频名但包内未列出时，应解析为空。已列出的音频必须解析到正确的存储路径且文件存在。回放按存储哈希核对路径，文件确实缺失时检查最近列表已排除该条目。其他读取错误、解析失败和谱面 MD5 不符仍会报错。依据为 lazer 源码 `osu.Game/Beatmaps/BeatmapSetInfoExtensions.cs`、`osu.Game/Extensions/ModelExtensions.cs` 和 `osu.Game/Scoring/ScoreInfo.cs`。

## 3. 皮肤链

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

- **回放视角 = 玩家游玩**：不画回放覆盖层（顶部滚动消息、回放设置齿轮）；HUD 显隐、mod 图标显示、游玩内排行榜的收起，都按「没加载回放的 Player」处理。结算页在回放按钮旁多画一个重试按钮；stable 模式的结算页右上角同样画。
- **卷速**：可见时长 = 11485 ÷ 卷速 × 倍率 × (768 − 判定线位置) ÷ (768 − 124.8)，钳在 1–11485（lazer `DrawableManiaRuleset.updateTimeRange`，移植在 `lazer_play/timing.rs`）。卷速设置范围 1–40、精度 0.1，前端的流速滑块同精度。
- **SV 滚动**用 lazer 的 Sequential 算法，以最常见的拍长为基准。
- **随机数**：lazer 用无种子随机的地方（打击光角度、判定环飞散方向等），改为按判定的（时间, 列）播种、按时间闭式计算。分布相同，而且任意跳帧结果一致（`lazer_play/judgement.rs`）。
- **背景暗化**默认跟随本机 lazer 的 `DimLevel`。回放面板手动调整后，[游玩场景](../../src-tauri/src/lazer_play/scene.rs)按 `DimLevel = 1 − 亮度` 更新画面和加载页滑杆，点「恢复跟随 lazer」可撤销覆盖。模糊（`BlurLevel`）和休息段提亮（`LightenDuringBreaks`）仍跟随本机设置。不做 storyboard 与背景视频（D7）。
- **失败层**（低血量时轨道变淡）和 **HUD 显示模式**（Never / HideDuringGameplay / Always）照 lazer。

### 5.1 lazer 回放的准确率

- **判定**：计分模式为 lazer 时，单点与长条头按对称的半毫秒窗口判定，同列下一颗开始后不能再按上一颗。长条头尾各算一次，漏头也算 Miss；松键判定窗扩大到 1.5 倍，漏头或断条后尾判最高为 50。
- **ACC**：MAX / 300 / 200 / 100 / 50 / Miss 分别计 305 / 300 / 200 / 100 / 50 / 0 分，分母是已判数量 × 305。
- **依据**：lazer 源码 `osu.Game.Rulesets.Mania/` 下的 `Scoring/ManiaHitWindows.cs`、`Scoring/ManiaScoreProcessor.cs`、`UI/OrderedHitPolicy.cs` 和 `Objects/Drawables/Drawable{Note,HoldNote,HoldNoteTail}.cs`。

**边界尾判的估算**。lazer 存回放时把按键时刻舍入到整数毫秒（`osu.Game/Scoring/Legacy/LegacyScoreEncoder.cs`），所以松键落在判定窗边界 ±0.5 ms 内的尾判，重判可能和当时差一档。渲染器的做法：

1. 先独立重判。
2. 只有原生 lazer 回放的成绩统计与文件头相符、并且所有档位差额都能由这类边界尾判在相邻两档间的移动解释时，才按时间均匀分配这些尾判，让计数对上。
3. 漏头、断条、强制到期不参与；有一处解释不通就整体放弃，保留原重判。

分配是渲染器的估算，不是逐键的原始记录：它不改按键时间，不覆盖结算的 ACC，也不保证总分逐分相同。`replay-check --score-mode lazer` 会同时打印分配前的六档 `raw` 和估算调整的尾判数 `inferred_releases`（见 [cli.md](cli.md)）。

## 6. 音频

- **倍率**：lazer 回放读成绩 JSON 里 DT / HT / NC / DC 的 `speed_change` 与 `adjust_pitch`。开「调整音高」= 变速同时变调（重采样），关 = 保调变速。
- **混音增益**按 lazer 混音器：音乐恒为 1，打击音增益 = 音效音量 × 打击音音量 ÷ 音乐音量（`lazer_play/settings.rs`）；界面与其它效果音同理。
- 打击音不随倍率变调（只有 storyboard 音效吃频率调整）；NC 节拍音（kick / clap / hat / finish）照 lazer。
- **偏移**：跟随 lazer 的 AudioOffset 与平台偏移，再加谱面单独偏移；播放页改过的以前端设置为准。
- **界面音效**读本机 lazer（[frontend.md](frontend.md) §16）。结算页音效由会话生成时刻表（`lazer_play/select/sounds.rs`），预览与导出共用同一份。

变速与重采样的实现在 [audio.md](audio.md)。

## 7. 选曲与结算要点

- **carousel** 读 realm 谱面库，分组与排序按本机 lazer 的设置。「按难度排序」时不按谱面集合并（lazer `ShouldGroupBeatmapsTogether`），每个难度一块独立面板；分组排序时只有选中项所在的组展开。
- **面板上的星数**随当前 mod 重算（150 ms 去抖，lazer `SongSelect.DIFFICULTY_CALCULATION_DEBOUNCE`）；排序仍用库里存的无 mod 星数。
- **试听**从谱面预览点起播、按当前倍率播放；确认时播确认音。
- **顶部工具栏**按离线访客绘制；设置的「片头玩家资料」可以覆盖访客的姓名与头像。
- **结算页**保留旧版 `SoloResultsScreen`，回放成绩在该谱的本地成绩列表里只出现一次。基准版本已有 `RankingV2`，回放流程仍使用旧版。依据为 lazer 源码 `osu.Game/Screens/Play/ReplayPlayer.cs` 和 `osu.Game/Screens/RankingV2/SoloResultsScreenV2.cs`。
- **新版结算页**在 `2026.1223.1-lazer` 中由 `UseResultsV2` 控制，默认关闭，见该版本的 lazer 源码 `osu.Game/Screens/Play/ReplayPlayer.cs` 和 `osu.Game/Configuration/OsuConfigManager.cs`。渲染器不跟随这个开关，预览与导出均不支持新版结算页。
- **结算背景**沿用游玩结束时的压暗与休息提亮状态，再叠加结算页自己的模糊 10（lazer `ResultsScreen.BACKGROUND_BLUR`）与整屏灰到一半。从最后一个判定完成起不再画空轨道的整列底色，让提亮后的谱面背景透出来——这是对 lazer 原版画法的局部调整。
- **结算段**的音乐不压低，也不混 stable 的皮肤掌声。

## 8. 与 stable 模式的差异（速查）

| 项 | stable 模式 | lazer 模式 |
|---|---|---|
| 皮肤栈底层 | 应用内置的默认皮肤 | lazer 自身回退（Classic → Triangles） |
| 背景暗化 | 默认全暗，可单独调整 | 默认跟随本机 lazer，可单独调整并恢复跟随 |
| 游玩 HUD、判定条、进度条 | 前端的「判定条」「进度条」设置 | lazer 的布局 json 与本机设置 |
| 片头 | stable 选曲页，固定 4200 谱面毫秒 | 新版选曲 + PlayerLoader（`intro_ms`） |
| 结算段 | 6500 谱面毫秒，皮肤掌声 | 6500 真实毫秒，无掌声，时刻表音效 |
| NC / DC | 按 osu 官方 wiki 实现（NC 升调加鼓点） | 按回放成绩 JSON 的倍率与变调设置 |

---

[返回文档索引](../README.md)
