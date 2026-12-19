# §20 WebGL2 表面首选 sRGB 会把画面再次编码

- **触发**：wgpu 会把可用的 sRGB 格式排在前面。WebGL2 用首项时按线性光再次编码，Shikanoko 同帧半亮背景区 RGB 均值约 144.54，WebGPU 和原生导出约 74.38。
- **修法**：预览表面优先选可用的 `Rgba8Unorm` 或 `Bgra8Unorm`，以便保留渲染器产出的颜色值。
- **复验**：在真实 WebView 强制走 WebGL2，用同刻导出帧核对颜色和 HUD。画布有画面也可能存在色差。
