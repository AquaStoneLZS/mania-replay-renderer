# stable 皮肤资源覆盖表

[ElementKind](../../src-tauri/src/skin/mod.rs) 有 **61 个变体**。表按源码顺序编号，按预览传输批次分组。列号、数字、等级、动画帧不重复计数。第 58 项另列全部 9 个子项。这里核查渲染器的实际实现，原版兼容性和最终像素需要分别取证。布局字段见[布局覆盖表](skin-layout-coverage.md)，查找规则见[皮肤](skin.md)。

## 如何追一张图

1. [布局](../../src-tauri/src/skin/layout.rs)提供列图、舞台图和字体前缀。[皮肤栈](../../src-tauri/src/skin/mod.rs)的 `load_elements` 逐层解析，`resolve_stack` 决定来源。一般先在本层找指定名、默认名及允许的替代图，再找下一层。表中列出的独立特效、固定名和版本分支优先按各自规则检查。
2. [共享读取](../../src-tauri/src/play_input.rs)的 `read_skin_files` 传递选图清单和所需文件。[导出](../../src-tauri/src/export.rs)直接收集字节。[预览](../../src-tauri/src/commands/preview.rs)的 `load_skin_payload` 按 `family_of` 分批，同一路径只在最早需要的批次发送。预览批次顺序为构造 **0** → 选曲 **2** → 结算 **1**，批次不限制使用场景。
3. [会话构造](../../src-tauri/src/session/builder.rs)的 `session_skin` 经 `load_selection` 取得原生选图结果。预览为延迟资源保留名称，用 `skin_texture_slots` 将同一文件映射到各用途和帧。应分别核对清单中的来源层、文件名和帧序，以及延迟加载前后的解码状态和绘制时实际引用的纹理槽。
4. [场景选择](../../src-tauri/src/session/stable.rs)决定何时构建绘制列表。舞台静态层由 [StageRenderer](../../src-tauri/src/render/mod.rs) 生成，GPU 同样使用这张底图。下表以完整 GPU 路径为准。[stable CPU 降级预览](../../src-tauri/src/session/cpu.rs)仅画舞台，选曲和结算停在游玩边界，不能用它验证这些场景、HUD 或排行榜。

**读表方法**　“逐帧”表示绘制处调用 `texture_anim` 或 `meta_anim`，静态图也可走此路径。“静态”表示只取静态表。“首帧”表示传入时间 0。最后一列写明已有断言的层次，或给出仍需做的对照。查到路径、生成绘制指令和测到像素变化是三种不同证据。这里列举仓库用例，不代表已逐项运行。

有两类资源尤其容易被误判为已显示。`ScoreComma` 有字符映射，但现有分数字符串不含逗号。`RankingReplay` 有绘制分支，但会话没有启用该分支。玩家视角保留重试按钮。准确率的小数点固定用 `ScoreDot`，排行榜的千分位另用 `ScoreEntryGlyph`。

## 构造批 0 · 34 类

舞台动态绘制见 [GPU 绘制列表](../../src-tauri/src/gpu/drawlist.rs)和 [CPU 舞台](../../src-tauri/src/render/mod.rs)。`i` 为从 0 起的列号，`k` 为默认键色分组。按键、音符和舞台元素的配置键均位于 `[Mania]`。

| 编号 | 元素 | 读取和选择 | 绘制条件与位置 | 已有断言或待核对照 |
|---:|---|---|---|---|
| 1 | `Key` | `KeyImage{i}`，默认 `mania-key{k}` | 未按下时逐帧画键位，层次受 `KeysUnderNotes` 控制 | 指令检查键位与音符顺序，待测自定义松开图 |
| 2 | `KeyDown` | `KeyImage{i}D`，缺图可取本列松开图 | 按键位掩码切换，逐帧 | 解析检查层内回退，待比对按下前后单列 |
| 3 | `Note` | `NoteImage{i}`，默认 `mania-note{k}` | 可见且未隐藏的短音符，按谱面时间逐帧 | CPU 像素和 GPU 槽均有动画用例 |
| 4 | `NoteHead` | `NoteImage{i}H`，可取本列音符图 | 长条头逐帧，按持有、松开和漏击状态选择 | CPU 像素检查按住、松开、补按 |
| 5 | `NoteBody` | `NoteImage{i}L`，可取头图 | 按 `NoteBodyStyle` 平铺或拉伸，持有时逐帧 | CPU 像素检查纹理相位，指令检查透明和解码失败 |
| 6 | `NoteTail` | `NoteImage{i}T`，可取头图 | 长条尾逐帧，按尾部翻转和可见区裁剪 | CPU 像素检查尾部翻转和透明边，指令检查 UV |
| 7 | `StageLeft` | `StageLeft`，默认 `mania-stage-left` | 静态层，右缘贴舞台左侧 | CPU 像素检查尺寸，普通图与编号帧并存时用普通图 |
| 8 | `StageRight` | `StageRight`，默认 `mania-stage-right` | 静态层，左缘贴舞台右侧 | CPU 像素检查尺寸，普通图与编号帧并存时用普通图 |
| 9 | `StageBottom` | `StageBottom`，默认 `mania-stage-bottom` | 逐帧，覆盖按键与音符，位于击打光效下方 | CPU 像素检查黑色遮挡与透明帧，指令检查反向锚点 |
| 10 | `StageHint` | `StageHint`，默认 `mania-stage-hint` | 静态层，图像中心对齐 `HitPosition` | 按静态名取图，`JudgementLine` 独立叠在其上 |
| 11 | `WarningArrow` | `WarningArrow`，默认 `mania-warningarrow`，只查单图 | GPU 的 `push_warning_arrows` 按警示时刻绘制，未解码时生成替代图 | 指令检查卷轴时钟与镜像，待测透明图和坏图 |
| 12 | `StageLight` | `StageLight`，默认 `mania-stage-light` | 按下时逐帧乘色，松开后衰减 | CPU 像素和 GPU 指令检查混合方式 |
| 13 | `LightingN` | `LightingN`，默认 `lightingN` | 命中后短时逐帧加色 | CPU 像素和 GPU 指令检查光效 |
| 14 | `LightingL` | `LightingL`，默认 `lightingL` | 持有或补按时循环，松开时冻结选帧再淡出 | CPU 像素检查释放时的帧，指令检查衰减 |

[游玩 HUD](../../src-tauri/src/gpu/hub_draw.rs) 按最新判定选择一张图，在 `ScorePosition` 附近逐帧显示。结算页另取第 32 项。`P`、`C` 分别代表 `[Fonts]` 中的 `ScorePrefix` 和 `ComboPrefix`，缺省均为 `score`。

| 编号 | 元素 | 读取和选择 | 绘制条件与位置 | 已有断言或待核对照 |
|---:|---|---|---|---|
| 15 | `Hit0` | `Hit0`，默认 `mania-hit0` | Miss，使用独立缩放曲线 | 待测一次漏击，避开下一次判定覆盖 |
| 16 | `Hit50` | `Hit50`，默认 `mania-hit50` | 判定下标 4 | 待测 50 专属色块 |
| 17 | `Hit100` | `Hit100`，默认 `mania-hit100` | 判定下标 3 | 待测 100 专属色块 |
| 18 | `Hit200` | `Hit200`，默认 `mania-hit200` | 判定下标 2 | 待测 200 专属色块 |
| 19 | `Hit300` | `Hit300`，默认 `mania-hit300` | 判定下标 1 | 待与 300g 分别换图 |
| 20 | `Hit300g` | `Hit300g`，默认 `mania-hit300g` | 判定下标 0 | 指令检查 HUD，槽检查动画与结算首帧共用文件 |
| 21 | `ScoreDigit` | `P-0` 至 `P-9` | HUD 分数与准确率用首帧，结算分数和统计用静态图 | 指令检查数字间距、滚分，待测多帧字形在两场景的差异 |
| 22 | `ScoreComma` | `P-comma` | 两处字符映射均接受逗号，当前 HUD 和结算格式串不产生逗号 | 只确认到字符映射，排行榜千分位用第 53 项 |
| 23 | `ScoreDot` | `P-dot` | 准确率小数点，HUD 首帧、结算静态 | 待用独立颜色核对两场景 |
| 24 | `ScorePercent` | `P-percent` | 准确率百分号，HUD 首帧、结算静态 | 指令检查 HUD 布局，待核结算透明覆盖 |
| 25 | `ScoreX` | 固定最上层的 `P-x` 逐层查单图，允许缺失 | 结算判定数量及最大连击的后缀 | 解析检查跨层前缀，指令检查判定数量 |
| 26 | `ComboDigit` | `C-0` 至 `C-9` | HUD 连击大于零时取首帧，缩放和淡出由绘制处处理 | 指令检查连击动画，待用不同分数和连击前缀对照 |
| 27 | `ScorebarBg` | `scorebar-bg` | 预旋转后逐帧画在舞台右侧 | 上传像素检查旋转，指令检查透明底图 |
| 28 | `ScorebarColour` | `scorebar-colour` | 逐帧，根据血量裁剪和乘色 | 指令检查透明底图下的填充及边界 |
| 42 | `MenuButtonBackground` | `menu-button-background` | 选曲榜单、曲目行和游玩榜单共用静态底板 | 待用同一花纹核对三个位置及缺图替代 |
| 51 | `Countdown` | `ready`、`count3`、`count2`、`count1`、`go` | [开场计划](../../src-tauri/src/intro.rs)有倒计时才加载，逐帧，缺图可用文字 | 会话检查有无倒计时的槽，待测逐张坏图 |
| 52 | `PlaySkip` | `play-skip` | 开场有跳过按钮才加载，逐帧画在右下 | 会话检查可跳和不可跳，待测跳过前后 |
| 53 | `ScoreEntryGlyph` | `scoreentry-*`，14 个可选字形 | [游玩榜单](../../src-tauri/src/gpu/scoreboard_draw.rs)启用且有其他成绩时用静态字形画分数、连击和名次，缺图取字体。当前使用数字、逗号和 x | 待核千分位和缺字，点及百分号暂无输入 |
| 54 | `ScoreboardExplosion` | `scoreboard-explosion-1`、`-2`，本机独立特效优先 | 游玩榜单超越时在原排名处叠加两张静态图 | 解析检查独立特效，待测实际超越和回拖 |
| 55 | `EditorRateArrow` | 只读本机独立特效 `editor-rate-arrow` | [误差条](../../src-tauri/src/gpu/score_meter.rs)用静态箭头，缺图画三角形 | 解析排除用户图，指令检查有图和无图 |

## 结算批 1 · 12 类

除 Mod 图标外，入口均为 [build_results_draw_list](../../src-tauri/src/gpu/results_draw.rs)。面板版本取决于顶层皮肤。结算动画可能改变位置、缩放或透明度，即使贴图本身只取静态图。

| 编号 | 元素 | 读取和选择 | 绘制条件与位置 | 已有断言或待核对照 |
|---:|---|---|---|---|
| 29 | `RankingPanel` | `ranking-panel` | 静态底板，按布局版本选择纵坐标 | 指令检查旧布局位置，选图测试排除同名编号帧 |
| 30 | `RankingTitle` | `ranking-title` | 右上标题，静态 | 待在标题完全入场后换图 |
| 31 | `RankingGraph` | `ranking-graph` | 静态曲线框，血量曲线另画 | 已有曲线长度测试，框图需独立对照 |
| 32 | `RankingHit` | 根目录六档 `mania-hit*-0` 优先，其次 `mania-hit*`，不取游玩自定义路径 | 静态标签按档位错峰出现，透明标签可隐藏 | 解析及槽检查独立标签和游玩动画共用首帧 |
| 33 | `RankingMaxCombo` | `ranking-maxcombo` | 优先第 0 帧，缺失时用普通图，数值独立绘制 | 待仅替换标签并核对数值保留 |
| 34 | `RankingAccuracy` | `ranking-accuracy` | 优先第 0 帧，缺失时用普通图，数值独立绘制 | 待仅替换标签并核对数值保留 |
| 35 | `RankingPerfect` | `ranking-perfect` | 仅满连时显示，优先第 0 帧，缺失时用普通图 | 待对照满连和断连，避开入场淡入 |
| 36 | `RankingBackgroundOverlay` | `ranking-background-overlay`，独立特效优先，否则只查栈底 | 静态遮罩旋转并加色，用户层同名图不会胜出 | 解析检查独立特效，待测无客户端 |
| 37 | `RankingGrade` | `ranking-x/xh/s/sh/a/b/c/d`，普通 X 可用 `ranking-ss` | 结算按终局评级延迟解码大图，只有 SS 和 S 可用银色图 | 会话测试检查银色条件、缓存持有、损坏图、直接定位和重复进入 |
| 38 | `RankingRetry` | `ranking-retry`，回退 `pause-retry` | 静态，`watching_replay` 为假时取此按钮 | 指令覆盖互斥分支，真实会话默认走这里 |
| 39 | `RankingReplay` | 新布局取 `pause-replay`，旧布局先查 `ranking-replay` | 静态，仅 `watching_replay` 为真时选用 | 测试手工置真。渲染器采用玩家视角，显示重试按钮 |
| 56 | `ModIcon` | `selection-mod-<枚举名小写>`，按启用且未被覆盖的 Mod 选取 | [Mod 行](../../src-tauri/src/gpu/mod_icons.rs)在游玩和结算均取静态图，缺槽时可用缩写 | 槽顺序有测试，待核游玩早于后台批、坏图与缺图的差别 |

## 选曲批 2 · 15 类

入口为 [选曲绘制列表](../../src-tauri/src/gpu/songselect_draw.rs)及[选曲控件](../../src-tauri/src/gpu/songselect_draw/controls.rs)。[选曲数据](../../src-tauri/src/songselect_data.rs)在读文件前筛选需要的小评级。

| 编号 | 元素 | 读取和选择 | 绘制条件与位置 | 已有断言或待核对照 |
|---:|---|---|---|---|
| 40 | `SongselectTop` | `songselect-top` | 静态顶栏 | 解析检查用户层优先，待核宽屏边缘 |
| 41 | `SongselectBottom` | `songselect-bottom` | 静态底栏 | 待核不同画幅和透明底栏 |
| 43 | `SelectionNorecords` | `selection-norecords` | 榜单为空时居中画静态图，缺图可用奖杯和文字 | 待对照空榜和有成绩 |
| 44 | `SelectionMode` | `selection-mode` | 底栏第一个按钮，逐帧 | 解析检查跨层选择，待测动画 |
| 45 | `SelectionMods` | `selection-mods` | 底栏第二个按钮，逐帧 | 待与第 56 项分别换图 |
| 46 | `SelectionRandom` | `selection-random` | 底栏第三个按钮，逐帧 | 待核宽屏和窄屏位置 |
| 47 | `SelectionOptions` | `selection-options` | 底栏第四个按钮，逐帧 | 待核透明覆盖 |
| 48 | `Star` | `star` | 有星级数据时在难度行重复画静态图 | 星级计算有测试，待核小数星和无数据 |
| 49 | `ModeManiaSmall` | `mode-mania-small` | 模式钮上方，静态原尺寸，可能含整页装饰 | 待核整页装饰对分类栏的遮挡 |
| 50 | `ModeMania` | `mode-mania` | 有可见像素时在中心加色画静态水印 | 待仅换水印并比对中心及边界 |
| 57 | `SelectionTab` | `selection-tab` | 静态，宽高决定按普通标签还是整页装饰下的高亮绘制 | 待测标准、特殊比例与全透明三种 |
| 58 | `SelectExtra` | 9 个可选子项，见下表 | 单图，按各自入口选择 | 不进入普通缺图报告，需逐子项检查 |
| 59 | `Cursor` | `cursor` | 静态图跟随动作移动，锚点受 `CursorCentre` 控制 | 待测自定义光标与中心图的组合 |
| 60 | `MenuBack` | `menu-back` | 选曲和结算共用，左下逐帧，原版遮罩分支另见下表 | 指令检查锚点，槽检查延迟上传的每帧 |
| 61 | `RankingGradeSmall` | `ranking-{x,s,a,b,c,d}-small`，X 可取 `ranking-ss-small` | 本地榜和难度行按需保留普通静态徽章，难度行也用于银牌缺图回退 | 文件表检查未用徽章与音符共用路径，待核实际缩小采样 |

### SelectExtra 子项

| 子项 | 文件名 | 消费条件与待核对照 |
|---|---|---|
| `Logo` | `menu-osu` | 只在本机原版标记层查找，右下角按节拍缩放，核对无该层时不画 |
| `BackLayer` | `back-button-layer` | 只在原版标记层查找，上层有 `MenuBack` 时跳过。核对透明自定义按钮不被替换 |
| `Forum` | `rank-forum` | 选曲底层装饰，核对后绘制的大图是否遮住 |
| `CursorMiddle` | `cursormiddle` | 随光标居中，上层自定义光标会阻止原版中心图补入，核对自定义两图 |
| `StarBurst` | `star2` | 展开难度后短时加色，核对收起和透明图 |
| `LevelBar` | `levelbar` | 有玩家等级、与底图均解码时按进度裁切，核对零进度和半满 |
| `LevelBackground` | `levelbar-bg` | 与填充图成对绘制，核对单独缺任意一张时的纯色替代 |
| `SilverX` | `ranking-xh-small` | 银色 SS 难度行优先，核对普通 X 回退和透明占位 |
| `SilverS` | `ranking-sh-small` | 银色 S 难度行优先，核对普通 S 回退和透明占位 |

## 回归入口与仍需核查的边界

| 证据层次 | 对应用例和判据 |
|---|---|
| 名称和传递 | [skin](../../src-tauri/tests/skin.rs)、[skin_stack](../../src-tauri/tests/skin_stack.rs)、[skin_anim](../../src-tauri/tests/skin_anim.rs)、[预览交接](../../src-tauri/src/commands/preview.rs)检查路径、整组帧、层内替代、跨层来源和延迟批次。另查 `family_of_partitions_all_variants` 的批次分配 |
| 槽和指令 | [会话用例](../../src-tauri/src/session/tests.rs)、[gpu_drawlist](../../src-tauri/tests/gpu_drawlist.rs)、[results_draw](../../src-tauri/tests/results_draw.rs)、[Mod 排列](../../src-tauri/tests/judge.rs)检查解码与替换、槽号、顺序、位置及触发条件。手工构造的场景分支仍需真实会话覆盖 |
| 像素 | [render](../../src-tauri/tests/render.rs) 中的 `stage_side_image_keeps_own_width_and_fills_height`、`stage_hint_anchors_on_its_texture_centre`、`animated_note_cycles_frames_by_chart_time`、`lights_draw_with_their_blend_modes` 分别检查侧板、判定位置图片、音符和光效。[前景遮挡用例](../../src-tauri/tests/gpu_drawlist.rs)同时断言 CPU 像素和 GPU 指令。GPU 最终像素仍要用同一真实回放、同一时间与同一输出尺寸分别取预览帧和原生帧 |

**多帧与静态消费者。** [search_element](../../src-tauri/src/skin/elements.rs)从 `-0` 连续取帧，到首个缺号为止。一张作为静态图，两张及以上只登记为动画，优先于同名静态图。[GpuSkin](../../src-tauri/src/gpu/skin.rs)的 `meta` 与舞台的 `texture` 只读静态表。[静态图测试](../../src-tauri/src/skin/static_tests.rs)覆盖侧板、提示图、结算面板、标题、曲线框和大小评级。这些元素通过 `search_texture` 直接查找指定图片。结算最高连击、准确率和满连标签只优先查第 0 帧。

**同文件多用途。** 会话测试将 `StageLeft` 指向短音符的一张动画帧，再用相同内容、不同文件名的侧板作静态层像素对照。预览交接测试轮流保留银色 SS 和 S 小图，确认未选中的小图不会因音符复用文件而重新占槽。`shared_result_frame_preserves_gameplay_animation_selection` 比较完整动画和第 1 帧损坏两组，检查游玩判定、结算标签各自的来源、帧序和传输批次。

**条件未触发与缺图。** 对照组先确认元素在当前场景可见，再只替换目标图为醒目色块、透明图、损坏文件或移除该文件，分别记录来源层、被选中的槽、目标区域的像素变化和区域外是否保持不变。预览与导出同时漏画也会得到零差异，不能只比较两端。
