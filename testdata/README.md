# testdata/ — 测试素材区

真实回放、谱面、皮肤副本都属于个人数据，一律放在这里，不提交进 git（`.gitignore` 只放行本文件）。

建议结构（按需自建）：

```
testdata/
├── replay/    ← .osr 回放：对账测试集（SS / DT / LN / 不同 OD）
├── songs/     ← 谱面 .osu 及其歌曲，与回放对应
├── skins/     ← 待实测的皮肤副本，尤其是元素最不规范的那些
└── fixtures/  ← 不公开的对账样本：tests/judge.rs 从这里读 Aleph-0 与 Gems 两组谱面和回放，缺失时对应测试跳过
```

对账结论写进 `docs/dev/` 或 `CHANGELOG.md`；引用素材时写文件名，不写绝对路径。
