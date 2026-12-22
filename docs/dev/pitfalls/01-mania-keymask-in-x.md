# §1 mania 回放的键位掩码在 x 字段，不在 z

**机制**：stable 的 mania 回放帧是 `w|键掩码|光标Y噪声|0`——按键状态写在 x 字段（第 1 个字段），y 是鼠标噪声浮点数，z 恒为 0。末尾有一个标记帧 `-12345|0|0|<随机种子>`，种子在 z。
**触发**：拿通用解析器直接消费 mania 回放。rplpa 的 `KeyPressed` 从 z 读，会解析出 0 个按键，判定全 miss。
**影响**：判定层必须从 `Frame::x` 取键掩码；引用 rplpa 的代码时不能照抄它的 `KeyPressed`。
**测试**：`src-tauri/tests/osr.rs::mania_keymask_lives_in_x_field`（用 DONUT HOLE 夹具，中段帧带 4K 键掩码）。
佐证：prelude `Data/OsuClientInterop/Replays.fs`（`uint16 parts.[1]`）。
