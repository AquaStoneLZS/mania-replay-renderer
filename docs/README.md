# 文档索引

| 我想做什么 | 从这里开始 |
|---|---|
| 下载和导出第一段视频 | [最新正式版](https://github.com/AquaStoneLZS/mania-replay-renderer/releases/latest) · [中文快速开始](../README.md#快速开始) · [English](../README_EN.md#quick-start) |
| 补谱、换肤、调偏移或查看导出参数 | [随包使用说明](release/使用说明.txt) |
| 查看版本变化 | [发布说明](release/发布说明.md) |
| 核对回放与游戏内成绩 | [判定与计分](dev/judging.md) · [命令行对账](dev/cli.md#replay-check对账) |
| 编译、验收和打包 | [环境与工具链](dev/toolchain.md) · [贡献指南](../CONTRIBUTING.md) |

## 开发文档

第一次接手按这个顺序：[README.md](../README.md)（项目是什么）→ [AGENTS.md](../AGENTS.md)（协作规则，AI 编码助手必读）→ [architecture.md](dev/architecture.md)（仓库地图与设计决策）→ 要改哪部分就进对应的文档。

## 索引

| 文档 | 内容 | 什么时候要改它 |
|---|---|---|
| [dev/architecture.md](dev/architecture.md) | 仓库布局、预览与导出两个宿主、一次播放的路径、模块地图、前后端接口、设计决策（D1–D18）、已知限制 | 动目录或模块划分、定下新的设计决策时 |
| [dev/judging.md](dev/judging.md) | 判定与计分：三套规则的窗口、判定流程、计分公式 | 改判定或计分时 |
| [dev/rendering.md](dev/rendering.md) | stable 模式的画面：渲染层、坐标与舞台、滚动、卷速还原、SV、背景 | 改渲染约定时 |
| [dev/skin.md](dev/skin.md) | 皮肤的加载、取图、布局、动画帧、皮肤栈与三层回退 | 改皮肤查找或回退规则时 |
| [dev/skin-layout-coverage.md](dev/skin-layout-coverage.md) | stable 布局字段的读取、用途和限制 | 查配置已读取但画面未变化的问题 |
| [dev/skin-element-coverage.md](dev/skin-element-coverage.md) | stable 贴图从解析到绘制的路径与测试 | 查漏图、共享文件、延迟加载和绘制条件 |
| [dev/lazer-mode.md](dev/lazer-mode.md) | lazer 渲染模式的设计约定，及它与 stable 模式的差异 | 改 lazer 模式行为时 |
| [dev/frontend.md](dev/frontend.md) | 前端界面规格：布局、各悬浮窗、交互、动效、音效、i18n | 改界面行为时 |
| [dev/audio.md](dev/audio.md) | 歌曲的解码、按需读取、变速不变调、导出混音 | 改音频时 |
| [dev/export.md](dev/export.md) | 导出的流程、输出规格、编码器选择、随包的 ffmpeg | 改导出时 |
| [dev/cli.md](dev/cli.md) | 四个命令行工具：export-replay、render-frame、replay-check、skin-check | 改命令行参数时 |
| [dev/toolchain.md](dev/toolchain.md) | 环境与工具链、构建档位、UPX 与 FFmpeg 的准备 | 新装或升级工具后 |
| [`dev/pitfalls/`](dev/pitfalls/README.md) | 踩过的坑，一条一文件；索引在目录内的 README | 踩到新坑时 |
| [reference/sources.md](reference/sources.md) | 来源底账：参考仓库的许可与用法红线 | 引入新依赖或新参考来源时 |
| [reference/ffmpeg-source.txt](reference/ffmpeg-source.txt) | 随包 FFmpeg 的源码与许可见证 | 换 FFmpeg 版本时 |
| [`release/`](release/) | 随发布包的使用说明与发版说明 | 发版前 |

## 写作要求

文档写给下一个接手的人和 AI 编码助手。

- 文档开头写明给谁看、涵盖什么；一篇只管一个主题。新增或删除文档时同步上面的索引。
- 写"为什么"而不只写"是什么"；只写现状，不写过程——日期式的状态句、流水账、提交哈希都不要。
- 不出现个人 ID、玩家名、皮肤名、本机路径等私人信息。
- 改行为必须同步对应文档；过时的内容直接删除，不留僵尸段落。
- 代码注释用稳定编号引用文档，编号一经分配不再复用：设计决策 `D1–D18` 在 [architecture.md](dev/architecture.md)，坑位 `§1–§26` 在 [dev/pitfalls/](dev/pitfalls/README.md)，前端规格按 `frontend.md §N`。
