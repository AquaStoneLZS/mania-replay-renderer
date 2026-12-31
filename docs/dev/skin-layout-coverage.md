# stable 皮肤布局字段覆盖表

范围为 [`ManiaLayout`](../../src-tauri/src/skin/layout.rs) 的 **58 个字段**。其中 49 个来自 `[Mania]` 或对应键数，3 个来自 `[General]`，4 个来自 `[Fonts]`，2 个来自 `[Colours]`。一组列名或翻转设置计一个字段。这个数字不涵盖所有 `skin.ini` 键，也不能与贴图种类数相加。

**55 个字段能沿代码追到资源选择、几何或绘制，3 个仅完成解析。** 仅解析的字段为 `ColumnRight`、`SpecialStyle` 和 `StageSeparation`。部分字段只影响特定场景、取值或图层，详见各行限制。

## 如何沿代码核查

1. [INI 读取](../../src-tauri/src/ini_reader.rs)保留重复段。[布局解析](../../src-tauri/src/skin/layout.rs)的 `resolve` 取首个匹配键数的段。`i` 从 0 开始，`n` 从 1 开始。段名忽略大小写，字段名按代码中的拼写查找。
2. [皮肤栈](../../src-tauri/src/skin/mod.rs)的 `load_elements` 按各层自己的布局解析元素名。`resolve_stack` 取首个有匹配段的层作为整体布局，无匹配时取底层。元素可另从其他层取得，不能用最终布局的图片名推断命中路径。选曲字色、结算字距等例外见表。
3. [预览](../../src-tauri/src/commands/preview.rs)和[导出](../../src-tauri/src/export.rs)经 [`read_skin_files`](../../src-tauri/src/play_input.rs)传递选图清单和图片。预览还会向 [WASM](../../src-tauri/src/wasm.rs) 传延迟资源名。[会话构建](../../src-tauri/src/session/builder.rs)的 `session_skin` 读取清单中的布局并核对谱面键数，再按开场需求筛选。检查布局时应同时核对各列数值、选曲字色和结算参数。
4. [静态层](../../src-tauri/src/render/mod.rs)供 CPU 和 GPU 共用。[轨道几何](../../src-tauri/src/render/geometry.rs)确定列边界。[动态绘制](../../src-tauri/src/gpu/drawlist.rs)按时间构造精灵列表，CPU 轨道绘制见 `render/mod.rs`。[HUD](../../src-tauri/src/gpu/hub_draw.rs)、[选曲](../../src-tauri/src/gpu/songselect_draw.rs)和[结算](../../src-tauri/src/gpu/results_draw.rs)分别消费场景字段。仅查 CPU 轨道画面无法证明所有场景生效。

下表记录静态代码证据。最后一列给出应检查的可见变化或已有测试覆盖的层次。**未标注像素断言的行仍需逐项做成片和预览对照。** 测试文件见文末，列出测试表示存在该断言，不代表已完成实机验收。

## 舞台、位置和颜色

| 序号 | INI 键 | 字段 | 选择条件与绘制位置 | 判据或限制 |
|---:|---|---|---|---|
| 1 | `Keys` | `keys` | 谱面键数用于匹配段、展开列、遍历按键和灯光 | 同键数重复段取首个，跨层布局整段选取。见布局与皮肤栈测试 |
| 2 | `ColumnStart` | `column_start` | `StageGeometry::new` → `stage_origin_x` | 跟随皮肤时改变左缘，居中加平移时忽略。已有几何断言 |
| 3 | `ColumnRight` | `column_right` | **仅解析**，默认 19 | 轨道右缘由起点、列宽和间距算出。待核宽舞台与边界条件 |
| 4 | `ColumnSpacing` | `column_spacing` | `spacings` 展开为列数减一，`edges` 累加 | 比较相邻列间透明空隙与总宽，单列无间距 |
| 5 | `ColumnWidth` | `column_width` | `widths` → 各列边界、按键、音符和灯光 | 非等宽列分别测左右边界，另查默认音符高度 |
| 6 | `ColumnLineWidth` | `column_line_width` | **部分生效**，`draw_lanes` 只取列表首项，非正值关闭所有分隔线 | 固定首项，仅改后续项，检查逐线宽度 |
| 7 | `HitPosition` | `hit_position` | 限制到 240–480，参与开场、音符落点、提示图、灯光和小节线位置 | 测落点与提示图中心重合。已有范围断言和提示图像素断言 |
| 8 | `LightPosition` | `light_position` | `StageLight` 柱光底边 | 在按下和松开淡出时测底边，勿用击打爆光作对照 |
| 9 | `ScorePosition` | `score_position` | `draw_hub` 中判定图片的纵向中心 | 在判定可见时测中心，右上分数不应移动 |
| 10 | `ComboPosition` | `combo_position` | `combo_y` → 连击数字与断连残影的纵向中心 | 用非零连击及断连前后画面核对 |
| 11 | `JudgementLine` | `judgement_line` | 设为 1 时在提示图上叠加横线，缺省关闭 | 检查开关、提示图中心与舞台边界 |
| 57 | `ColourJudgementLine` | `judgement_line_colour` | 控制附加线的颜色，默认白色 | 关闭判定线时颜色无效，独立于提示图 |
| 12 | `SpecialStyle` | `special_style` | **仅解析**，区分 0、1、2 和对应的 None、Left、Right | 尚未按左右特殊键重排默认图片，显式列名按原列号读取 |
| 13 | `StageSeparation` | `stage_separation` | **仅解析**，默认 40 | 当前 `StageGeometry` 只有一组连续列。单舞台画面无法验证双舞台间距 |
| 14 | `KeysUnderNotes` | `keys_under_notes` | CPU 轨道与 GPU 列表选择在音符前或后画按键 | 用不透明交叠区检查遮挡。已有列表顺序断言 |
| 15 | `UpsideDown` | `upside_down` | 上卷时按键与前景贴顶，判定线、音符、小节线、柱光和击打光效镜像定位，预警箭头翻转 | 对照上下卷位置、长条接缝和过持时的尾图裁剪。判定时间、列序和 HUD 不随方向改变 |
| 58 | `KeyFlipWhenUpsideDown`、`NoteFlipWhenUpsideDown` 及逐列键 | `flip_settings` | 版本 2.5 起可关闭上卷时的贴图翻转。按键读取列号及按下态 `D`，音符读取列号以及长条 `H`、`L`、`T` | 开关仅影响图片朝向。分列配置覆盖全局值，按下态未指定时继承同列按键值。低版本忽略开关，沿用上卷默认翻转 |
| 16 | `WidthForNoteHeightScale` | `width_for_note_height_scale` | `note_height_width` 取正有限值，否则取最窄有效列宽，再退到 30 | 比较非等宽列音符的共同高度和各自宽度。已有几何断言 |
| 17 | `Colour{n}` | `column_colours` | `draw_lanes` 先用手动轨道颜色，再取皮肤 RGBA | 用可见背景测透明和半透明，有像素断言 |
| 18 | `ColourColumnLine` | `column_line_colour` | `draw_lanes` 给所有分隔线着色 | 首项线宽需大于零，检查边界及透明度 |
| 19 | `BarlineHeight` | `barline_height` | 小节线厚度按配置值除以 1.6 后缩放，至少 1 像素 | 在小节线进入画面时对比不同厚度 |
| 20 | `ColourBarline` | `barline_colour` | 滚动小节线矩形的颜色 | 在空列区区分滚动小节线和固定的判定提示图 |

## 长条、动画、字体和选曲

没有段名前缀的键来自 `[Mania]`。[动画计时](../../src-tauri/src/skin/anim.rs)决定帧间隔，实际是否换帧还取决于绘制时是否按时间取图。

| 序号 | INI 键 | 字段 | 选择条件与绘制位置 | 判据或限制 |
|---:|---|---|---|---|
| 21 | `NoteBodyStyle` | `note_body_style` | 版本低于 2.5 强制拉伸。0 拉伸，1 从尾部平铺，其余从头部平铺 | 条纹贴图测裁切前后锚点。已有像素和列表断言 |
| 22 | `NoteFlipWhenUpsideDownT` | `note_tail_flipped` | 决定尾图基础翻转，版本低于 2.5 关闭 | 上卷时再按第 58 项的尾图开关翻转，默认两次翻转相互抵消 |
| 23 | `[General] AnimationFramerate` | `animation_framerate` | 正数用于按键、音符、长条头尾等，缺省按一秒播放一轮 | 用两帧异色图测换帧时刻。长条身、柱光、击打光与判定各有独立规则 |
| 24 | `LightFramePerSecond` | `light_frame_per_second` | 仅控制 `StageLight` 动画，缺省或无法解析取 60，非正整数取 24 | 持续按键时比较同一时刻的柱光帧 |
| 25 | `[General] Version` | `skin_version` | 控制长条、灯光缩放、预警箭头、倒数和选曲缩略图 | 测 2.2、2.4、2.5 边界。结算宽版另由顶层 INI 判断 |
| 26 | `LightingNWidth` | `lighting_n_width` | `light_draw_units` 算击打光宽度，2.5 起零值回退到列宽 | 击中后测覆盖宽度，低版本保持原比例 |
| 27 | `LightingLWidth` | `lighting_l_width` | 同一函数算持续按住时的光宽度 | 长按期间改变单列宽度，排除瞬时击打光 |
| 28 | `[Fonts] ScorePrefix` | `score_prefix` | 各层查分数数字和标点，结算 `ScoreX` 按顶层前缀跨层查找 | 已有前缀与跨层取图断言。核对分数、准确率和结算后缀 |
| 29 | `[Fonts] ComboPrefix` | `combo_prefix` | 查连击数字，默认前缀为 `score` | 用与分数不同的字形确认连击来源 |
| 30 | `[Fonts] ScoreOverlap` | `score_overlap` | HUD 分数字距取布局层值，结算 `results_score_overlap` 取顶层值 | 用不同层的相反字距核对。已有结算列表断言 |
| 31 | `[Fonts] ComboOverlap` | `combo_overlap` | `draw_hub` 计算连击总宽与各数字推进距离 | 至少两位连击，比较正负间距与整体居中 |
| 32 | `ColourHold` | `colour_hold` | 按住长条时给连击数字染色，取 RGB | 有效持有时与松开后对照，注意补按状态 |
| 33 | `ColourBreak` | `colour_break` | 断连残影的加法颜色，取 RGB | 在残影淡出前测，不以普通连击颜色判断 |
| 34 | `[Colours] SongSelectActiveText` | `song_select_active_text` | 各层首个指定值，选中行文字和键盘图标取 RGB | 已有跨层选择与选中行颜色断言 |
| 35 | `[Colours] SongSelectInactiveText` | `song_select_inactive_text` | 独立选层，非选中行取 RGB，同组难度上两行还会混色 | 已有跨层选择断言。测非选中行及同组压暗 |
| 36 | `[General] CursorCentre` | `cursor_centre` | 选曲主光标按中心或左上角锚定 | 同一鼠标位置对照。光标中心附图仍以中心锚定 |

## 图片名与使用时机

各层用自己的布局解析图片名。[元素查找](../../src-tauri/src/skin/elements.rs)从第 0 帧连续枚举，单帧按静态图处理。名称回退与跨层选取先于绘制，透明图可能合法命中且无可见像素。判定图需在对应档位出现后、淡出前核查，结算统计图另有独立资源。

| 序号 | INI 键 | 字段 | 资源选择与绘制位置 | 判据或限制 |
|---:|---|---|---|---|
| 37 | `KeyImage{i}` | `key_image` | `Key`，未按下时绘制 | 逐列替换不同标记，检查键位边界 |
| 38 | `KeyImage{i}D` | `key_image_down` | `KeyDown`，缺图可回退到未按下的键图 | 比较按下和松开时的同一列 |
| 39 | `NoteImage{i}` | `note_image` | `Note`，普通音符，亦可作为长条头的回退名 | 已有换帧断言。核对可见音符与命中消失 |
| 40 | `NoteImage{i}H` | `note_head` | `NoteHead`，长条头，缺图可查普通音符名 | 比较下落、按住、漏按三个状态 |
| 41 | `NoteImage{i}L` | `note_body` | `NoteBody`，缺图可查头图名，持有时按经过时间取帧 | 比较平铺、透明和解码失败。已有列表断言 |
| 42 | `NoteImage{i}T` | `note_tail` | `NoteTail`，缺图可查头图名，绘制还受尾图翻转控制 | 已有尾图裁切与方向断言 |
| 43 | `StageLeft` | `stage_left` | 静态层在轨道左侧绘图，右缘贴轨道 | 有侧图尺寸像素断言。多帧见下方限制 |
| 44 | `StageRight` | `stage_right` | 静态层在轨道右侧绘图，左缘贴轨道 | 比较图宽和整屏高度，多帧见下方限制 |
| 45 | `StageBottom` | `stage_bottom` | 动态前景在音符和按键之后、击打光之前绘制 | 黑矩形验证遮挡，另测透明图和上下定位。已有列表断言 |
| 46 | `StageHint` | `stage_hint` | 静态层在判定位置居中画提示图，横跨舞台 | 已有提示图中心像素断言。多帧见下方限制 |
| 47 | `WarningArrow` | `warning_arrow` | 静态文件查找，`push_warning_arrows` 依谱面预警时间和卷速绘制 | 需有预警时间，已有镜像位置与时钟断言 |
| 48 | `StageLight` | `stage_light` | 按键时整列乘法柱光，松开后缩短淡出 | 有混合模式和淡出断言 |
| 49 | `LightingN` | `lighting_n` | 判定点的瞬时加法光，按击中后经过时间取帧 | 测击中后和 200 ms 以后 |
| 50 | `LightingL` | `lighting_l` | 持有或补按时循环发光，松开后短暂淡出 | 比较持有、松开和补按时刻 |
| 51 | `Hit0` | `hit_0` | `hit_kind` 将漏判档映射到 `Hit0` | 用漏判触发，检查独立图和缩放 |
| 52 | `Hit50` | `hit_50` | 档位索引 4 → `Hit50` | 触发 50，检查该图未被下一判定覆盖 |
| 53 | `Hit100` | `hit_100` | 档位索引 3 → `Hit100` | 触发 100，检查独立图 |
| 54 | `Hit200` | `hit_200` | 档位索引 2 → `Hit200` | 触发 200，检查独立图 |
| 55 | `Hit300` | `hit_300` | 档位索引 1 → `Hit300` | 触发 300，与最高档用不同图 |
| 56 | `Hit300g` | `hit_300g` | 档位索引 0 → `Hit300g` | 触发最高档，核对对应图片和动画 |

## 需要独立对照的缺口

依据 [osu 官方 wiki 的 skin.ini 说明](https://osu.ppy.sh/wiki/en/Skinning/skin.ini#mania)选取对照条件。下列范围超出当前代码能证明的行为。

- **判定线**。附加线画在 `StageHint` 之上，`ColourJudgementLine` 默认白色。静态层像素测试 `judgement_line_overlays_the_hint_only_inside_the_stage` 检查横线颜色、纵向落点和横向边界。线宽和混合采用[绘制说明](rendering.md#附加判定线)中的规则，仍需 stable 实机录像反推核对。
- **舞台与特殊键**。`SpecialStyle` 适用于大于 4 的偶数键。0 表示无特殊样式，1 为单舞台左侧或双舞台外侧，2 为单舞台右侧或双舞台内侧。用 6K、8K 和不适用键数作对照。`StageSeparation` 只在双舞台时比较。`ColumnRight` 涉及绘制右界，需另测宽列与画幅变化，不能直接从默认值推出裁切规则。
- **列分隔线和反向舞台**。规范允许逐线指定宽度。用不同宽度的相邻分隔线检查列表后续项。`UpsideDown` 应同时观察按键位置、音符方向、长条各部件及前景，单测前景贴顶不够。
- **静态层与动画**。静态遍历按元素区分用途。[会话测试](../../src-tauri/src/session/tests.rs)的 `static_side_panel_can_share_an_animated_note_frame` 比较侧板共用音符首帧和单独复制同一张图的静态层像素。[静态图用例](../../src-tauri/src/skin/static_tests.rs)另测普通文件与编号帧并存、只有编号帧和显式指定某一帧。

## 已有断言入口

- 解析和来源选择见 [布局单测](../../src-tauri/src/skin/layout.rs)、[元素与字段](../../src-tauri/tests/skin.rs)、[皮肤栈](../../src-tauri/tests/skin_stack.rs)及[预览交接](../../src-tauri/src/commands/preview.rs)。
- CPU 像素断言见 [render.rs](../../src-tauri/tests/render.rs)，包括轨道颜色、侧图尺寸、提示图中心、长条和光效。几何单测见 [render/mod.rs](../../src-tauri/src/render/mod.rs)。
- 精灵顺序、位置、纹理槽与颜色断言见 [gpu_drawlist.rs](../../src-tauri/tests/gpu_drawlist.rs)、[songselect_draw.rs](../../src-tauri/tests/songselect_draw.rs) 和 [results_draw.rs](../../src-tauri/tests/results_draw.rs)。列表断言还需配合实际像素检查，排除透明、越界和遮挡。
