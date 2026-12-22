# 第三方声明（Third-party notices）

本项目自身按 [MIT 许可](LICENSE) 发布。部分代码移植或改写自下列项目，按其许可保留版权声明。各处移植在源码注释里注明了来源文件。

## 移植来源（MIT）

| 项目 | 版权声明 | 用到的部分 |
|---|---|---|
| [YAVSRG/YAVSRG](https://github.com/YAVSRG/YAVSRG) 的 `prelude/` | Copyright (c) 2024 percyqaz | stable mania 判定窗口与打分引擎、.osr 解析；测试夹具里的两份回放和对应谱面（`src-tauri/tests/fixtures/`） |
| [Wieku/rplpa](https://github.com/Wieku/rplpa) | Copyright (c) 2018 Mempler | .osr 二进制格式解析 |
| [Sisurtic/osu-skin-configurator](https://github.com/Sisurtic/osu-skin-configurator) | MIT © Citrusis | Tauri 应用骨架、CSS 设计系统、skin.ini 解析等 |
| [ppy/osu](https://github.com/ppy/osu) | Copyright (c) 2025 ppy Pty Ltd \<contact@ppy.sh\> | lazer 渲染模式的皮肤、HUD、选曲、加载与结算等逻辑 |
| [ppy/osu-framework](https://github.com/ppy/osu-framework) | Copyright (c) 2024 ppy Pty Ltd \<contact@ppy.sh\> | 缓动曲线、遮罩、模糊、位图字体等绘制原语 |
| [dotnet/runtime](https://github.com/dotnet/runtime) | Copyright (c) .NET Foundation and Contributors | 带种子的随机数发生器（还原 Random 回放的列顺序） |

上述项目共用以下许可文本：

```
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## 随程序分发的其它内容

- **Inter 字体**（[rsms/inter](https://github.com/rsms/inter)）：嵌在程序界面里，按 SIL Open Font License 1.1 分发，版权声明与许可全文见本文末尾。
- **FFmpeg**：发布包附带自编的 Windows x64 精简版，按 LGPL-3.0-or-later 分发，作为独立进程调用。许可见发布包的 `tools/ffmpeg/LICENSE.txt`，对应源码与构建说明见 `tools/ffmpeg/SOURCE.txt`（仓库里为 [docs/reference/ffmpeg-source.txt](docs/reference/ffmpeg-source.txt)），构建脚本为同目录的 `build.sh`。
- **Rust 依赖**：编译进程序（含内嵌的 WASM 预览）的 crate 版本固定在 `src-tauri/Cargo.lock`，用途见 [docs/reference/sources.md](docs/reference/sources.md)。发布包里的 `THIRD_PARTY_LICENSES.txt` 逐个列出这些 crate 的许可表达式，并附上它们的许可与声明原文（由 `tools/gen-licenses.ps1` 生成）。其中 symphonia 系列按 MPL-2.0 分发、未经修改，源码见清单里各 crate 的 crates.io 地址。

## 不随本项目分发的内容

lazer 渲染模式用到的贴图、音效和字体（[ppy/osu-resources](https://github.com/ppy/osu-resources)，CC-BY-NC 4.0）只在运行时从用户本机安装的 osu!lazer 读取，不包含在本仓库或发布包里。

osu! 是 ppy Pty Ltd 的商标。本项目是非官方工具，与 ppy 无关。

## Inter 字体许可全文

```
Copyright (c) 2016 The Inter Project Authors (https://github.com/rsms/inter)

This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
http://scripts.sil.org/OFL

-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION AND CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```
