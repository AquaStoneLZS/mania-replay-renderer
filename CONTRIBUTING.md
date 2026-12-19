# 贡献指南

## 报告问题
提 issue 时写明下面几项，能大幅缩短定位时间：

- Windows 版本、显卡、osu! 的版本（stable / lazer）。
- 使用的渲染模式（stable / lazer）和复现步骤。
- 现象的截图，或导出成品里出问题的时间点。

回放、谱面和皮肤是个人数据，请不要提交进仓库；需要样本时维护者会单独向你索取。

## 提交 PR
- 先读 [AGENTS.md](AGENTS.md)：里面是本项目的约定——判定与解析只从 MIT 来源移植、许可红线、验证方式和文档要求。
- 判定和计分的改动必须附上对账结果：用 `replay-check` 重判真实回放，与 `.osr` 头里记录的成绩逐项对比。
- 预览和导出必须继续共用同一条渲染代码；改了画面要附上预览帧或导出帧的截图。
- 文档和注释只写现状与原因：不写日期式的状态句、过程流水和提交哈希，也不出现个人 ID、玩家名、本机路径等私人信息。

## 从源码构建
见 [README 的「从源码构建」](README.md) 和 [docs/dev/toolchain.md](docs/dev/toolchain.md)。开发文档的入口是 [docs/README.md](docs/README.md)，踩过的坑在 [docs/dev/pitfalls](docs/dev/pitfalls/README.md)。

## 许可
提交到本仓库的贡献按 [MIT 许可](LICENSE) 发布。不要提交 GPL 或无 license 来源的代码与素材；引入新依赖前先核对许可证，并登记到 [docs/reference/sources.md](docs/reference/sources.md)。
