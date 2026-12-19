# §17 `process_entire()` 的 update(∞)：判定/渲染代码不得以 now 为到期判据

**机制**：`Processor::process_entire()` = `update(f32::INFINITY)`——对账 CLI 与 parity 测试一步到底；
应用（wasm 预览 / render-frame）是逐帧 `update(now_rel)`。任何"到期帧时间 = now"的判定在 ∞ 下退化
（如 LN 到期按住 num3 = now → rd = ∞ → 恒落 50），与逐帧路径分档不同。
**检测**：深审 2026-10-11 抓出 `miss_expired` V1 held 分支（`rd = now − tail`）——本批对账数字一度
建立在应用不会走的路径上。
**修法**：到期偏移用**计划值**（`tail + 窗`，与事件时间戳同源）= `ln_expiry_scaled`——两条路径语义一致。
**已知相位残差**：stable 的判定帧 = 到期后首个渲染帧（`now−tail` 比闸界多 0~一帧，且网格锚点/帧率不可从
`.osr` 反推）——num6 恰在档界附近的事件有 ±1 档歧义（aleph0 2 例 200↔100、donut 1 例、V1 样本约十几例）。
**纪律**：判定/渲染代码凡消费 `now`，必须证明 update(∞) 下语义仍稳定（预览=导出=对账同源铁律的判定域镜像）。
