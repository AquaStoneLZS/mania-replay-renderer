# §21 计分模式不得跨回放记住：打开回放必须跟随回放本身的计分体系

**机制**：计分模式（V1/V2/Lazer）同时换判定窗口族和 acc 口径（V2/Lazer 的 300g 按 305 计）。曾把抽屉选择写进 config.json，之后打开的每条回放都按它重判。
**触发**：用户某次切到 V2 后忘了切回，再打开 stable V1 回放。
**复现**：Shikanoko [UwU]（SS）在 `replay-check --score-mode v2` 下为 406×300g / 10×300、998740、acc 99.96%，与 .osr 头（408/8、999399、100%）对不上；画面上 acc 中途掉到 99.98%，看起来像判定出了错。
**修法**：`preview_load_bytes` 下发 `score_mode`（`Replay::native_score_mode`：带 lazer ScoreInfo → lazer；带 ScoreV2 mod（1<<29）→ v2；其余 v1）。新打开回放用它；换肤重建继承当前模式；抽屉切换只作用于当前回放，不落盘。
**纪律**：任何会改判定或计分口径的设置都不得静默跨回放生效。
