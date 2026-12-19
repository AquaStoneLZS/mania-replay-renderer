# §6 池化 scratch + 巨 tile：越界内容随 blit 整体上屏

- **机制**：LN body 的 tile 高 = 列宽×贴图纵横比，投皮皮肤可达 35156px ≫ 游玩区。scratch 池化后
  池高由"迄今最长的身体"决定；当前短 LN 只铺自己的 clip 行数，但巨 tile 光栅时会把**整个池**
  （含超出本 LN clip 的行）都涂上 slab——blit 若取整池，身体就延伸到头图以下（用户 LN Feast
  纯 LN 图实机抓到：断层/飞出判定线）。
- **触发**：① 池化/复用任何"按需 grown"的缓冲；② tile/贴图尺寸远超当前 clip；③ 上一条 LN 比
  当前 LN 长。三者叠加必现。fixture 全用同一几何时像素断言踩不到（池从不换高度），需要真实
  高密度长短交替谱面对账。
- **处方**：blit 用 `PixmapRef::from_bytes(data, w, 本次 clip 行数)` 有界取视图（`data.len() <
  data_len` 才拒绝，**大缓冲合法**，零拷贝）；池保留 grow-only + 用前 fill(0) 双保险。
  见 `render::draw_hold_body`（2026-09-29 修复 71e330b）。
- **教训**："逐像素断言绿"≠"无回归"——断言 fixture 的场景覆盖决定有效性；渲染层任何性能改造
  必须附**真实谱面双构建逐像素对账**（git worktree 检出基线 + 同参双渲 diff，见 BACKLOG
  "回归对账方法"）。
