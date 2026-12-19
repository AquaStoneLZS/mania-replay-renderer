# 10 — GPU/CPU 双实现的 SV 行为必须分别程序化验证

> SV 分段滚动改造的渲染验证全走 CPU（render-frame），GPU drawlist 的
> 单测又全用无 timing points 的合成谱（匀速下新旧实现等价）——双重
> 盲区导致 GPU `dist_row` 批量替换**静默未命中**漏进提交（4fe2508 修）。

症状指纹（用户实机）：GPU 管线 note 全钉判定线而 **CPU 正常**、小节线
正常（barline 块当时已命中替换、note 块没换——同文件内部分块替换的
"部分命中"组合症状）。

1. 同文件分块批量替换（python replace 无 assert）会静默漏改——替换
   后必须 grep 复核每一处改动点；
2. 双实现（GPU drawlist / CPU draw）的**每个行为域**都要有各自的
   回归单测：匀速合成谱测不出 SV 路径，已补 teleport 红线 GPU 回归
   单测（`sv_teleport_red_line_places_notes_correctly`）；
3. 同批构建坑（版本戳 unknown 降级与 `.git` 垃圾文件）见提交 afef5c6。
