# 画面渲染（stable 模式）

> 给开发者和 AI 编码助手看：stable 渲染模式下画面怎么画——渲染层、坐标与舞台、滚动、卷速还原、SV、背景。lazer 渲染模式见 [lazer-mode.md](lazer-mode.md)，皮肤见 [skin.md](skin.md)，HUD 上的数字见 [judging.md](judging.md)。

## 1. 一条渲染代码（D3、D11）

预览 = 渲染第 N 帧，导出 = 渲染全部帧，两者共用同一条渲染代码。"预览即所得"是本项目的核心卖点，不允许出现"预览画法"和"导出画法"两套实现。

- **GPU 管线**（`gpu/`）：预览与导出共用。绘制列表把皮肤贴图拼成精灵几何，同一套 wgpu 管线把它画到 WebView 的画布（WebGPU 优先，WebGL2 兜底）或原生的离屏表面。着色器只有一份 WGSL，wasm 管线和原生验证测试都编译它。
- **CPU 渲染器**（`render/`）：tiny-skia 的单帧渲染器，输入是加载好的皮肤、谱面数据和这一帧的状态（时间、卷速、按下的键、判定器给出的命中与按住集合）。它是预览的兜底，也是 GPU 管线的对照参照。
- 选曲和结算两个场景只有 GPU 绘制；CPU 管线停在游玩画面并提示一次（[frontend.md](frontend.md) §12）。

### CPU 预览如何读帧

[StageRenderer::render_into](../../src-tauri/src/render/mod.rs) 每帧先把缓存的静态底图复制到复用的画布，再叠画动态内容。画布由渲染器持有，整帧不透明。[WASM 接口](../../src-tauri/src/wasm.rs) 直接提供画布的 RGBA8 像素，无帧头，也无需把画面另存到输出缓冲。

每次 `framePrepare` 完成后，[前端](../../src/js/core/cpu-frame.js) 先取 `framePtr()`、`frameLen()`、`frameWidth()` 和 `frameHeight()`，最后再读 `memory.buffer`。检查地址范围和字节数（宽 × 高 × 4）后，用这块内存创建像素视图并同步调用 `putImageData`。WASM 内存增长会使旧视图失效，下一帧也会改写画布，因此不能跨帧或跨会话保留视图。

## 2. 坐标与舞台

- osu! 的游玩区是一个 640 × 480 的坐标空间，`skin.ini` 里的值都住在这里；画的时候按 `画布高 ÷ 480` 放大。
- 舞台的横向位置有两种：跟随皮肤的 `ColumnStart`（界面默认），或居中后手动平移。平移范围是 ±240 osu 单位。
- 画幅固定 16:9：预览自适应窗口大小，导出固定分辨率。
- 绘制列表永远建在虚拟的 1920 × 1080 像素空间里。高于 1080p 的导出只把离屏目标放大（render scale = 输出高 ÷ 1080），凡是按像素算的东西随之按目标尺寸走：贴图的 mip 级别与各向异性采样数、CPU 静态层、场景文字与程序绘制的图标、缩略图与头像、lazer 的模糊缓冲与 1 像素抗锯齿宽度。文字沿用 1080p 的排版（字面、笔位、盒子、投影偏移）再整体放大，所以版面与预览一致。
- 皮肤的 X 值住在 stable 的屏幕空间里，换算见[坑位 §16](pitfalls/16-skin-x-screen-space.md)。

## 3. 滚动

stable mania 的滚动按**时间**算，和 `HitPosition` 无关：一个音符走完整个 480 单位的游玩区需要 `13720 ÷ 卷速设置` 毫秒（stable 实机录像反推）。`HitPosition` 只决定音符在哪里被判定，也就是这段路程有多少露在屏幕上，不决定下落快慢。

- 每毫秒走 `480 × 卷速 ÷ 13720` osu 单位。
- 换算到谱面时钟再除以倍率：DT 下谱面时间走得更快，画面上音符的速度不变。

## 4. 卷速还原（D5）

stable 在每一帧 mania 回放的 y 字段里嵌着一个卷速标记（游玩期间是常数）。玩家的 1–40 卷速设置由此还原：

```
卷速 = 标记 × BPM × 倍率 ÷ 100
```

- 标记 = 游玩帧里出现最多的非零 y 值。
- BPM 取第一条红线的 BPM。多 BPM 的谱可能对不上，这是已知的局限。
- 公式的思路来自 mania-hub（无 license，只用了思路）。实现在 `render/scroll.rs`。

## 5. 倍率与时间轴（D5）

- HT / DT 下判定窗不随 rate 变，只看 OD。
- 时间轴 ÷ rate。
- 音乐变速不变调；hitsound 在缩放后的时刻以原速触发。
- 选曲页左上角的信息栏显示带上回放 mod 之后的数值（stable 实机行为）：

| mod | 长度 / BPM 行 | OD / HP | 星级 |
|---|---|---|---|
| DT / NC | 长度 ÷1.5、BPM ×1.5，整行粉色 | 数值不变，后面加 ▴ | osu!.db 里的 DT 星级 |
| HT | 长度 ÷0.75、BPM ×0.75，整行浅蓝 | 数值不变，后面加 ▾ | osu!.db 里的 HT 星级 |
| HR | 不变 | ×1.4、封顶 10，整行粉色 | 不变 |
| EZ | 不变 | ×0.5，整行浅蓝 | 不变 |

  星级截断到两位小数。右侧难度行的星星和组内排序用同一个星级。lazer 的自定义倍速按实际倍率算长度和 BPM，但 osu!.db 里没有对应的星级，显示「—」。

- 选曲页的难度行画 10 颗暗的底星，再按星级点亮；亮星取该行的文字色，逐颗略微变大，最后一颗按小数部分缩小（stable 实机行为）。

## 6. SV 与分段滚动（D13）

分段"时间 → 距离"表贯穿全部 y 计算：

- 每条红线开新段，且绿线乘数重置。
- 段速 ∝ 设置 × 红线 BPM × 绿线乘数。
- 首条红线之前的绿线段是倒流的：以 `绿线乘数 × 0.3 × 基础速度` 反向滚动，音符从判定线下方浮上来往上漂。
- 负 BPM 段停顿。
- 红线 BPM 不钳，绿线乘数钳 0.01–10。
- 小节线随之实现，生成规则移植自 lazer 的 `BarLineGenerator`。

相关坑位：[§9 SV 倒流域方向误判](pitfalls/09-sv-rewind-direction-misread.md)、[§10 GPU/CPU 双实现分别验证](pitfalls/10-gpu-cpu-dual-impl-verify.md)、[§18 卷速是真实时间量](pitfalls/18-scroll-speed-real-time.md)。

## 7. 背景（D7）

- 支持谱面 `[Events]` 里的背景图；偏移值是 osu! 像素，相对屏幕中心。
- 游玩时背景默认全暗（亮度 0），可在回放面板调；lazer 模式读本机 lazer 的设置。
- 不做 storyboard 与背景视频。

## 8. 皮肤缺失时的画面

皮肤里没有、或解码失败的元素，渲染器画成纯色块，所以任何键数都能渲染。回退链的全貌见 [skin.md](skin.md) §6。

## 9. 相关坑位

[§5 LN tail 竖直翻转与黑边](pitfalls/05-tail-flip-and-black-margin.md)、[§6 池化缓冲越界](pitfalls/06-pooled-scratch-overblit.md)、[§8 wgpu 静默黑屏](pitfalls/08-wgpu-silent-black.md)、[§19 各向异性取样](pitfalls/19-gpu-anisotropic-parity.md)、[§20 WebGL 表面格式](pitfalls/20-webgl-surface-unorm.md)。

---

[返回文档索引](../README.md)
