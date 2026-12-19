# §14 新增 ElementKind 的七处同步点

## 机制

ElementKind 新增变体时，`skin/mod.rs` 的枚举定义只是第一步——另有六处必须同步，漏一处即静默降级或行为漂移。重构 P2-1 后 `family_of`/`fallback_color`/`timing_for` 三处已是逐变体显式臂（无 `_ =>`），**漏改这三处 = 编译期直接报错**；其余三处仍是运行时的，编译器帮不上。

## 同步点清单

1. 枚举定义（skin/mod.rs `ElementKind`）；2. `family_of`（分批家族归属，显式臂）；3. `fallback_color`（降级色，显式臂）；4. `timing_for`（动画节奏，显式臂）；5. `load_with` 的 resolve 调用表（不 resolve = 元素永远不存在）；6. 绘制点（CPU render 或 GPU drawlist，至少一侧）；7. 分批 family 装配（家族归属决定货运时机，已含在 2）。测试辅助 `skin::all_kinds()`（cfg(test)）记得补样本，否则对拍测试覆盖不到新变体。另外在 `tools/default-skin/generate.py` 给内置默认皮肤画上这张图并重跑脚本，否则 `tests/skin_stack.rs` 的内置皮肤全覆盖测试会失败。

## 漏一处的症状

漏 5 → 元素既不进 found 也不进 missing（缺失提示漏报）；漏 6 → 解析成功但永不绘制（画面缺件无报错）；漏 all_kinds → 新变体无对拍护栏，下一次显式臂手滑不报警。

## 教训

新增变体后先跑 `cargo test`（三处显式臂编译错会点名）+ grep `all_kinds` 补清单；对拍测试全绿再动绘制点。
