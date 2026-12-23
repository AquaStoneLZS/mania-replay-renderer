# 坑位索引

> 一坑一文件，命名 `NN-短标题.md`，正文尽量控制在 8 行以内（机制、触发、处方或现状）。**§ 编号一经分配永不复用**——源码注释按 §N 引用。新坑追加到表尾，并在这里登记。

| § | 文件 | 一句话 |
|---|---|---|
| §1 | [01-mania-keymask-in-x.md](01-mania-keymask-in-x.md) | mania 回放的键掩码在 x 字段，不在 z；rplpa 的通用 `KeyPressed` 对 mania 无效 |
| §2 | [02-dt-window-boundary.md](02-dt-window-boundary.md) | DT / HT 下 300g 与 300 的判定边界（已解决）；`PASS*` 保留为防御性的结论 |
| §3 | [03-early-press-assignment.md](03-early-press-assignment.md) | 密集杰克谱里极早按压的指派，与 stable 存疑 |
| §4 | [04-troll-skin-ln-body.md](04-troll-skin-ln-body.md) | 投皮的长条身：`NoteBodyStyle` 默认平铺不是拉伸，尾巴的视觉画在超高身图的顶部 |
| §5 | [05-tail-flip-and-black-margin.md](05-tail-flip-and-black-margin.md) | stable 的长条尾默认竖直翻转；黑边距的皮肤靠纯黑的游玩区藏黑 |
| §6 | [06-pooled-scratch-overblit.md](06-pooled-scratch-overblit.md) | 池化的暂存缓冲加上巨大的贴图格，越界的内容会跟着上屏；渲染层的性能改造要附真实谱面的逐像素对比 |
| §7 | [07-frontend-embedded-at-build.md](07-frontend-embedded-at-build.md) | 前端资产在编译期嵌进 EXE：只改 `src/` 不重建，拿旧 EXE 复验必然"修复没生效" |
| §8 | [08-wgpu-silent-black.md](08-wgpu-silent-black.md) | wgpu 的 WebGPU 静默黑屏：四层问题叠加，全部不报错；排查先挂 error handler、开 devtools |
| §9 | [09-sv-rewind-direction-misread.md](09-sv-rewind-direction-misread.md) | SV 倒流域的方向误判：程序化的像素读数要肉眼复核；stable 的时钟只到秒，不能当毫秒锚 |
| §10 | [10-gpu-cpu-dual-impl-verify.md](10-gpu-cpu-dual-impl-verify.md) | GPU 与 CPU 两套实现，每个行为域都要分别验证；批量替换后逐处复核 |
| §11 | [11-skin-ini-trailing-comments.md](11-skin-ini-trailing-comments.md) | skin.ini 行尾的 `//` 注释不剥掉：逗号列表逐项归零、单值落回默认、布尔翻转 |
| §12 | [12-hitposition-clamp.md](12-hitposition-clamp.md) | HitPosition 要钳在 [240, 480]，否则音符全灭；卷速与它无关 |
| §13 | [13-ln-release-harmony.md](13-ln-release-harmony.md) | 长条的释放判定：头偏差与尾偏差求和后比档梯；残余来自极少数重叠的极值 |
| §14 | [14-new-elementkind-checklist.md](14-new-elementkind-checklist.md) | 新增一种皮肤元素要同步的七处：三处是显式匹配（漏了编译报错），四处靠运行时 |
| §15 | [15-inference-needs-reconciliation.md](15-inference-needs-reconciliation.md) | 推演出来的结论必须先过对账：50 档曾被做成死档，被真实回放证伪后回滚 |
| §16 | [16-skin-x-screen-space.md](16-skin-x-screen-space.md) | 皮肤的 X 值住在 stable 的屏幕空间里（窗宽归一化到 480 高，16:9 下是 854），不是 640 的游玩区 |
| §17 | [17-single-shot-update-infinity.md](17-single-shot-update-infinity.md) | `process_entire()` 等于 update(∞)：到期判据不能用 `now`，要用计划值 |
| §18 | [18-scroll-speed-real-time.md](18-scroll-speed-real-time.md) | 卷速是真实时间的量、渲染时钟是谱面毫秒：渲染侧统一除以 rate |
| §19 | [19-gpu-anisotropic-parity.md](19-gpu-anisotropic-parity.md) | 驱动的各向异性取样会让预览和导出的像素分叉；按精灵自己算取样范围 |
| §20 | [20-webgl-surface-unorm.md](20-webgl-surface-unorm.md) | WebGL2 选到 sRGB 的表面格式会把画面再编码一次 |
| §21 | [21-score-mode-follows-replay.md](21-score-mode-follows-replay.md) | 计分模式不能跨回放记住：打开回放时跟随回放本身 |
| §22 | [22-packed-skin-page-art.md](22-packed-skin-page-art.md) | 投皮把整页装饰画进单个元素的大图：按原尺寸画，不裁剪、不挪位 |
| §23 | [23-v2-judgement-is-per-frame.md](23-v2-judgement-is-per-frame.md) | stable 的 ScoreV2 是逐帧轮询，不能从 V1 的状态机改出来 |
| §24 | [24-skin-lookup-exact-path.md](24-skin-lookup-exact-path.md) | 皮肤取图按相对路径精确找；`[Mania]` 里自定义的路径找不到就回退默认名 |
| §25 | [25-stack-reload-drops-optional.md](25-stack-reload-drops-optional.md) | 皮肤栈按字节表二次解析时，会丢掉可选元素 |
| §26 | [26-realm-legacy-link-list-type.md](26-realm-legacy-link-list-type.md) | 从旧版 lazer 升级上来的 `client.realm`，链接列表的类型编号还是 13 |

---

[返回文档索引](../../README.md)
