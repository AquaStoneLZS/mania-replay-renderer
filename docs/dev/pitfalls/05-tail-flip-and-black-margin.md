# §5 stable LN tail 默认竖直翻转（引擎行为）+ 不透明黑边距皮肤

- **机制**：stable v2.5+ 画 LN tail 图（`NoteImage*T`）时默认**竖直翻转（Y 镜像，X 不动）**——官方 wiki 只用 "flipped"、从不用 "rotated"，且存在 `NoteFlipWhenUpsideDownT`（=0 可关，缺省跟随 `NoteFlipWhenUpsideDown`=1）。**此前考据误记为"旋转 180°"**：当时三路核查的关键词 `NoteTailRotation` 是幽灵键，漏了真实存在的 `NoteFlipWhenUpsideDown*`；X 镜像会把水平不对称的 cap art 平移出错位（星見雅 `_LNC` 左黑边 10/右 12 texel，180° 实测接缝白线两侧反向错位 ≈1.7px"歪"，Y 镜像严丝合缝——2026-09-29 用户实机复验发现并纠正）。同时该资产家族（星見/神人/神秘 `_LNB`/`_LNC` 族）依赖 stable 纯黑游玩区"藏黑"。
- **触发**：渲染器原样绘制 → ∪ 碗悬空+黑底显形（最初的"黑盒+灰拱"）；按 180° 绘制 → 对称皮肤看不出、不对称皮肤 tail 歪斜。lazer `LegacyHoldNoteTailPiece.cs` 无翻转属 **known difference**，勿当 stable 依据照抄。
- **处方**：绘制点施加 Y 镜像（X 不动）；列底先铺不透明黑再叠 `Colour{n}`（alpha=0 净效果=纯黑）；body 接缝扩边仅在 cap **不透明覆盖率 ≥0.25 且绘制高度 ≥2px** 时生效——"存在不透明像素"判据曾被 1000² 画布上的 1 个杂散墨点击穿（Minto/和泉纱雾），透明/亚像素 cap 盖不住探入带，会在 tail_y 上方露出 body tile 底部切片（FTR.LK 的 1px 线、三合一/和泉纱雾的矩形带，2026-09-29 两轮修复）。
