# §2 DT/HT 下 300g/300 的判定边界（已解决：LN 和制）

**机制**：stable 判定 DT 回放按墙钟轴计量误差（chart delta ÷ rate 对 OD 窗口），窗口链是 `(int)(公式 × mod × rate)` 整数域；LN 释放的 300g/300 头界 = `1.2/1.1 × w300g/w300` 乘在**整数化后**的窗上。
**症状（已消除）**：200/100/50/miss 四桶精确、LN 的 300g/300 有 ~21/1636 错位（prelude 的 W320=19.5 域略宽）。
**复现**：`src-tauri/tests/judge.rs::parity_donut_hole_with_dt`——DONUT HOLE（DT）现 [1315,772,41,2,1,5] vs 头 [1315,772,40,3,1,5]（300g/300/50/miss 精确，残 200+1/100−1=相位歧义）。
**影响**：rate≠1 的判定与 stable 头一致；replay-check 的 `PASS*`（仅 300g/300 差）保留为防御判定。
