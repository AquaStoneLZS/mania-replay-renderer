# temp/ — 临时产物区

临时脚本输出、试验草稿、一次性工具——**用完即删，不入库**（.gitignore 只放行本 README）。

`build-latest/` 保留最近一次构建的成品；`build-cache/` 是 `build-all.cmd` 的 Cargo 缓存，保留以便增量编译。测试素材去 `testdata/`，结论写进 `docs/`。
