# §13 LN 释放判定 = 原式和制（`ManiaJudge::ln_tail_grade`）

stable 的 LN 尾判 = **原式和制**（公式逐行取证写在 `judge.rs` 的 doc 注释）：num4 = |pressTime − head|（深早按超 50 窗钉 tail−1）、num5 = |num3 − tail|（num3 = held ? now : releaseTime，镜像折叠不改变 |Δ|）、num6 = num4 + num5；档梯 = 头界（1.2·w300g / 1.1·w300 / w200 / w100）∧ 和界（2.4·/2.2·/2×）；晚松超 w50 → miss；掉落的 300g/300 → 200 赎回。窗口走整数域链（§2 随此关闭）。
**实证**：donut DT 的 21 个 300g/300 边界差归零；M-A 0.85x / Impossible JACK 两张历史 FAIL 全桶转 PASS；hehehe 保持精确（aleph-0 保留 2 例相位残差——§17）。
**残留**：gems L1=10（对象级候选已落，数字钉于 `tests/judge.rs::parity_gems_ln_master`；残余=极少数重叠极值 + hub tick 槽列级近似）。
