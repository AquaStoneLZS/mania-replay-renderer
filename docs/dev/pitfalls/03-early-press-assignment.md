# §3 密集杰克谱中极早按压（≈−120ms）的指派边界与 stable 存疑

**机制**：stable 对按键的 note 指派疑似不是"窗口内最早的未击中 note"：M-A [Impossible JACK]（2973 物件 4K 杰克谱）中 3 次极早按压（delta −124/−117/−127ms，超出 200 窗 ±73.5 但在 50 窗 ±127.5 内）被 stable 判 200，我们按 prelude 规则（最早未击中 → 50）判 50。
**触发**：同列/相邻列 note 间隔 ≈100ms 的极高密度段，玩家提前量 ≈120ms 的按压。
**复现**：`replay-check --songs ../testdata/songs ../testdata/replay/WLlk2 - Musical Masterpiece - M-A [Impossible JACK] (2026-09-01) OsuMania.osr` → 200 差 3、50 差 3。
**影响**：仅影响极端密度谱的对账精度（该谱 2973 物件差 3）；我们的指派与 GosuMemory 逐事件 delta 一致，说明差异在 stable 内部的指派/窗口细节，非移植笔误。

研究素材：testdata/replay/ 三条 WLlk2 真实回放 + 对应倍率谱面（MD5 已验证配对）。
