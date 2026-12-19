# §13 LN 释放判定：原式和制（旧 R2'/R3 拟合规则与早松 open problem 已作废）

（2026-10-11 重写；旧版三规则随 `ln_judgement` 删除——历史见 git log 与 testdata 对账。）

stable 的 LN 尾判 = **原式和制**（`ManiaJudge::ln_tail_grade`，公式逐行取证写在其 doc 注释）：
num4 = |pressTime − head|（深早按超 50 窗钉 tail−1）、num5 = |num3 − tail|（num3 = held ? now : releaseTime，
镜像折叠不改变 |Δ|）、num6 = num4 + num5；档梯 = 头界（1.2·w300g / 1.1·w300 / w200 / w100）∧ 和界
（2.4·/2.2·/2×）；晚松超 w50 → miss；**曾掉落的 300g/300 → 200 赎回**。窗口走整数域链（§2 随此关闭）。
**实证**：donut DT 的 21 个 300g/300 边界差归零；M-A 0.85x / Impossible JACK 两张历史 FAIL 全桶转 PASS；
hehehe 保持精确（aleph-0 保留 2 例相位残差——§17）。
**残留**：gems L1=10（对象级候选重构已落——15a2ec2；残余=极少数重叠极值与 hub tick 槽列级近似），
数字钉于 `tests/judge.rs::parity_gems_ln_master`。tick 层（combo 100ms）见 hub-mods-kaoju §21-22。
