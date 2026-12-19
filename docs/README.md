# docs/ — 知识库索引

使用者看根目录的 [README.md](../README.md) 与 [CHANGELOG.md](../CHANGELOG.md)；本目录是给开发者和 LLM 的资料。

| 位置 | 用途 | 写作要求 |
|---|---|---|
| [dev/PLAN.md](dev/PLAN.md) | 计划与判据的 SSOT：已锁定决策、里程碑与验收标准 | 只放"未完成的"；完成的在 `CHANGELOG.md` 记一段 |
| [dev/BACKLOG.md](dev/BACKLOG.md) | **待办唯一入口** | 一行一项、简短自足（细节归 pitfalls/规格）；完成即删，结论进 `CHANGELOG.md` |
| [dev/lazer-L3-L4-plan.md](dev/lazer-L3-L4-plan.md) | lazer 模式 L3/L4 的展开计划与录像规格 | L4 完成后结论进 `CHANGELOG.md`，本文删除 |
| [dev/frontend-redesign-spec.md](dev/frontend-redesign-spec.md) | 前端设计规格（tokens、布局、交互、渲染场景） | 改界面行为时同步 |
| [dev/toolchain.md](dev/toolchain.md) | 环境与工具链、FFmpeg 复建、UPX 准备 | 新装/升级工具后更新 |
| `dev/pitfalls/` | 坑位（一条一文件） | 正文 ≤8 行（机制/触发/复现/影响）；**§ 编号稳定**，源码注释按 §N 引用；索引见 [dev/pitfalls/README.md](dev/pitfalls/README.md) |
| `reference/sources.md` | 来源底账：参考仓库的许可与用法红线 | 引入新依赖/新参考来源时必须登记 |
| `release/` | 随发布包的使用说明与发布说明 | 面向玩家，发版前更新 |

写作总则：文档写给下一个接手的人和 LLM；写"为什么"而不只写"是什么"；过时内容删除或标注，不留僵尸段落。
