# §4 投皮 LN body：stable 默认平铺而非拉伸，尾巴视觉画在超长 body 图顶部

- **机制**：skin.ini `NoteBodyStyle`（version ≥ 2.5）默认 1 = 按贴图原始宽高比从 NoteT（tail 端）向 NoteH 平铺；0 才是整图拉伸 head→tail，2 从 head 端平铺。语义依据 lazer 源码 `LegacyBodyPiece.cs`（MIT）+ stable 实机对照。
- **投皮**：皮肤作者把尾巴视觉画在超高 body 图（如某投皮的 `mania/arrows/4.png` = 128×40000，顶部半透明圆拱）顶部、NoteT 配全透明图（`5.png` 128×1）——一格 tile 高 ≫ 游玩区，永远只显示图片顶部切片，视觉尾巴比真实 hold 短。
- **触发**：渲染器若把 body 图拉伸到 [head, tail] 区间，投皮皮肤的圆拱被压扁糊掉，LN 尾巴"看起来被截断"。
- **复现**：任一上述投皮的 4K 段 + 任意含 LN 谱面；正确画法 = 平铺绘制（tile 高 = 列宽 × img_h/img_w，样式 1 图片顶部锚 tail 端）。
- **影响**：渲染器已按 0/1/2 三种 NoteBodyStyle 实现（`render::draw_hold_body`）；样式 2 无人用、按对称逻辑实现，遇到真实皮肤再校准。
- **文件格式**：部分皮肤的 `holdbody.png` 实际存的是 TIFF。预览与导出按文件内容解码 PNG、JPEG 和 TIFF，皮肤查图还接受 `.tif`、`.tiff`；长按条解码失败时，GPU 使用紫色保底块，避免引用未上传的纹理槽。
- **实例库**：一只投皮（128×40000 body + 128×1 透明 tail）；同族的另一只——`NoteImage*T` = **1×1 全透明**、body = 96×30000 且顶部约 100 行 alpha 仅 12–26（渐隐拱），观感"可见拱下移约 100px"属 art 本体，stable 同样如此；同族还有两只——Tail.png = 1000² 全透明画布 + 1 个杂散不透明墨点，"存在不透明像素"判据会被击穿，须用覆盖率判据（§5）。透明 tail 的共同推论：body 接缝不得向 cap 探入（cap 盖不住），否则平铺回铺会把 body 底部切片示众（处方见 §5）。
