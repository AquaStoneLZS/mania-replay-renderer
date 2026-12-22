# §8 wgpu 的 WebGPU 静默黑屏：四层问题叠加，每一层都不报错

**机制**：wgpu 的 WebGPU 后端把着色器和管线的校验推迟成浏览器的异步事件，而且必须显式挂上 `device.on_uncaptured_error`（wgpu 30.x 在部分运行时上这个通道还是死的，见 wgpu #10270）。四个各自独立的问题全部静默：
① 表面没有 `configure` 就 present——黑屏，但渲染循环照跑；
② `write_texture` 的 `bytes_per_row` 不是 256 字节对齐——整次上传被丢弃，纹理全是 0；
③ WGSL 的 `if` 是语句不是表达式——`let c = if ...` 直接解析失败，管线 Invalid；
④ 删了 uniform 之后，着色器的 `@group(1)` 和只有一个组的布局不匹配——管线 Invalid。
**触发**：WebView 里的 wgpu 预览黑屏；300 fps 的循环照跑，和"画错了"没法区分。
**现状**：`on_uncaptured_error` 接到 console；所有可能失败的步骤都返回 `Result`，JS 侧失败就自动回退 CPU 并提示；WGSL 单源在原生的验证测试里带行号急切报错（`src-tauri/tests/gpu_pipeline_validation.rs`）；release 构建启用 tauri 的 `devtools`（右键可以检查元素）。
**排查**：第一步永远是挂 error handler、开 devtools；把渲染档位二分（从最简到逐层加）是定位"哪一层"最快的办法。
