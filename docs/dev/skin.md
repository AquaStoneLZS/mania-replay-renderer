# 皮肤

> 给开发者和 AI 编码助手看：stable 渲染模式下皮肤怎么加载、怎么取图、缺元素时怎么回退。皮肤页的界面行为见 [frontend.md](frontend.md) §8；lazer 渲染模式的皮肤链是另一套规则，见 [lazer-mode.md](lazer-mode.md) §3。

## 1. 加载

一个皮肤目录加载成一份 `LoadedSkin`：该键数的 `[Mania]` 布局、每个元素的图片路径、一份缺失报告。

- 没有 `skin.ini`，或没有该键数的 `[Mania]` 段：用默认布局，元素全部按默认名解析——和 stable 回退到默认皮肤一致。
- 原生端按目录读文件；预览端按前端喂进来的字节表读。两边的元素解析是同一段代码（`skin::load_with`）。

## 2. 取图规则

查找顺序移植自 YAVSRG prelude（`TextureSearchResult.fs`、`OsuSkinFileSystem.fs`）：

- **路径精确匹配**：按"皮肤根目录 + 相对路径"取图，不进别的子目录按文件名搜。4K 段里的 `mania-stage-bottom` 不会命中 7K 专用目录 `mania/arrows7k/` 下的同名文件。路径不分大小写。
- **文件名**：先试 `名字@2x.png`，再 `名字.png`，再 `名字.jpg`，最后是 TIFF。
- **回退名**：先找请求的名字，找不到再找它的默认名。

## 3. 布局

`skin.ini` 里每个键数一段 `[Mania]`，解析成舞台几何和每一列的元素名（移植自 prelude `Parser.fs`）。

- 每列的键位图写 `KeyImage{i}`，音符写 `NoteImage{i}`、长条身 `NoteImage{i}L`、长条头 `NoteImage{i}H`、长条尾 `NoteImage{i}T`，`{i}` 是从 0 起的列号。
- 没写的列按默认名，默认名跟随 osu! 默认皮肤的按键色分组：4K 是 1-2-2-1，7K 是 1-2-1-S-1-2-1。
- `[Mania]` 段按键数重复出现，靠段内的 `Keys` 区分；行尾的 `//` 注释会被剥掉。解析在 `ini_reader.rs`，不要手写。

## 4. 动画帧

- 文件名带 `-N` 的是帧序列，按 0 到 n 排列。有帧序列的元素优先于同名的静态图。
- 每个元素的动画时长在加载皮肤时算一次。选帧逻辑只有一处——`skin/anim.rs` 的 `frame_index`，CPU 渲染器和 GPU 绘制列表都调它，两条管线不会各算各的。

## 5. 皮肤栈

可同时启用多个皮肤，从上往下逐层查找：

- 逐元素从上往下找，元素整体（含动画帧）取自同一层。
- `[Mania]` 布局整段取自第一个含该键数段的皮肤。
- 内置默认皮肤固定在最底层。
- 结算页的 `x` 按最上层皮肤的 `ScorePrefix` 逐层找同名字形，缺失时省略。
- 结算页用新版还是旧版布局，看最上层皮肤的 `Version`：大于 1.0 用新版；没有 `skin.ini` 按最新版，有 `skin.ini` 但没写 `Version` 按 1.0（stable 实机行为）。
- 结算页和选曲页的返回键是同一个 `menu-back`（含动画帧），按原尺寸贴屏幕左下角；`pause-back` 只属于暂停菜单，不在这里用（stable 实机行为）。

## 6. 三层回退（D8）

| 层 | 做什么 | 在哪 |
|---|---|---|
| 1 元素级回退链 | 缺图时按上面的规则逐元素退到默认名 | `skin/elements.rs` 的查找顺序 |
| 2 渲染兜底 | 皮肤里没有、或解码失败的元素，画成纯色块 | 渲染器 |
| 3 缺失提示 | 非阻塞地告诉玩家所选皮肤缺哪些元素 | 加载时的缺失报告 |

所以任何键数都能渲染出来。

## 7. 内置默认皮肤

绿色主题，编在程序里，是每个皮肤栈的最底层。全部图片由 `tools/default-skin/generate.py` 从零绘制（脚本同时生成 `builtin_files.rs`），覆盖全部已注册元素。

## 8. 分批加载

元素按用途分三批加载，判据是元素种类：

| 批 | 内容 | 什么时候 |
|---|---|---|
| 0 | 游玩 | 构造会话时 |
| 1 | 结算 | 后台，排在选曲批之后 |
| 2 | 选曲（含与结算页共用的 `menu-back`） | 后台，最先加载 |

后台批没完成时进入对应段，前端会盖一层「正在缓冲…」（[frontend.md](frontend.md) §11）。

切换回放时，新会话建好后才替换旧会话，加载失败仍能继续看原来的回放。为避免两个会话同时占用多份大图，预览按文件内容缓存解码后的像素，CPU 绘制和 GPU 上传共用这份只读数据。不同元素和动画帧仍有各自的纹理槽。需要单独改色或旋转时才生成独立的像素数据。

## 9. 只从 stable 安装读的元素

- **判定条箭头**：只从玩家本机 stable 安装的内建资源读，不从用户皮肤读（stable 实机行为）。
- **mod 图标** `selection-mod-<枚举名小写>`：可选元素。缺图不计入缺失报告，画面上以缩写徽章代替。

## 10. 相关坑位

- [§4 投皮 LN body](pitfalls/04-troll-skin-ln-body.md)：`NoteBodyStyle` 默认平铺非拉伸，尾巴视觉画在超长 body 图顶部。
- [§5 LN tail 竖直翻转与黑边](pitfalls/05-tail-flip-and-black-margin.md)。
- [§11 skin.ini 行尾注释](pitfalls/11-skin-ini-trailing-comments.md)：`//` 注释未剥会让逗号列表逐项归零。
- [§12 HitPosition 钳位](pitfalls/12-hitposition-clamp.md)：stable 钳在 240–480。
- [§16 皮肤 X 值的屏幕空间](pitfalls/16-skin-x-screen-space.md)。
- [§22 投皮把选曲整页装饰画进大图](pitfalls/22-packed-skin-page-art.md)。
- [§24 皮肤取图按相对路径精确找](pitfalls/24-skin-lookup-exact-path.md)。
- [§25 皮肤栈重载丢可选元素](pitfalls/25-stack-reload-drops-optional.md)。

---

[返回文档索引](../README.md)
