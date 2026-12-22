# §2 DT / HT 下 300g 与 300 的判定边界（已解决）

**机制**：stable 判 DT 回放时，误差按墙钟轴计量：谱面偏差 ÷ rate，再比 OD 窗口；窗口链是 `(int)(公式 × mod × rate)` 的整数域。长条释放的 300g / 300 头界（1.2 × w300g、1.1 × w300）乘在整数化之后的窗上。
**症状（已消除）**：200 / 100 / 50 / miss 四档精确，长条的 300g / 300 有约 21/1636 错位——prelude 在 W320 = 19.5 的域里略宽。
**现状**：rate 不为 1 时判定与 stable 的记录一致。`src-tauri/tests/judge.rs::parity_donut_hole_with_dt`：DONUT HOLE（DT）重判得 [1315, 772, 41, 2, 1, 5]，记录是 [1315, 772, 40, 3, 1, 5]，只剩 200 多 1、100 少 1 的帧相位歧义（[§17](17-single-shot-update-infinity.md)）。
**影响**：`replay-check` 的 `PASS*`（只有 300g / 300 两档不同）保留为防御性的结论。
