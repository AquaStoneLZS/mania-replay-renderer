# §10 — GPU/CPU 双实现的 SV 行为必须分别程序化验证

> SV 分段滚动改造的渲染验证全走 CPU（render-frame），GPU drawlist 单测又全用无 timing points 的匀速合成谱（新旧实现等价）——双重盲区让 GPU `dist_row` 批量替换**静默未命中**漏进提交。症状指纹（实机）：GPU note 全钉判定线而 **CPU 正常**、小节线正常（barline 块已命中替换、note 块没换——同文件内部分块替换的"部分命中"组合）。

1. 同文件分块批量替换（python replace 无 assert）会静默漏改——替换后必须 grep 复核每一处改动点；
2. 双实现（GPU drawlist / CPU draw）的**每个行为域**都要有各自的回归单测：匀速合成谱测不出 SV 路径（已有 `sv_teleport_red_line_places_notes_correctly`）；
3. 勿在 src-tauri/ 内遗留 `.git` 垃圾文件——版本戳会降级为 unknown。
