# pitfalls/ — 坑位索引

> 一坑一文件，命名 `NN-短标题.md`，正文 ≤8 行（机制/触发/复现/影响）。**§ 编号一经分配永不复用**——源码注释按 §N 引用，改编号会让注释悬空。

| § | 文件 | 一句话 |
|---|---|---|
| §1 | [01-mania-keymask-in-x.md](01-mania-keymask-in-x.md) | mania 回放键掩码在 x 字段不在 z；rplpa 的通用 KeyPressed 对 mania 无效 |
| §2 | [02-dt-window-boundary.md](02-dt-window-boundary.md) | DT/HT 下 300g/300 边界**已解决**（整数域链 + LN 和制，2026-10-11）；`PASS*` 例外机制保留为防御 |
| §3 | [03-early-press-assignment.md](03-early-press-assignment.md) | 密集杰克谱极早按压（≈−120ms）的指派边界与 stable 存疑 |
| §4 | [04-troll-skin-ln-body.md](04-troll-skin-ln-body.md) | 投皮 LN body：NoteBodyStyle 默认平铺非拉伸，尾巴视觉画在超长 body 图顶部 |
| §5 | [05-tail-flip-and-black-margin.md](05-tail-flip-and-black-margin.md) | stable LN tail 默认**竖直翻转**（v2.5+ 引擎行为，`NoteFlipWhenUpsideDownT` 可关）+ 不透明黑边距皮肤藏黑惯例 |
| §6 | [06-pooled-scratch-overblit.md](06-pooled-scratch-overblit.md) | 池化 scratch + 巨 tile：越界 slab 随 blit 上屏；渲染性能改造必须附真实谱面双构建逐像素对账 |
| §7 | [07-frontend-embedded-at-build.md](07-frontend-embedded-at-build.md) | 前端资产编译期嵌入 EXE：只改 src/ 不重建，用户拿旧 EXE 复验必然"修复没生效" |
| §8 | [08-wgpu-silent-black.md](08-wgpu-silent-black.md) | wgpu WebGPU 静默黑屏四层叠加（configure/行对齐/WGSL if 语句/group index），全部无报错；排查第一步挂 error handler + 渲染档位二分 |
| §9 | [09-sv-rewind-direction-misread.md](09-sv-rewind-direction-misread.md) | SV 倒流域方向两轮误判（均被帧证据推翻）：程序化像素读数必须肉眼复核；stable 时钟秒级显示勿当毫秒锚；hitobjects 文件序≠时间序 |
| §10 | [10-gpu-cpu-dual-impl-verify.md](10-gpu-cpu-dual-impl-verify.md) | GPU/CPU 双实现的每个行为域分别程序化验证（SV 改造 GPU dist_row 静默漏改）；分块批量替换后逐处 grep 复核；勿建 src-tauri/.git 垃圾文件 |
| §11 | [11-skin-ini-trailing-comments.md](11-skin-ini-trailing-comments.md) | skin.ini 行尾 `//` 注释未剥：逗号列表逐项归零（4K 只剩三轨）/单值落默认/布尔翻转；上游 ini-reader.js 不剥注释，stable 才剥 |
| §12 | [12-hitposition-clamp.md](12-hitposition-clamp.md) | HitPosition 无钳位：stable 钳 [240,480]（0→线在正中），我们 0 直通→速度归零 note 全灭只剩顶边小节线；速度∝hit 耦合备案 |
| §13 | [13-ln-release-harmony.md](13-ln-release-harmony.md) | LN 释放判定 = 原式和制（头参照/镜像/miss 闸/档梯/赎回线；旧 R2'/R3 拟合规则作废）；对象级候选已落，残留=极少数重叠极值（gems L1=10）+ hub tick 槽列级近似 |
| §14 | [14-new-elementkind-checklist.md](14-new-elementkind-checklist.md) | 新增 ElementKind 的七处同步点：family_of/fallback_color/timing_for 已显式臂（漏=编译错），resolve 调用表/绘制点/all_kinds 仍运行时漏 |
| §15 | [15-inference-needs-reconciliation.md](15-inference-needs-reconciliation.md) | 静态推演推论必须过对账：tap-50 死档化被 hehehe 真值 50×21 当场证伪回滚；+100 窗只约束过期路径、早按 50 档真实存在；grep head 截断漏看测试失败的流程坑同案 |
| §16 | [16-skin-x-screen-space.md](16-skin-x-screen-space.md) | 皮肤 X 值（ColumnStart）住在 stable 屏幕空间（窗宽归一化到 480 高；16:9 → 854），非 640 playfield；直接当 playfield 坐标用 → FTR.LK 偏右 107 单位（居中模式与 stable 巧合一致掩盖了历史对照） |
| §17 | [17-single-shot-update-infinity.md](17-single-shot-update-infinity.md) | `process_entire()` = update(∞)：到期判据若用 `now` 则对账路径退化为恒定档、与逐帧应用分档不同——到期偏移必须用计划值（预览=导出=对账同源） |
| §18 | [18-scroll-speed-real-time.md](18-scroll-speed-real-time.md) | 卷速是真实时间量、渲染时钟是谱面毫秒：直接相乘 → DT 落速 ×1.5 / HT ×0.75（Phase 1 起潜伏，常速失明）；渲染侧统一 `/ rate` |
| §19 | [19-gpu-anisotropic-parity.md](19-gpu-anisotropic-parity.md) | 硬件各向异性取样跨显卡存在差异，按精灵计算取样范围可保持同帧一致 |
| §20 | [20-webgl-surface-unorm.md](20-webgl-surface-unorm.md) | WebGL2 选 wgpu 返回的第一个 sRGB 表面格式会重复编码画面 |
| §21 | [21-score-mode-follows-replay.md](21-score-mode-follows-replay.md) | 计分模式曾跨回放记住：停在 V2 时 SS 回放显示 99.96%、两个 300g 变 300；现改为打开回放时跟随回放本身 |
| §22 | [22-packed-skin-page-art.md](22-packed-skin-page-art.md) | 投皮把选曲整页装饰画进 `selection-mode` / `mode-*-small` 大图：按原尺寸画、不裁剪（批次五"取左下角子区"推断被实机推翻）；位置用模板匹配定 |
| §23 | [23-v2-judgement-is-per-frame.md](23-v2-judgement-is-per-frame.md) | stable V2 判定是逐帧轮询（头自动 miss 计数、松键帧判定、预选、miss 闸不缩放）：从 V1 状态机改出的旧链 421 条 V2 回放仅 22 条对上，逐帧引擎 412/420 |
| §24 | [24-skin-lookup-exact-path.md](24-skin-lookup-exact-path.md) | 皮肤取图按相对路径精确找、不搜子目录；`[Mania]` 自定义路径找不到回退默认名（ChiZeSQR 4K 两侧大幅装饰缺失的根因） |
| §25 | [25-stack-reload-drops-optional.md](25-stack-reload-drops-optional.md) | 皮肤栈按字节表二次解析时，候选清单只取内置层：上层赢下的可选元素（mod 图标、scoreentry 字形）整个丢掉，退成缩写徽章或回退字形 |

已知但尚未踩到的坑（调研结论；两条已在 Phase 1 随移植预先处理）：
- skin.ini 的 `[Mania]` 段按 K 数重复出现，靠段内 `Keys` 值区分——普通 INI 解析器只留一段即出错（osu-skin-configurator 的 `ini_reader.rs` 已正确处理，已搬）。
- stable 回放帧内嵌的卷轴速度按有效 BPM 归一化，DT/HT 下必须乘回 rate 才能还原玩家真实设置（mania-hub 踩坑结论；卷速还原已按此实现）。
