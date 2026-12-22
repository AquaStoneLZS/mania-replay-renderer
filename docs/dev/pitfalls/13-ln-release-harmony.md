# §13 长条的释放判定：头偏差与尾偏差求和后比档梯

**机制**：stable 的长条尾判是**头偏差与尾偏差求和后比档梯**（stable 实机录像反推；档梯见 [judging.md](../judging.md) §3，公式在 `judge.rs` 的 `ln_tail_grade` 文档注释）。头偏差 = |按下参照 − 头|（深早按超过 50 窗时，参照钉到尾 − 1）；尾偏差 = |松键参照 − 尾|（到期仍按住时参照取判定帧；镜像折叠不改变绝对值）。两者之和依次比 300g / 300 / 200 / 100 的头界与和界；晚松超过 50 窗判 miss；掉落过的 300g / 300 压到 200。窗口走整数域链（[§2](02-dt-window-boundary.md) 随此关闭）。
**实证**：donut DT 的 21 个 300g / 300 边界差归零；M-A 0.85x 与 Impossible JACK 两张历史上失败的谱全部转 PASS；hehehe 保持精确（aleph-0 保留 2 例相位残差，见 [§17](17-single-shot-update-infinity.md)）。
**残留**：gems L1 = 10，钉在 `tests/judge.rs::parity_gems_ln_master`。残余来自极少数重叠的极值，以及 hub 的 hold tick 按列近似。
