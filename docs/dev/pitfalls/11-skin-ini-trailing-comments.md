# §11 skin.ini 行尾 `//` 注释未剥 → 逗号列表逐项归零 / 布尔翻转

## 机制

stable 从每行第一个 `//` 起截断（lazer `LegacyDecoder.StripComments` 同款；上游 ini-reader.js **不**剥）；我们的 split_kv 原样保留注释，下游按值严格解析后五毒齐发：逗号列表非法项落 0（`ColumnWidth: 66,66,66,66 //66 77` → 第 4 列宽 0 → 4K 只剩三轨）、单值落默认（`HitPosition: 436 //446` → 静默回 402）、colour 整体落默认、**布尔翻转**（`JudgementLine: 0 // x` → true）、字符串键丢元素。

## 触发 / 复现

皮肤作者行尾注释是社区常态（用户 23 只皮肤中 Cirno/simytna 中招，FTR.LK 等无注释者无症状，极易误判为"皮肤兼容性"玄学）。

## 处置 / 教训

ini_reader.rs `parse_ini` 行级剥 `//` 修复（commit dd89d62）；"invalid→0" 逐项语义经 ppy issue #26464 证实恰是 stable 行为，勿改。同族未修：逗号列表**尾逗号/浮点项**（FTR.LK 5K `73,73,73,73,73,`）同样落 0，仅 5K 触发，见 BACKLOG 已知开口。
