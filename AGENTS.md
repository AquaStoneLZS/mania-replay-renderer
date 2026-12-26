# AGENTS.md

> 本文是写给 LLM 的项目说明与编写要求，LLM 在本工作区操作时请务必遵守。
> This document is written for LLMs, and LLMs must follow the requirements of this document when working in this workspace.
> 本工作区只有这一份 AI 指令文件（没有 CLAUDE.md 等镜像）；若与其它工具生成的指令冲突，以本文档为准。
> 如有任何不确定之处，请务必先向维护者提问。

## 0. 核心工作原则

维护者把重要的工作交给 AI 助手，是基于对其能力的信任。认真对待每项任务，目标是把要求的工作做完整，并交付正确、可靠、可验证的结果。

- 在已授权的范围内追查根因，主动修复发现的问题。范围外的问题按 §3 第 8 条处理。
- 按确认的范围完成任务，即使任务复杂也要做完必要步骤，达到约定的交付标准。
- 主动检查关键假设、边界条件和对相关功能的影响。复杂任务先充分分析，再用实际测试验证结果。
- 如实记录测试结果和已知错误，准确说明哪些检查已跑、哪些仍待验证。
- 按任务复杂度安排分析和验证，采用足以解决问题的最简单做法，避免重复分析和过度设计。
- 结束前按 §9 对照维护者的目标检查交付结果。

## 1. 项目介绍

本仓库是 **mania回放渲染器**（Mania Replay Renderer，仓库与 exe 名 `mania-replay-renderer`）——osu!mania 的离线回放渲染器：拖入 `.osr` 回放、选择皮肤、点击渲染，直接产出 mp4，定位是"即开即用"的单窗口小工具。
技术栈：Tauri 2（Rust 后端 + vanilla JS/CSS 前端，构建产物单 EXE）。
给使用者看的说明在 [README.md](README.md)，各版本的变更说明在 GitHub Releases（下一版的草稿是 [docs/release/发布说明.md](docs/release/发布说明.md)），仓库地图与设计决策在 [docs/dev/architecture.md](docs/dev/architecture.md)，全部文档的索引在 [docs/README.md](docs/README.md)。

## 2. 项目结构

```
mania-replay-renderer/
├── AGENTS.md                  ← 规则（本文档）
├── README.md                  ← 给使用者看的项目说明
├── README_EN.md               ← README 的英文版，改 README 时同步
├── CONTRIBUTING.md            ← 贡献指南
├── LICENSE                    ← MIT
├── THIRD_PARTY_NOTICES.md     ← 移植来源与随包内容的许可声明（随发布包分发）
├── build-all.cmd              ← 构建入口（wasm-pack + cargo），用法见 §4
├── package-release.cmd        ← 打包发布 zip
├── docs/                      ← 文档，入口 docs/README.md
│   ├── dev/                   ← 开发文档（不面向使用者）
│   │   ├── architecture.md    ← 仓库布局、模块地图、设计决策（D 编号）
│   │   ├── judging.md         ← 判定与计分：三套规则的窗口、流程与公式
│   │   ├── rendering.md       ← stable 模式的画面渲染
│   │   ├── skin.md            ← 皮肤的加载、取图与三层回退
│   │   ├── lazer-mode.md      ← lazer 渲染模式的设计约定
│   │   ├── frontend.md        ← 前端界面规格
│   │   ├── audio.md           ← 解码、变速与导出混音
│   │   ├── export.md          ← 导出流程与编码器
│   │   ├── cli.md             ← 四个命令行工具
│   │   ├── pitfalls/          ← 坑位：一条一文件、§编号稳定
│   │   └── toolchain.md       ← 环境与工具链
│   ├── reference/sources.md   ← 来源底账：哪些参考仓库能搬代码、哪些只能看思路
│   └── release/               ← 随发布包的使用说明与发布说明
├── src-tauri/                 ← Rust 后端：解析、判定、皮肤、GPU 绘制、导出、音频
│                                （src/bin/ 是命令行工具，tests/ 是集成测试）
├── src/                       ← 前端（vanilla JS/CSS）
├── tools/                     ← 构建脚本、内置默认皮肤的生成脚本、依赖许可原文
├── testdata/                  ← 测试素材区：真实回放/谱面/皮肤副本（个人数据，不入库）
└── temp/                      ← 临时产物与构建输出：用完即删（不入库）
```

## 3. 要求限制

1. **判定与解析必须对着 MIT 来源移植：**判定窗口/打分引擎抄 prelude（YAVSRG），.osr 抄 rplpa/prelude，皮肤层搬 osu-skin-configurator；每处移植在代码注释注明来源文件路径，便于对账溯源与上游比对。
2. **stable 行为照抄，不做"改进"：**判定窗口（含 50/miss 晚窗短 1ms、+0.5ms 取整这类怪规则）、皮肤元素级回退链、卷速还原公式都是**行为本身**——它们就是验收标准，不许"修正"成更自然的形式。理由：这些公式是社区对 stable 长期实测反推的结论，改一个符号就与真实成绩对不上。
3. **许可红线：**只从 MIT 来源搬代码（清单见 `docs/reference/sources.md`）；GPL（danser-go/interlude）与无 license（mania-hub）只作思路参考，**禁止抄码、禁止搬素材**；realm-core（Apache-2.0）只看文件格式、不搬代码；lazer 的 osu-resources 素材（CC-BY-NC）只在运行时从使用者本机的 lazer 安装读取，**不入库、不分发**；引入新依赖前先查许可证并登记进 sources.md。
4. **改行为必须同步文档：**代码改动同步对应 docs；里程碑验收通过 → 在 [docs/release/发布说明.md](docs/release/发布说明.md) 的「相对上一版的变化」里记一条，发版时贴进 GitHub Release。文档和注释只写现状与原因：不写日期式的状态句、过程流水和提交哈希，也不出现个人 ID、玩家名、本机路径等私人信息。
5. **每刀都要能断言：**把任务转成可验证的成功标准再动手；**不许对没跑过的东西说"已验证"**——手段与判据见 §6。
6. **素材纪律：**真实回放/谱面/皮肤一律放 `testdata/`（gitignored，个人数据不入库、不外传）；临时产物放 `temp/` 用完即删。
7. **不自行提交：**改动留在工作区，由维护者审阅后自己提交；交付时附一条建议的提交信息（简短中文）；不要 push。
8. **外科手术式修改：**只动任务要求触碰的东西，不顺手"改进"无关代码；发现无关问题报告不擅自修；自己的改动产生的孤儿（无用 import/变量）要清理。检验标准：每行改动都能追溯到任务本身。
9. **不猜，先说方案：**存在多种合理解读时全部列出，不默默选一个；有更简单的做法就说出来（必要时反驳）；动手前先说清方案，获认可后执行中不临时换方案。
10. **语言规范：**对话、文档、提交信息用中文；代码标识符与注释用英文；UI 文案走 i18n 资源（zh/EN 双语，zh 为基准）。
11. **出处标注规范：**文档、提交信息、代码注释中，stable 相关行为依据的出处只允许三种表述：**osu 官方 wiki**、**lazer 源码**（MIT）、**stable 实机录像反推**（含逐帧测量）。不引入其他出处类别或表述变体。lazer 渲染模式（D14）的行为出处只允许两种：**lazer 源码**（注明源文件路径；基准 tag `2026.1117.0-lazer`）、**lazer 实机录像对照**（基准版本下录制）。

## 4. 注意事项

**项目里最容易搞混的三件事**（其它都能查，这三件搞混会白干一天）：

1. **三类参考仓库三种用法，别混。**MIT 的（prelude / rplpa / osu-skin-configurator）可以搬代码；GPL 的（danser-go / interlude）只能当架构与渲染教材；无 license 的（mania-hub）连素材都不能搬，只参考公开思路（如卷速还原公式）。引用调研结论时写明来源仓库。
2. **判定器对不对，唯一的裁判是对账。**不看代码写得像不像，只看重判计数与 `.osr` 头里存的真实计数逐项是否一致。SS 回放是最狠的样本——每个 note 都必须落 300g/300 窗，差 1ms 就露馅。"逻辑看起来对"在判定这个领域不算数。
3. **预览与导出必须是同一条渲染代码。**预览=渲染第 N 帧，导出=渲染所有帧；一旦出现"预览画法"和"导出画法"两套实现，"预览即所得"这个核心卖点就破了。

**无需再查的既有事实**：工具链见 [docs/dev/toolchain.md](docs/dev/toolchain.md)——`cargo test` 跑全部在库测试；对账用 `replay-check` CLI（用法含 `--score-mode`），它已自动按 MD5 配对回放与谱面，不要手动对 MD5；skin.ini 重复 `[Mania]` 段的解析在 `ini_reader.rs`，不要手写。

**构建必须用 `build-all.cmd`**（wasm-pack 先行 + cargo build）：预览的 WASM 模块嵌在前端里，改任何 `src-tauri/src/` 下代码后**只跑 cargo build 会嵌入过期的 WASM**（症状：皮肤静默失效等"修复没生效"假象）。
正式构建产物统一放在 `temp/build-latest/`。构建脚本的 Cargo 缓存固定在 `temp/build-cache/` 并保留，供后续增量编译，勿删；有额外验收构建缓存时仍要在用完后清理。
`build-all.cmd` 默认走 `fast` 档（不做跨 crate 的 LTO、增量编译）且只编主程序；要用 `export-replay` / `render-frame` / `replay-check` / `skin-check` 时加 `-Tools`（未重编的工具 exe 会从 `temp/build-latest/` 移除）；发版与包体、性能验收用 `-Dist`（fat LTO 的 `release` 档），`package-release.cmd` 只接受 `-Dist` 产物。同一工作区不要同时跑两个 `build-all.cmd`：两边都写 `src/wasm/`，发版 exe 可能嵌进 `fast` 档的预览。

## 5. 对话要求

- 用中文交流。
- **先说方案再动手**：方案获认可后按方案执行，执行中不临时换方案。
- **"出报告 / 分析 / 评估" = 只读操作**，不修改任何文件。
- **陈述决策 ≠ 授权开工**：方向认可后，仍等明确指令再执行大动作（移动/删除/覆盖、系统配置变更、对外发布）。
- 实施前先复述一遍对需求的理解，避免做错方向。

## 6. 领域验证流程（本项目特有）

**"怎么才算验证过"**——按层次选手段，**不得用通用验证冒充项目验证**：

| 层次 | 手段 | 判据 |
|---|---|---|
| 判定 | 对账 CLI：重判 `testdata/` 真实回放，与 `.osr` 头里的真实计数逐项对比（`--score-mode v1\|v2\|lazer` 换窗口族；v2/lazer 以分数口径对账） | 在库 fixtures parity 全绿 + 已文档化的在案残差（见 `docs/dev/pitfalls/`）；SS 回放为必跑样本 |
| 解析 | .osr round-trip（decode→encode→decode 比对）；谱面解析对照已知谱抽查 | 字段级一致 |
| 渲染 | 预览帧与导出帧像素对比；成品抽帧核对音画同步 | 像素一致；击中瞬间与音乐对齐 |
| 皮肤 | 用 `testdata/` 里最怪的皮肤实测三层回退 | 不白屏，降级有提示 |

三条铁律：

1. **构建绿 ≠ 渲染对 ≠ 音画同步。**改完必须真渲染一段并按上表取证，不许拿"编译通过"交差。
2. **验收要能断言**：把任务转成"可验证的成功标准"（"修 bug" → "先写出复现它的用例，再让它通过"），循环到通过为止；弱判据（"能跑就行"）会不断返工。
3. **人工验收不可替代**：画面与手感的最终裁判是维护者的实机验收，机械指标全绿也要请维护者过目才算完成。

**禁忌**：不用合成/编造的回放冒充验收样本（必须真实成绩）；不引用本地临时路径当判据；不拿改过谱面 MD5 的样本冒充"定位失败"案例。

## 7. 参考链接

- [YAVSRG/YAVSRG → prelude/](https://github.com/YAVSRG/YAVSRG)（MIT）：判定窗口与打分引擎的**移植源**，及对账方法论
- [Wieku/rplpa](https://github.com/Wieku/rplpa)（MIT）：.osr 二进制格式解析参考
- [Sisurtic/osu-skin-configurator](https://github.com/Sisurtic/osu-skin-configurator)（MIT）：应用骨架与 UI 模板（Tauri 布局、CSS 设计系统、skin.ini 解析）
- [danser-go](https://github.com/Wieku/danser-go)（GPLv3，只作教材）：离线渲染管线架构
- [YAVSRG → interlude/](https://github.com/YAVSRG/YAVSRG)（GPLv3，只作教材）：下落式渲染细节
- [aleju03/mania-hub](https://github.com/aleju03/mania-hub)（无 license，只看思路）：卷速还原公式
- [ppy/osu（lazer）](https://github.com/ppy/osu)（MIT）：mania 规则集判定旁证（C#）；lazer 渲染模式的移植源
- [ppy/osu-framework](https://github.com/ppy/osu-framework)（MIT）：lazer 渲染模式的绘制原语
- [ppy/osu-resources](https://github.com/ppy/osu-resources)（CC-BY-NC，只在运行时读使用者本机）：lazer 贴图、音效、字体
- [osu! skinning wiki](https://osu.ppy.sh/wiki/en/Skinning/skin.ini)：skin.ini `[Mania]` 段官方规格
- 本地底账：`docs/reference/sources.md`（许可与用法红线）

## 8. 行为准则（Behavioral guidelines）

> 以下四节是社区标准文本的逐字英文原文（未翻译、未改写；源自 LeoBlackMT/osumania_map_analyser 的 CLAUDE.md）；其内部小节编号独立于本文档。

Behavioral guidelines to reduce common LLM coding mistakes.

**Tradeoff:** These guidelines bias toward caution over speed. For trivial tasks, use judgment.

## 1. Think Before Coding

**Don't assume. Don't hide confusion. Surface tradeoffs.**

Before implementing:
- State your assumptions explicitly. If uncertain, ask.
- If multiple interpretations exist, present them - don't pick silently.
- If a simpler approach exists, say so. Push back when warranted.
- If something is unclear, stop. Name what's confusing. Ask.

## 2. Simplicity First

**Minimum code that solves the problem. Nothing speculative.**

- No features beyond what was asked.
- No abstractions for single-use code.
- No "flexibility" or "configurability" that wasn't requested.
- No error handling for impossible scenarios.
- If you write 200 lines and it could be 50, rewrite it.

Ask yourself: "Would a senior engineer say this is overcomplicated?" If yes, simplify.

## 3. Surgical Changes

**Touch only what you must. Clean up only your own mess.**

When editing existing code:
- Don't "improve" adjacent code, comments, or formatting.
- Don't refactor things that aren't broken.
- Match existing style, even if you'd do it differently.
- If you notice unrelated dead code, mention it - don't delete it.

When your changes create orphans:
- Remove imports/variables/functions that YOUR changes made unused.
- Don't remove pre-existing dead code unless asked.

The test: Every changed line should trace directly to the user's request.

## 4. Goal-Driven Execution

**Define success criteria. Loop until verified.**

Transform tasks into verifiable goals:
- "Add validation" → "Write tests for invalid inputs, then make them pass"
- "Fix the bug" → "Write a test that reproduces it, then make it pass"
- "Refactor X" → "Ensure tests pass before and after"

For multi-step tasks, state a brief plan:

1. [Step] → verify: [check]
2. [Step] → verify: [check]
3. [Step] → verify: [check]

Strong success criteria let you loop independently. Weak criteria ("make it work") require constant clarification.

---

**These guidelines are working if:** fewer unnecessary changes in diffs, fewer rewrites due to overcomplication, and clarifying questions come before implementation rather than after mistakes.

## 9. 交付前自检

- 对照维护者的原始请求和后续确认，逐项核对交付物、范围和格式。
- 提交前检查差异，只格式化本次改动范围。注释保留移植出处、边界条件和这样处理的原因，删去复述代码的句子。
- 复查嵌套过深或过长的函数。若难以看清执行顺序、回退和取消条件，优先提前返回或按职责拆分。以可读性为准，不设固定行数或层数，保留热路径的性能和内存复用。
- 按 §6 执行适用的项目验证，说明实际跑了哪些检查、结果如何。
- 说明未完成项、未通过的检查和具体阻塞。涉及画面或手感验收时，按 §6 请维护者过目，并标明验收状态。
