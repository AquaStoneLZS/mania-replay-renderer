# docs/ — 文档索引

给使用者的说明在根目录的 [README.md](../README.md) 和 [使用说明](release/使用说明.txt)；本目录是给开发者和 AI 编码助手的资料。

| 位置 | 内容 | 写作要求 |
|---|---|---|
| [dev/PLAN.md](dev/PLAN.md) | 已锁定的决策（D1–D17）、架构概览、未完成的计划 | 只放仍然有效的决策和没完成的事；已完成的工作写进 `CHANGELOG.md` |
| [dev/BACKLOG.md](dev/BACKLOG.md) | **待办唯一入口** | 一行一项、简短自足（细节归 pitfalls 或规格文档）；完成即删，结论进 `CHANGELOG.md` |
| [dev/frontend-redesign-spec.md](dev/frontend-redesign-spec.md) | 前端界面规格：布局、各模块、交互、动效、音效、i18n | 改界面行为时同步 |
| [dev/lazer-mode.md](dev/lazer-mode.md) | lazer 渲染模式的设计约定，以及它与 stable 模式的差异 | 改 lazer 模式行为时同步 |
| [dev/toolchain.md](dev/toolchain.md) | 环境与工具链、FFmpeg 复建、UPX 准备 | 新装或升级工具后更新 |
| [`dev/pitfalls/`](dev/pitfalls/README.md) | 踩过的坑，一条一文件 | 正文 ≤8 行（机制 / 触发 / 影响）；**§ 编号稳定**，源码注释按 §N 引用；索引见目录内的 README |
| [reference/sources.md](reference/sources.md) | 来源底账：参考仓库的许可与用法红线 | 引入新依赖或新参考来源时必须登记 |
| [reference/ffmpeg-source.txt](reference/ffmpeg-source.txt) | 随包 FFmpeg 的源码与许可见证 | 换 FFmpeg 版本时更新 |
| [`release/`](release/) | 随发布包的使用说明与发版说明 | 面向玩家，发版前更新 |

写作总则：写给下一个接手的人和 AI 助手；写"为什么"而不只"是什么"；只写现状，不写过程（日期式的状态句、流水账、提交哈希都不要）；不出现个人 ID、玩家名、本机路径等私人信息；过时的内容直接删除，不留僵尸段落。
