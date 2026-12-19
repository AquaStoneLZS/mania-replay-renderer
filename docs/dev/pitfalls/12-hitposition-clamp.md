# §12 HitPosition 极端值无钳位 → 速度归零/note 全灭

## 机制

stable 把 skin.ini 的 HitPosition（480 单位游玩区、**从顶往下量**，默认 402）**钳位到 [240, 480]**：peppy 提交 c002184/PR #11186 自述"to match osu-stable implementation"，论坛帖 976158 原话"0 会被读作 240"，stable 截图像素实测判定线恰在 240/480 中点（误差 ≤0.4px）。我们解析时不钳，`HitPosition: 0` 直通全链：滚动速度公式 `hit×S/13720` **归零**（全谱冻结）、note/hint 全钉 y=0 画布外、小节线堆顶边——"4K 谱面播放只剩一根绿线"。

## 触发 / 复现

R_Skin_v3 (2).0_46K 4K 段 `HitPosition: 0` + M-A [test] 谱（testdata）。stable 允许写 0/负数（钳到 240 正常游玩）。

## 处置 / 教训

layout.rs 解析单点 `clamp(240.0, 480.0)` 修复（a5aa10e），下游 18 个消费点自动一致；判定在时间域零引用，对账不受影响。**速度耦合遗留已清**（1be5042 轨道收官刀）：卷速公式改 480×S/13720 与 stable 对齐（速度与 HitPosition 无关，hit 只改入屏提前量）——所有皮肤同卷速落速统一 +14~19%，待用户 stable A/B 终审。
