# lazer 渲染模式设计约定

本文记录 lazer 渲染模式（设置「高级 → 渲染模式」可切换）的设计约定：资源来源、皮肤链、场景组成与音频规则。行为出处只允许两种：**lazer 源码**（注明源文件路径；基准 tag `2026.1117.0-lazer`）与 **lazer 实机录像对照**（基准版本下录制）。界面侧（悬浮窗、时间轴、快捷键）见 [frontend-redesign-spec.md](frontend-redesign-spec.md)。

## 1. 总则

- 画面按 osu!lazer 的界面画：新版选曲片头（含 PlayerLoader）、游玩、结算。渲染模式与回放来源互不绑定；打开回放时默认切到回放来源的模式，之后仍可手动切换（见前端规格 §13）。
- 计分跟随回放本身，与画面模式无关：stable 规则的回放用 lazer 画面时，仍按 stable 判定窗口打分。
- 按源码移植，不做「改进」：缓动、时长、颜色、锚点照抄，lazer 的怪行为也照抄（如长条松手后冻结长度）。
- 预览（WASM）与导出（原生）共用 `src-tauri/src/lazer_play/` 的同一份场景代码；原生端负责解析皮肤、读本机设置与贴图字节，交给场景绘制。

## 2. 资源来源（全部运行时从本机 lazer 安装读取，不入库、不分发）

- `osu.Game.Resources.dll`：原版贴图、界面与游玩音效样本、Torus 位图字体（CC-BY-NC；Torus / Venera 需商业授权，界面字体因此不用它们）。
- `osu.Framework.dll`：FontAwesome、Roboto 字体。
- `client.realm`（只读）：谱面库、文件名↔哈希映射、已装皮肤、本地成绩。
- 设置读取：`game.ini` 与 realm 的规则集设置（卷速、下落方向、HUD 模式、DimLevel / BlurLevel、打击音量、皮肤/颜色/音效查找开关等）；宿主存储 `framework.ini`（本地化等）。
- 未装 lazer 时 lazer 模式不可用：启动回退 stable 并提示，已存配置保留，装好后恢复。

## 3. 皮肤链

- 皮肤栈（前端规格 §8）= 在 lazer 的皮肤源链上插入多层用户皮肤，每层按 lazer 规则解析；栈底垫 lazer 自身回退（有 legacy 层先 Classic，最后 Triangles），不用应用的内置默认皮肤。
- 游玩元素三套渲染族：Legacy（skin.ini 查找链）、Argon、默认 Triangles。贴图与动画按 lazer 的 `GetTexture` / `GetAnimation` 规则从查找链取，判定动画只在提供它的那一层里找。
- HUD 组件按布局 json 摆放（锚点、原点、位置、缩放、旋转；`UsesFixedAnchor` 为假时按位置推算最近锚点），每套皮肤族有各自的默认布局。
- 视觉 mod（HD / FI / FL / Cover）的遮罩按 lazer 绘制。

## 4. 场景与时间轴

成片仍是选曲｜谱面｜结算三段（前端规格 §6），lazer 模式的特殊点：

- **选曲段** = 新版选曲 + PlayerLoader：加载页自进场起固定 2300 真实毫秒，随后进游玩。会话把片头总长写进 `intro_ms`，前端时间轴与导出共用。
- 选曲场景的动画时间按**真实毫秒**计算（DT 下动画不加速）；carousel 面板的步进频率按本机刷新率的 4 倍（osu-framework `Platform/GameHost.cs` `updateFrameSyncMode` 的 Limit2x 档）。
- **游玩起点** = min(0, 首物件−2000, 首物件−AudioLeadIn, storyboard 最早事件)；**跳过目标** = 首物件−3000（`lazer_play/skip.rs`，对应 lazer `SkipOverlay` 语义）。lazer 回放不记录跳过：「跟随回放」对 lazer 回放不跳，stable 回放沿用其点击时刻。
- **结算段** = 结算页 6500 真实毫秒（会话 `outro_ms`，按倍率折算成谱面毫秒）：判定完成后 1050 真实毫秒推送结算页（lazer `Player.RESULTS_DISPLAY_DELAY` 1000 + 成绩面板 50 ms 重复），推送后游玩画面在结算页下方淡出。
- 片头动作编辑与确认规则见前端规格 §12。

## 5. 游玩画面

- 回放视角 = 玩家游玩：不画回放覆盖层（顶部滚动消息、回放设置齿轮）；HUD 显隐、mod 图标显示、游玩内排行榜收起按「未加载回放的 Player」处理；结算页在回放按钮旁多画一个重试按钮（stable 模式的结算页右上角同样画）。
- **卷速**：可见时长 = 11485 ÷ 卷速 × 倍率 × (768 − 判定线位置) ÷ (768 − 124.8)，钳在 1–11485（lazer `DrawableManiaRuleset.updateTimeRange`；移植于 `lazer_play/timing.rs`）。卷速设置范围 1–40、精度 0.1（前端流速滑块同精度）。
- SV 滚动用 lazer 的 Sequential 算法，以最常见拍长为基准。
- **随机数**：lazer 用无种子随机的地方（打击光角度、判定环飞散方向等）改为按判定的（时间, 列）播种、按时间闭式计算——分布相同，且任意跳帧结果一致（`lazer_play/judgement.rs`）。
- 背景：压暗与模糊读本机 lazer 的 DimLevel / BlurLevel，休息段提亮（LightenDuringBreaks）；不做 storyboard 与背景视频（PLAN D7）。
- 失败层（低血量时轨道变淡）与 HUD 显示模式（Never / HideDuringGameplay / Always）照 lazer。

### 5.1 lazer 回放的准确率

- 计分模式为 lazer 时，单点与长条头按对称的半毫秒窗口判定，同列下一颗开始后不能再按上一颗。长条头尾各算一次，漏头也算 Miss；松键判定窗扩大到 1.5 倍，漏头或断条后尾判最高为 50。ACC 按 MAX / 300 / 200 / 100 / 50 / Miss 分别计 305 / 300 / 200 / 100 / 50 / 0 分，分母是已判数量 × 305。依据：lazer 源码 `osu.Game.Rulesets.Mania/` 下的 `Scoring/ManiaHitWindows.cs`、`Scoring/ManiaScoreProcessor.cs`、`UI/OrderedHitPolicy.cs` 和 `Objects/Drawables/Drawable{Note,HoldNote,HoldNoteTail}.cs`。
- lazer 源码 `osu.Game/Scoring/Legacy/LegacyScoreEncoder.cs` 把回放按键时刻舍入到整数毫秒。渲染器先独立重判；只有原生 lazer 回放的成绩统计与文件头相符，且所有档位差额都能由松键时刻 ±0.5 ms 内的相邻两档解释时，才按时间均匀分配这些边界尾判。漏头、断条、强制到期不参与，不能整体对齐就保留原重判。分配是渲染器的估算，不是逐键原始记录；不改按键时间，不覆盖结算 ACC，也不保证总分逐分相同。
- `replay-check --score-mode lazer` 的 `raw` 是分配前的六档计数，`inferred_releases` 是估算调整的尾判数。对账时同时看这两项和最终六档，不把约束后的相符当成原始判定完全一致。

## 6. 音频

- **倍率**：lazer 回放读成绩 JSON 里 DT / HT / NC / DC 的 `speed_change` 与 `adjust_pitch`；开「调整音高」= 变速同时变调（重采样），关 = 保调变速。
- **混音增益**按 lazer 混音器：音乐恒为 1，打击音增益 = 音效音量 × 打击音音量 ÷ 音乐音量（`lazer_play/settings.rs`）；界面与其它效果音同理。
- 打击音不随倍率变调（只有 storyboard 音效吃频率调整）；NC 节拍音（kick / clap / hat / finish）照 lazer。
- **偏移**：跟随 lazer 的 AudioOffset 与平台偏移，再加谱面单独偏移；播放页改过的以前端设置为准。
- 界面音效读本机 lazer（前端规格 §16）；结算页音效由会话生成 cue 表（`lazer_play/select/sounds.rs`），预览与导出共用同一时刻表。

## 7. 选曲与结算要点

- carousel 读 realm 谱面库，分组与排序按本机 lazer 设置；「按难度排序」时不按谱面集合并（lazer `ShouldGroupBeatmapsTogether`），每难度一块独立面板；分组排序时只有选中项所在的组展开。
- 面板上的星数随当前 mod（回放的 DT 等）重算（150 ms 去抖，lazer `SongSelect.DIFFICULTY_CALCULATION_DEBOUNCE`），排序仍用库里存的无 mod 星数。
- 试听音频从谱面预览点起播、按当前倍率播放；确认时播确认音。
- 顶部工具栏按离线访客绘制；设置的「片头玩家资料」覆盖访客的姓名与头像。
- 结算页是回放流程实际使用的旧版 `SoloResultsScreen`（基准 tag 无 RankingV2）；回放成绩在该谱的本地成绩列表中只出现一次。
- 结算背景沿用游玩结束时的压暗与休息提亮状态，再叠加结算页自己的模糊 10（lazer `ResultsScreen.BACKGROUND_BLUR`）与整屏灰到一半；从最后一判完成起不再画空轨道的整列底色，让提亮后的谱面背景透出（这是对 lazer 原版画法的局部调整）。
- lazer 结算段音乐不压低、不混 stable 皮肤掌声。

## 8. 与 stable 模式的差异（速查）

| 项 | stable 模式 | lazer 模式 |
|---|---|---|
| 皮肤栈底层 | 应用内置默认皮肤 | lazer 自身回退（Classic → Triangles） |
| 背景明暗 | 回放面板「背景暗化」滑杆 | 本机 lazer DimLevel / BlurLevel |
| 游玩 HUD / 判定条 / 进度条 | 前端「判定条」「进度条」设置 | lazer 布局 json 与本机设置 |
| 片头 | stable 选曲页（固定 4200 谱面毫秒） | 新版选曲 + PlayerLoader（`intro_ms`） |
| 结算段 | 6500 谱面毫秒，皮肤掌声 | 6500 真实毫秒，无掌声，cue 表音效 |
| NC / DC | 按 osu 官方 wiki 实现（NC 升调加鼓点） | 按回放成绩 JSON 的倍率与变调设置 |
