# 离线转换 tosu v2 面板

把兼容的本地网页转换为独立的皮肤层。stable 4K 的 GPU 预览与 MP4 导出使用回放时间、按键和现有判定。播放、拖动和加速导出时都无需打开游戏、tosu 或浏览器。

## 试用示例

在 Windows 上准备 Node.js 20 或更高版本和 Microsoft Edge。只需在转换时安装这两个 npm 包。以下命令从仓库根目录运行，输出目录必须尚不存在。

```powershell
npm install --prefix tools/tosu --no-save --package-lock=false playwright-core@1.62.1 pngjs@7.0.0
node tools/tosu/pack.cjs tools/tosu/demo tools/tosu/demo.json ./tosu-demo
```

1. 将 `tosu-demo` 中的 `skin.ini`、`tosu-hud.json` 和 `tosu-hud.png` 放在同一个 ZIP 包的根目录，在「设置 → 资源库」导入并保存到渲染器皮肤库。已安装 osu!stable 时，也可以直接把整个 `tosu-demo` 目录放入游戏的 `Skins`。
2. 重新打开渲染器，在「设置 → 皮肤」里把面板放在已启用列表第一位，原皮肤放在下一位。用 stable 画面打开一份 4K 回放，切到 GPU 预览。
3. 拖动进度条，查看右侧按键和判定计数。导出沿用同一配置。把面板移出已启用列表即可关闭，原皮肤文件保持不变。

示例的页面、样式和图形都在 [demo/index.html](demo/index.html)。可以先用 [demo.json](demo.json) 核对转换流程，再适配自己的页面。

## 适配本地网页

只转换自己信任、获准使用的页面。转换时会在独立的 Edge 会话中执行本地 `index.html` 的 JavaScript。页面应自带字体、图片和脚本，所有资源都放在指定目录内。工具从该目录响应 HTTP 请求，拦截 WebSocket 并发送模拟数据，禁用 Service Worker。请勿把生成的皮肤、个人素材或回放提交到仓库。

工具以 1920 × 1080 的透明视口采样。页面通过 `ws://127.0.0.1:24050/websocket/v2` 接收精简的游玩数据。以下配置均可按需省略，至少保留一个数字或按键区域。

| 配置 | 网页约定 |
| --- | --- |
| `accuracy` | 单个 CSS 选择器，指向居中的 `play.accuracy` 数字，格式为两位小数。百分号应放在数字元素之外。 |
| `counts` | 将 `play.hits` 的 `geki`、`300`、`katu`、`100`、`50`、`0` 分别映射到 MAX、300、200、100、50、MISS 的右对齐数字元素。 |
| `keyRect` | 按键图案的左上角与尺寸 `[x, y, 宽, 高]`，须容纳全部按键组合且与数字分离。工具依次采样空闲至四键全按，要求 16 张图互不相同。 |
| `hideCombo`、`hideLeaderboard` | 设为 `true` 可分别隐藏游玩段的中央连击数及排行榜。计分、最大连击和结算不变。 |
| `meter` | 替代原打击偏移条。用 `centre`、`size`、`pixelsPerMs` 设置中心、标记尺寸和缩放。五个递增的 `windows`（毫秒）及六组 RGB `colours` 只决定颜色。早按靠左，晚按靠右，标记停留 750 ms 后淡出 250 ms。 |

数字元素应使用纯文本或每个字符一个带 `alt` 的图片。保持对齐位置稳定，关闭数字过渡和按键区域的连续动画。静态标签、遮罩及偏移条底图会一起保留。更换素材或布局后，重新转换到新目录即可。

按键采样使用 `/websocket/v2/precise` 的 **扩展字段** `clock.maniaReplayMask`，从最低位开始依次对应从左到右的四个键。普通 tosu 面板可能没有处理该字段，可以参考示例给本地页面副本补上处理逻辑，或省略 `keyRect` 仅转换数字。

## 支持范围

- 只支持上述字段和固定布局。其他画幅按比例居中缩放。lazer 画面和 CPU 预览不绘制该面板。
- 转换器采样页面，渲染器只读取 `tosu-hud.json`（版本 1，最多 32 KiB）和 `tosu-hud.png`（每边最多 4096 像素，最多 16 MiB）。请把生成目录与常用皮肤分开，保持文件名和目录结构不变。
- 依赖完整服务器状态、在线 PP、外部谱面分析或任意网页动画的部分需要单独适配。转换后的图层不会执行网页脚本或接收实时数据。
