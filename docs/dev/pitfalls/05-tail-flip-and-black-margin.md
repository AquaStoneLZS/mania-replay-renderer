# §5 stable 长条尾的竖直翻转与贴图黑边

**机制**　stable 画面模式在 v2.5 起默认竖直翻转长条尾图（`NoteImage*T`）。`NoteFlipWhenUpsideDownT` 置 0 可关闭这层基础翻转。按 [osu 官方 wiki](https://osu.ppy.sh/wiki/en/Skinning/skin.ini#mania)，上卷时还要处理 `NoteFlipWhenUpsideDown` 和分列的 `NoteFlipWhenUpsideDown#T`。渲染器将两层翻转叠加，默认下卷时翻转，上卷时恢复正向。lazer 源码 `osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyHoldNoteTailPiece.cs` 在 `OnDirectionChanged` 中把相反的方向传给 `LegacyNotePiece.cs`，两者的默认朝向也相反。

**触发**　尾图朝向有误时，碗形端盖会悬空。旋转 180° 会同时交换左右，不对称的端盖接缝可错开约 1.7 像素。只做 Y 镜像可以保持横向位置。部分长条贴图自带不透明黑边，轨道透明时仍会显示这些像素。

**处方**：绘制点施加 Y 镜像。保留贴图本身的黑边，[轨道底色](../rendering.md#轨道颜色与透明度)独立合成到谱面背景上。身图接缝的扩边只在端盖的**不透明覆盖率 ≥ 0.25 且绘制高度 ≥ 2px** 时生效——"存在不透明像素"的判据会被 1000² 画布上的一个杂散墨点击穿（[§4](04-troll-skin-ln-body.md)）；透明或亚像素的端盖盖不住探入的带子，会在尾巴上方露出身图底部的切片。
