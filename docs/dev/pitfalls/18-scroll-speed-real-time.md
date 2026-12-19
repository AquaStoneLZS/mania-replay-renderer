# §18 卷速是真实时间量，渲染时钟是谱面毫秒：DT/HT 下必须除以 rate

**机制**：`scroll_speed_px_per_ms(setting)` 定义为每**真实**毫秒的下落距离；渲染器按**谱面**毫秒推进 note（DT 下谱面 1.5 ms = 真实 1 ms）。两者直接相乘 → DT 落速 ×1.5、HT ×0.75。
**触发**：Phase 1 起预览一直如此，常速下两种时钟重合而被掩盖；Phase 2 成片在 DT/HT 下逐帧量 note 位移才暴露（DT 旧片 252 px vs 预期 168 px / 4 帧）。
**修法**：渲染侧一律用 `chart_scroll_speed_px_per_ms(setting, rate) = 真实速度 / rate`（session / render-frame 同源），回归测试锁 0.75/1/1.5× 同卷速同下落距离。
**纪律**：凡把"设置量"喂给按谱面时钟运转的代码，先确认量纲是真实时间还是谱面时间；常速样本对这类错误天然失明，验收必须带 DT/HT 样本。
