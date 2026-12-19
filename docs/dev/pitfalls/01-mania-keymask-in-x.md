# §1 mania 回放的键位掩码在 x 字段，不在 z

**机制**：stable 的 mania 回放帧是 `w|键掩码|光标Y噪声|0`——按键状态写在 **x 字段**（字段 1），y 是鼠标噪声浮点数，z 恒 0；末尾有标记帧 `-12345|0|0|<RNG种子>`，种子在 z。
**触发**：拿通用解析器（Wieku/rplpa 的 `KeyPressed` 从 z 读）直接消费 mania 回放 → 解析出 0 个按键，判定全 miss。
**复现**：`src-tauri/tests/osr.rs::mania_keymask_lives_in_x_field`（DONUT HOLE 夹具，中段帧 `21|12|7.67|0`）。
**影响**：判定层（B5）必须从 `Frame::x` 取键掩码；引用 rplpa 代码时不得照抄其 `KeyPressed` 结构。

来源佐证：prelude `Data/OsuClientInterop/Replays.fs`（`uint16 parts.[1]`）+ 两条真实回放夹具解剖（2026-09-25）。
