# testdata/ — 测试素材区

真实回放、谱面、皮肤副本等**用户数据**一律放这里——**不入库**（.gitignore 只放行本 README）。

建议结构（使用者自建）：

```
testdata/
├── replay/    ← .osr 回放（对账测试集：SS / DT / LN / 多 OD，来自 WLlk2）
├── songs/     ← 谱面 .osu 及其歌曲（与回放对应）
├── skins/     ← 待实测的皮肤副本（尤其是"最怪的"那几张）
└── fixtures/  ← 不公开的测试夹具：`tests/judge.rs` 的 Aleph-0 与 Gems 对账样本（缺失时这两条测试跳过）
```

纪律：这些素材是用户私有数据，严禁提交进 git、严禁外传；对账结论写进 `docs/dev/` 或 `CHANGELOG.md`，引用素材用文件名不用绝对路径。
