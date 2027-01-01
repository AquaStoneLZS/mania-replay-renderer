# 画面渲染（stable 模式）

> 给开发者和 AI 编码助手看：stable 渲染模式下画面怎么画——渲染层、坐标与舞台、滚动、卷速还原、SV、背景。lazer 渲染模式见 [lazer-mode.md](lazer-mode.md)，皮肤见 [skin.md](skin.md)，HUD 上的数字见 [judging.md](judging.md)。

## 1. 一条渲染代码（D3、D11）

预览 = 渲染第 N 帧，导出 = 渲染全部帧，两者共用同一条渲染代码。"预览即所得"是本项目的核心卖点，不允许出现"预览画法"和"导出画法"两套实现。

- **GPU 管线**（`gpu/`）：预览与导出共用。绘制列表把皮肤贴图拼成精灵几何，同一套 wgpu 管线把它画到 WebView 的画布（WebGPU 优先，WebGL2 兜底）或原生的离屏表面。着色器只有一份 WGSL，wasm 管线和原生验证测试都编译它。
- **CPU 渲染器**（`render/`）：tiny-skia 的单帧渲染器，输入是加载好的皮肤、谱面数据和这一帧的状态（时间、卷速、按下的键、判定器给出的命中与按住集合）。它是预览的兜底，也是 GPU 管线的对照参照。
- 选曲和结算两个场景只有 GPU 绘制。CPU 管线分别停在当前画面模式的游玩起点和终点，并提示一次（[frontend.md](frontend.md) §12）。

[StageGeometry](../../src-tauri/src/render/geometry.rs) 统一计算 stable 的列宽、列间距与屏幕边界。静态层按目标纹理尺寸计算，CPU 与 GPU 的动态内容按当前帧尺寸计算。各列的位置先在皮肤坐标中累加，再分别投影到像素坐标，避免逐列取整造成错位。

[舞台绘制顺序](../../src-tauri/src/render/stage.rs)由两端共用。静态底图上依次绘制按键列光、小节线、预警箭头、底层按键、音符、HD 或 FI 遮罩、顶层按键、舞台前景、击打光效和 HUD。按键只出现一次，位置由 `KeysUnderNotes` 决定。FL 开启时先画舞台血条，再覆盖全屏遮罩，其余 HUD 在遮罩之上。CPU 保留原有范围，跳过预警箭头和 HUD 文字，仍绘制全屏遮罩。调试用的简化 GPU 层级只在相应位置过滤内容。

动画按元素的时钟选帧，贴图与位置直接交给对应画笔处理。CPU 在画布上混合像素，可把加色光效分片处理。GPU 生成带混合模式与纹理坐标的精灵。两端保留各自的采样器，缩小和半透明边缘仍可能有像素差异。

### stable 场景字体

[场景字体](../../src-tauri/src/fonts.rs)用于选曲、排行榜和结算文字。手动指定的本机或导入字体优先。选择「自动」或指定字体不可用时，先从本机 stable 的 `osu!ui.dll` 读取 `Aller`、`Aller_Lt`、`Aller_Bd` 三份字体。三份中有缺失或无法解析的文件时，整组回退到已导入或系统安装的 Aller，最后使用 Segoe UI。切换游戏目录不改写手动选择。

设置页、预览预热、回放、Auto 和导出共用同一套选择规则。预览和导出传递实际字体家族名，让 [SceneFont](../../src-tauri/src/text.rs) 在 Aller 下使用比例数字。包含汉字的场景文字仍优先整行使用微软雅黑。皮肤分数、连击贴图和 lazer 的字体来源保持独立。

### 轨道颜色与透明度

[静态底图](../../src-tauri/src/render/mod.rs)先画经过暗化的谱面背景，再按列叠加底色。全透明的列直接保留背景。相邻列的边界按屏幕坐标取整，避免半像素交界处两次抗锯齿留下亮线。分隔线、舞台和长条贴图各自绘制，贴图自带的不透明黑色像素保持原样。

- 按 osu 官方 wiki，`[Mania]` 的 `Colour1` 至 `ColourN` 从 1 开始编号，缺省为 `0,0,0,255`，三通道写法补 A = 255。
- 跟随皮肤时，按 lazer 源码 `osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyStageBackground.cs` 和 `osu.Game/Skinning/LegacyColourCompatibility.cs` 的 `ApplyWithDoubledAlpha` 处理。颜色和绘制对象各应用一次 Alpha，转成 8 位有效不透明度时取 `round(A² / 255)`。
- 手动输入的 A 直接表示不透明度，128 约为 50%。[设置面板](frontend.md#7-设置面板左侧滑出)与导出共用同一份覆盖值。静态层缓存键只加入当前键数对应的覆盖，切换回跟随皮肤会清除当前覆盖。

### 附加判定线

按 [osu 官方 wiki](https://osu.ppy.sh/wiki/en/Skinning/skin.ini#mania)，`JudgementLine: 1` 在 `StageHint` 提示图上叠加一条横贯舞台的线。`ColourJudgementLine` 缺省为白色。开关未设置或为 0 时只保留提示图。提示图透明或缺失时仍可单独显示横线。

CPU 和 GPU 共用静态底图。按 lazer 源码 `osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyHitTarget.cs` 和 `osu.Game/Skinning/LegacyColourCompatibility.cs`，横线上缘位于 `HitPosition`，厚度为 768 高坐标系的 1 个单位，颜色的零透明度按不透明处理，再乘 0.9。按键和音符仍可遮挡横线。

### 上卷

按 [osu 官方 wiki](https://osu.ppy.sh/wiki/en/Skinning/skin.ini#mania) 的 `UpsideDown` 与翻图设置，以及 lazer 源码 `osu.Game.Rulesets.Mania/Skinning/Legacy/` 中的 `LegacyKeyArea.cs`、`LegacyHitTarget.cs`、`LegacyColumnBackground.cs`、`LegacyHitExplosion.cs`、`LegacyNotePiece.cs` 和 `LegacyBodyPiece.cs`，先在下卷坐标下计算距离、长条钉住位置、平铺相位与可见区，再把目标矩形映射到画面另一端。上卷时判定线在距顶端 `480 − HitPosition` 的位置，按键贴顶，列光围绕镜像后的 `LightPosition` 收缩，击打光以镜像后的判定线为中心。小节线随音符移动，背景与 HUD 保持原方向。换方向不修改判定时间或回放帧顺序。

移动方向和贴图翻转分别计算。默认上卷翻转按键、单点、长条头和条身，尾图在原有翻转的基础上反向。2.5 及以上皮肤可以用 `KeyFlipWhenUpsideDown`、`NoteFlipWhenUpsideDown` 和逐列开关控制贴图方向。见[布局覆盖表](skin-layout-coverage.md)。旧皮肤与多个开关并存的细节仍需实机对照。

### 舞台前景与皮肤上隐

按 osu 官方 wiki [mania-stage-bottom](https://osu.ppy.sh/wiki/en/Skinning/osu%21mania) 和 lazer 源码 `osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyStageForeground.cs`、`osu.Game.Rulesets.Mania/UI/Stage.cs`，`[Mania]` 的 `StageBottom`（默认 `mania-stage-bottom`）覆盖音符和键位，击打光效和 HUD 叠在前景之上。它随轨道水平居中，默认贴底，`UpsideDown: 1` 时贴顶。按 480 高的坐标系保留原图宽高，`@2x` 尺寸减半，不拉伸到轨道宽度。

CPU 和 GPU 在绘制当前帧时按谱面时间选取动画帧，使用同一个 `StageGeometry::stage_bottom` 计算位置。黑色不透明区域可以遮住音符，透明区域保留下面的画面。例如四列各宽 52、列间距为零时，使用 208 × 480 的普通图，上半部填黑、下半部透明，即可做出固定的上隐。

### HD、FI 与 FL

按 osu 官方 wiki 的 [Hidden](https://osu.ppy.sh/wiki/zh/Gameplay/Game_modifier/Hidden#osu!mania)、[Fade In](https://osu.ppy.sh/wiki/zh/Gameplay/Game_modifier/Fade_In) 和 [Flashlight](https://osu.ppy.sh/wiki/zh/Gameplay/Game_modifier/Flashlight#osu!mania)，stable 游玩画面使用两种遮罩。皮肤前景仍独立绘制，Mod 不改卷速、音符位置或判定。lazer 模式继续使用[自己的视觉 Mod](lazer-mode.md)。

- HD 和 FI 只覆盖舞台列范围，位于小节线和音符之上，默认按键、前景、击打光效和 HUD 在遮罩上方。设置 `KeysUnderNotes: 1` 的按键随底层一起遮挡。下落时 HD 从 `HitPosition` 向上扩展，FI 从画面顶部向下扩展。长条各部分按所在高度渐变。`UpsideDown` 会镜像遮罩方向。
- [遮罩时钟](../../src-tauri/src/session/visual_cover.rs)跟随 HUD 消费同一批判定事件，回拖时一起重建。完全遮挡高度按 768 高换算，取 `min(400, 160 + floor(当前连击 / 2))`。上下限与 lazer 源码 `osu.Game.Rulesets.Mania/Mods/ManiaModHidden.cs` 一致。断连后每秒收缩 120 单位，直至遇到新目标。谱面休息段暂停收缩，全量淡出约 1000 毫秒，离开后全量恢复约 625 毫秒。动画按播放倍率折算时间，单独取帧时无需顺播。过渡时长为近似值。
- FL 在整个游戏场景上保留一条水平可视带，遮住带外的背景、轨道、舞台血条、按键与光效。分数、连击、判定条和排行榜叠在上方。可视带不随连击或舞台水平位置变化。CPU 渲染 FL 时先完成光效合成，避免分片任务在遮罩上补画亮光。

[CPU 与 GPU 共用的遮罩几何](../../src-tauri/src/render/masks.rs)按画面高度缩放。HD 和 FI 的渐变区约占画面高的 23%，用 65% 线性插值和 35% 平滑插值近似。FL 在 1440 高时亮度峰值约在第 694 行，可视带总高约 291 像素。渐变为近似拟合，GPU 使用[共用精灵着色器](../../src-tauri/src/gpu/mod.rs)，不读取额外皮肤图片。

### CPU 预览如何读帧

stable 画面由 [StageRenderer::render_cpu](../../src-tauri/src/render/mod.rs) 先把缓存的静态底图复制到复用的画布，再叠画动态内容。lazer 画面由 [RenderSession::collect_lazer_play_frame](../../src-tauri/src/session/lazer.rs) 按当前皮肤、HUD 布局和判定历史生成与 GPU 共用的绘制指令和模糊图层，再由 [lazer_cpu](../../src-tauri/src/render/lazer_cpu.rs) 软件绘制。场景未就绪时显示黑底。两种画面复用同一张不透明画布，[WASM 接口](../../src-tauri/src/wasm.rs) 直接提供 RGBA8 像素，无帧头，也无需把画面另存到输出缓冲。

lazer 的全屏背景和 stable 静态底图共用一块缓存。背景可独立绘制时，按贴图版本、背景绘制指令、模糊图层和画布尺寸复用结果。lazer 背景占用这块缓存期间，GPU 无法把它当作 stable 静态底图读取。切回 stable 或 GPU 需要底图时，重新生成并递增上传版本。没有可缓存背景的 lazer 帧不会覆盖原有的 stable 底图。

整帧绘制完成后，[前端](../../src/js/core/cpu-frame.js) 先取 `framePtr()`、`frameLen()`、`frameWidth()` 和 `frameHeight()`，最后再读 `memory.buffer`。检查地址范围和字节数（宽 × 高 × 4）后，用这块内存创建像素视图并同步调用 `putImageData`。WASM 内存增长会使旧视图失效，下一帧也会改写画布，因此不能跨帧或跨会话保留视图。

### CPU 音符与长条绘制

[单点与长条的绘制顺序](../../src-tauri/src/render/notes.rs)由 CPU 和 GPU 共用。按谱面行和列依次检查可见性，单点命中后隐藏，长条依次画条身、尾图和头图。正常按住或在尾判定窗内提前松开时，头图落到判定线即停住。过持时尾图也停在线上。提前断条或重新按住后，头图不再出现。头尾图按谱面时钟选帧，条身在按住、补按或尾判定窗内正常松开时，按距条头的时间选帧，其他时候停在第一帧。

[CPU 渲染器](../../src-tauri/src/render/mod.rs) 在复制贴图做漏击灰化之前，先跳过完全透明或完全离开画布的单键、长条头和长条尾。画布边缘预留 1 像素，解码失败时仍按原规则画回退色块。

长条身体复用临时画布，保留原有行宽，只清空和绘制本次合成会读取的行。条身覆盖的目标行满足 `上缘 ≤ 行号 + 0.5 < 下缘`，由两个边界分别求出首行和行数，避免把高度单独向上取整，导致透明头图下方多遮一行。即便贴图高达 40,000 像素，短长条也只需绘制可见部分。

平铺时以未裁剪的条尾（样式 1）或条头（样式 2）为锚点，保持纹理的滚动相位。极端 SV 可能把锚点推到很远，逐块加减贴图高度时，浮点坐标会因精度不足而停止变化。锚点离可见边界超过 4096 块时，按贴图高度取余跳过画布外的整块。CPU 把贴图画进临时画布，GPU 裁剪各块的矩形和纹理坐标。

部分皮肤把条尾的圆顶画在长条身图顶部，尾图本身全透明。若样式 1 的条尾坐标溢出，从画布边缘开始平铺会让圆顶提前出现并停在屏幕边缘。因此改用条头未被判定线钉住时的滚动位置向条尾方向回铺。按住后条身仍随卷轴移动。两端坐标都溢出时用贴图中段覆盖可见区域，条尾坐标恢复后立即按原锚点定位。样式 2 的条头坐标溢出时仍从条身可见的头侧边缘开始平铺。这些处理只影响贴图定位，保留原有卷速与瞬移。

合成到主画布时，若目标矩形完全位于画布内、横纵坐标均在 0–4096 像素内，且平移量与半像素边界至少相距 1/32 像素，就逐行合成预乘 RGBA 像素。每个通道的结果为源值加上 `目标值 × (255 − 源像素的 A 值) ÷ 255` 的最近整数。其余情况交给 tiny-skia 处理裁剪和边缘取整。

### CPU 光效混合

[光效混合函数](../../src-tauri/src/render/light.rs) 把光效按每块最多 128 列分开绘制，横向采样位置和插值权重放在栈上供各行复用。在 WASM 中，这张表占 1.5 KiB，不随贴图宽度增长。每个目标像素的四个采样点由各通道共用，乘法混合的透明度只算一次。双线性插值的运算顺序和取整规则保持不变，回归测试逐像素对照。

四个采样点的 RGBA 全为零时，跳过该像素。加载轨道光效（`StageLight`）时，若整张贴图的预乘像素都满足 `R = G = B = A`，乘法混合不会改变底色，可跳过整张贴图。击中和长条光效使用加法混合，白色仍会发亮。

### CPU 预览按行分配光效

`framePrepare` 同步画完整帧。`framePrepareSplit` 同样只推进一次判定，仅在 stable 游玩段暂缓最后一层加法光效（`LightingN` 和 `LightingL`）。轨道光效仍按原顺序在主线程绘制。暂缓的命令按绘制顺序记录源贴图地址、宽高、目标矩形和透明度，渲染器持有对应的贴图引用，直到下一次 CPU 绘帧或释放会话。没有命令时画面已经完整。切到 lazer 画面时清空暂缓的光效。

[调度器](../../src/js/core/cpu-lights.js) 把光效覆盖区域按行划分，主线程与 [Worker](../../src-tauri/src/render/light_worker.rs) 各自处理互不重叠的矩形。每个矩形内仍依次处理全部相交光效，每次叠加后取整。双线性采样使用整张画布的坐标，只有目标像素的写入地址相对矩形起点计算。这样跨轨道的光效也能与同步绘制逐像素一致。

`cpuLightBand(start, end)` 仅返回与分片相交的命令，在每条命令末尾追加所需的源贴图行范围。由于纵向采样位置单调递增，用分片内首尾两个目标像素就能确定范围，包含双线性插值需要的相邻行。若多条命令使用同一张贴图，就合并为覆盖它们的最小连续行段。采样时仍按原图高度换算坐标，再减去源行起点。

每个 Worker 复用一块 2 MiB 的 WASM 缓冲，依次存放目标矩形和所需的源贴图行。超出容量时由主线程处理。主线程调用 `blendCpuRows(start, end)` 合成指定行（含起点，不含终点），也可补画失败的分片。每行只合成一次，已取消的帧不能再写回画布。

### lazer 的 CPU 游玩画面分片

连续播放时，主线程调用 `framePrepareLazer` 推进一次判定、生成整帧绘制指令并处理背景。[分片逻辑](../../src-tauri/src/render/lazer_cpu/tiles.rs) 按舞台各列的预计绘制量，把舞台切成互不重叠的竖条。光效横向延伸较远时，主线程可以同时绘制左右边缘，减少传输量。负载低、图层依赖无法拆分，或预检发现超大贴图使所有候选分片都无法传输时，直接画完整帧并返回空列表。暂停定位、拖动和游玩段外的冻结帧始终同步绘制。

[调度器](../../src/js/core/cpu-lights.js) 按需为每个 Worker 分配一块 2 MiB 的 `ArrayBuffer`。主线程调用 `lazerTile(i, target)`，把该区域的底图像素、所需贴图区域和绘制指令写入缓冲，得到[分片数据](../../src-tauri/src/render/lazer_cpu/packet.rs)的实际长度。主线程只把有效部分的视图发给 Worker，同时转移整块缓冲的所有权。

[Worker](../../src/js/core/cpu-lazer-worker.js) 用主线程已编译的预览 WASM 模块创建独立实例，无需创建回放会话。`renderLazerTile` 把紧凑排列的 RGBA 像素写回缓冲开头。Worker 将像素视图和原缓冲一起转回。主线程核对视图偏移为零、像素字节数与矩形一致、底层缓冲仍为 2 MiB，再保留整块缓冲供下一帧使用。取消的帧可回收有效缓冲，不能写回画布。

主线程派发完任务后绘制自己的竖条，用 `drawLazerTile(i)` 补画无法发送或未成功返回的分片，按行写回成功返回的分片，最后由 `finishLazerFrame` 叠画 HUD 等上层内容。

stable 和 lazer 共用一个线程池，含主线程最多四路。切换画面模式或切到 GPU 时终止原有 Worker，空闲的 Worker 各自在 5 秒后释放。更换会话、替换场景、改动卷速或暗化等操作会取消未完成的帧，旧分片不能覆盖新画面。

每个绘制任务等待上限为 50 毫秒。超时或收到异常结果时，保留成功的分片，主线程补齐剩余区域并回收原线程池。lazer 首次失败后先用单线程绘制 5 秒，再按负载尝试并行。成功完成一帧并行任务后清零失败次数，连续两次失败则停用当前模式的并行绘制。Worker 初始化失败或 stable 光效任务出错时直接停用，不重试。

## 2. 坐标与舞台

- osu! 的游玩区是一个 640 × 480 的坐标空间，`skin.ini` 里的值都住在这里；画的时候按 `画布高 ÷ 480` 放大。
- 单键、长条头和长条尾的贴图宽度跟随所在列，高度为[共用参考宽度](skin.md#3-布局) × 贴图高 ÷ 贴图宽，再按画布比例缩放。CPU 和 GPU 共用 `ManiaLayout::note_height_width`。长条身体的平铺仍按所在列宽计算。依据为 lazer 源码 `osu.Game/Skinning/LegacySkin.cs` 和 `osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyNotePiece.cs`。
- 正常按住长条或在尾判定窗内提前松键时，CPU 和 GPU 共用 [HoldSpan](../../src-tauri/src/render/geometry.rs)。条身在头图中心多留 1 像素接缝，尾图只画到中心，避免从圆形头图下方的透明角露出。CPU 限制可写行，GPU 同步裁剪目标矩形和纹理坐标，保留尾图的缩放和翻转。漏接、断条、重新按住或头图无法遮住接缝时，尾图沿用原有范围。遮挡边界参考 lazer 源码 `osu.Game.Rulesets.Mania/Objects/Drawables/DrawableHoldNote.cs`。
- 舞台的横向位置有两种：跟随皮肤的 `ColumnStart`（界面默认），或居中后手动平移。平移范围是 ±240 osu 单位。
- 图形界面选择「跟随 osu!」时，stable 模式从当前用户的 `osu!.*.cfg` 读取画幅。全屏优先使用 `WidthFullscreen` 和 `HeightFullscreen`，窗口或缺少全屏尺寸时取 `Width` 和 `Height`。游戏外的黑边不计入画幅。
- 预览和导出共用画幅。选曲、游玩和结算按当前宽度布局，预览在窗口内等比缩放。切换画幅时保留皮肤定位或手动平移量。
- 绘制列表的虚拟高度固定为 1080，宽度按 16:9、16:10、4:3 分别取 1920、1728、1440。文字排版、选曲命中范围、游玩位置和卷速使用同一套坐标。渲染倍率为实际绘制高度除以 1080，影响贴图采样、静态层、文字和图标栅格化、lazer 的模糊缓冲与抗锯齿宽度。
- 预览高度可选 540、720、1080、1440 或 2160 像素，默认 1080。创建 [WASM 会话](../../src-tauri/src/wasm.rs) 时固定倍率。GPU 着色器包含采样倍率，只有高度相同时才能沿用上一会话的绘制管线。切换画幅时可重用管线并调整画布宽度。
- [CPU 预览](../../src-tauri/src/session/cpu.rs)使用同样的实际像素尺寸。stable 从皮肤坐标直接换算到目标画布，lazer 在分片前调整模糊和抗锯齿。分片边界和光效分行都以实际像素为准。
- [导出](export.md#2-输出规格)独立选择分辨率，默认以目标尺寸绘制。仅当输出高度低于 1080 且开启超采样时，才用同画幅的 1080 高画面等比缩小。
- 选曲资源在生成图片的线程上设置渲染比例，任务结束后恢复。预览原生命令和 WASM 共用 `RenderScaleGuard::for_preview`，导出使用 `VideoSettings::render_scale`。宽度由画幅和渲染高度决定，图片按高度相对 1080 的比例缩放。stable 的封面缩略图和头像在 1080 高时分别为 162 × 120、102 × 106，720 高时分别为 108 × 80、68 × 71。720p 超采样按 1080 高准备资源。
- stable 选曲列表在转场时会横移 800 个布局单位。原生与 WASM 的单精度幂运算可能相差一个浮点刻度，导致文字边缘采样不同。`songselect_draw::approach` 保留原有帧数换算，以双精度求幂后转回单精度。
- [GPU 管线](../../src-tauri/src/gpu/pipeline.rs)上传前用双精度计算旋转贴图的四个角，按实际渲染像素的 1/256 取整。[共用顶点着色器](../../src-tauri/src/gpu/mod.rs)直接选取对应角点，避免不同后端的乘加误差让角点落在半格的两侧。选曲水印与结算旋转背景都遵循此规则，未旋转贴图保留原坐标。纹理采样仍按原始宽高计算。
- stable 选曲在 4:3 下保留靠右的四个分组标签，模式按钮、模式图标和玩家卡片等底栏元素向左移动 32 单位（按高 768 换算）。返回键仍贴左下角。16:10 和 16:9 使用五个分组标签和相同的底栏起点（stable 实机录像反推）。
- 皮肤的 X 值住在 stable 的屏幕空间里，换算见[坑位 §16](pitfalls/16-skin-x-screen-space.md)。

## 3. 滚动

stable mania 的滚动按**时间**算，和 `HitPosition` 无关：一个音符走完整个 480 单位的游玩区需要 `13720 ÷ 卷速设置` 毫秒（stable 实机录像反推）。`HitPosition` 只决定音符在哪里被判定，也就是这段路程有多少露在屏幕上，不决定下落快慢。

- 每毫秒走 `480 × 卷速 ÷ 13720` osu 单位。
- 换算到谱面时钟再除以倍率：DT 下谱面时间走得更快，画面上音符的速度不变。

## 4. 卷速还原（D5）

stable 在每一帧 mania 回放的 y 字段里嵌着一个卷速标记（游玩期间是常数）。玩家的 1–40 卷速设置由此还原：

```
卷速 = 标记 × BPM × 倍率 ÷ 100
```

- 标记 = 游玩帧里出现最多的非零 y 值。
- BPM 取第一条红线的 BPM。多 BPM 的谱可能对不上，这是已知的局限。
- 公式的思路来自 mania-hub（无 license，只用了思路）。实现在 `render/scroll.rs`。

## 5. 倍率与时间轴（D5）

- HT / DT 下判定窗不随 rate 变，只看 OD。
- 时间轴 ÷ rate。
- 音乐变速不变调；hitsound 在缩放后的时刻以原速触发。
- 选曲页左上角的信息栏显示带上回放 mod 之后的数值（stable 实机行为）：

| mod | 长度 / BPM 行 | OD / HP | 星级 |
|---|---|---|---|
| DT / NC | 长度 ÷1.5、BPM ×1.5，整行粉色 | 数值不变，后面加 ▴ | osu!.db 里的 DT 星级 |
| HT | 长度 ÷0.75、BPM ×0.75，整行浅蓝 | 数值不变，后面加 ▾ | osu!.db 里的 HT 星级 |
| HR | 不变 | ×1.4、封顶 10，整行粉色 | 不变 |
| EZ | 不变 | ×0.5，整行浅蓝 | 不变 |

  星级截断到两位小数。右侧难度行的星星和组内排序用同一个星级。lazer 的自定义倍速按实际倍率算长度和 BPM，但 osu!.db 里没有对应的星级，显示「—」。

- stable 选曲列表的选中行中心在高 768 坐标系下的 y = 352，弧线中心仍为 y = 384。缩略图在折叠曲包底图下方、展开的难度行底图上方。钢琴图标与难度名共用皮肤的选中或未选中文字色（stable 实机录像反推）。
- `songselect_data` 按 stable 的 `Language` 选择中英文标签，按 `ShowUnicode` 分别选择曲名和艺术家，缺少原文时回退到常规字段。标题有 `Source` 时加上来源。按键数分组时只列相同键数的 mania 谱面，按标题排序时用曲包目录区分同名曲包。滚动条按选中曲包在筛选后列表中的位置绘制。
- 开启 `SongSelectThumbnails` 且皮肤版本至少为 2.2 时，同一曲包的难度共用缩略图（stable 实机录像反推）。`ThumbSet` 按正数 `BeatmapSetID` 去重，依次读取 `Data/bt/{id}l.jpg` 和 `Data/bt/{id}.jpg`。两种缓存都不可读时，以原文件名忽略大小写排序，取首个 `.osu` 的背景作为离线近似。没有有效曲包 ID 或找不到可用图片时留空。游玩背景与启动页的最近回放缩略图仍按单个难度读取。
- 难度行先画钢琴图标，再按 `osu!.db` 中的 mania 评级叠加小评级图。没有可显示的评级时只画钢琴。以行左边缘中点为原点，评级图左边缘中点位于 (126.4, 22.4)，按高 768 的逻辑原尺寸绘制，保留透明留白。关闭缩略图或皮肤版本低于 2.2 时，两个图标一起左移 112。部分皮肤用贴图左侧的大评级盖住钢琴，左侧榜单仍用同一贴图的中心，结算评级另行定位（stable 实机录像反推）。
- 展开难度的星光和右下角按钮的起伏按场景时间近似绘制，后者使用试听拍点。透明 `star2` 会隐藏星光。聊天图标和搜索提示仅用于画面，不提供联网或搜索功能。
- 选曲页的难度行画 10 颗暗的底星，再按星级点亮；亮星取该行的文字色，逐颗略微变大，最后一颗按小数部分缩小（stable 实机行为）。

## 6. SV 与分段滚动（D13）

分段"时间 → 距离"表贯穿全部 y 计算：

- 每条红线开新段，且绿线乘数重置。
- 段速 ∝ 设置 × 红线 BPM × 绿线乘数。
- 首条红线之前的绿线段是倒流的：以 `绿线乘数 × 0.3 × 基础速度` 反向滚动，音符从判定线下方浮上来往上漂。
- 负 BPM 段停顿。
- 红线 BPM 不钳，绿线乘数钳 0.01–10。
- 小节线随之实现，生成规则移植自 lazer 的 `BarLineGenerator`。

相关坑位：[§9 SV 倒流域方向误判](pitfalls/09-sv-rewind-direction-misread.md)、[§10 GPU/CPU 双实现分别验证](pitfalls/10-gpu-cpu-dual-impl-verify.md)、[§18 卷速是真实时间量](pitfalls/18-scroll-speed-real-time.md)。

## 7. 背景（D7）

- 支持谱面 `[Events]` 里的背景图；偏移值是 osu! 像素，相对屏幕中心。
- 游玩时背景默认全暗（亮度 0），可在「快捷调整」或「设置 → 画面」中调整；lazer 模式读本机 lazer 的设置。
- 不绘制故事板画面与背景视频。

## 8. 皮肤缺失时的画面

皮肤里没有、或解码失败的元素，渲染器画成纯色块，所以任何键数都能渲染。回退链的全貌见 [skin.md](skin.md) §6。

## 9. 相关坑位

[§5 LN tail 竖直翻转与黑边](pitfalls/05-tail-flip-and-black-margin.md)、[§6 池化缓冲越界](pitfalls/06-pooled-scratch-overblit.md)、[§8 wgpu 静默黑屏](pitfalls/08-wgpu-silent-black.md)、[§19 各向异性取样](pitfalls/19-gpu-anisotropic-parity.md)、[§20 WebGL 表面格式](pitfalls/20-webgl-surface-unorm.md)。

---

[返回文档索引](../README.md)
