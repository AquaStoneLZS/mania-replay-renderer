# §8 wgpu WebGPU 静默黑屏：四层叠加，每层都无报错

- **机制**：wgpu 的 WebGPU 后端把 shader/管线校验推迟为浏览器异步事件，且必须显式挂 `device.on_uncaptured_error`（wgpu 30.x 在部分 runtime 上该通道还是死的，wgpu #10270）——四个独立 bug 叠加，全部静默：① surface 未 `configure` 就 present（黑屏、循环照跑）；② `write_texture` 的 `bytes_per_row` 非 256B 对齐 → 上传整体丢弃、纹理全 0 透明；③ WGSL 的 `if` 是**语句不是表达式**（`let c = if ...` 直接 parse fail → 管线 Invalid）；④ 删 uniform 后 shader 的 `@group(1)` 与单布局管线（group0）不匹配 → 管线 Invalid。
- **触发**：wgpu-in-WebView 预览黑屏；300fps 渲染循环照跑，与"画错了"不可区分。
- **防护（现状）**：on_uncaptured_error → console；所有 fallible 步骤返回 `Result`，JS 侧失败自动回退 CPU + 状态提示（永不静默黑屏）；WGSL 单源在 native 验证测试里带行号急切报错（`src-tauri/tests/gpu_pipeline_validation.rs`）；release 构建启用 tauri `devtools` feature（右键检查可用）。
- **教训**：GPU 管线黑屏排查第一步永远是挂 error handler + 开 devtools；渲染档位二分（bare→逐层加）是定位"哪一层"的最快路径。
