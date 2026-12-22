# §24 皮肤取图按相对路径精确找；`[Mania]` 里自定义的路径找不到就回退默认名

**机制**：stable 取图 = 皮肤根目录 + 相对路径 + 扩展名，判断文件在不在（不分大小写），不会到别的子目录按文件名搜。`[Mania]` 段的图片键（StageLeft / Right / Bottom / Hint / Light、LightingN / L、Hit*、NoteImage*、KeyImage*）写的路径加载失败时，改用该元素的默认名（如 `mania-stage-left`）再走常规查找，动画帧照常枚举（stable 实机行为）。规则本身见 [skin.md](../skin.md) §2。
**触发**：取图若带"按文件名兜底"（会命中备份目录或别的键数专用目录里的同名文件），又缺"自定义路径 → 默认名"这一层，就会画错或画丢。某投皮的 4K 段写 `StageLeft: mania/stage/70/stageleft`（文件不存在）：stable 显示的是根目录的 `mania-stage-left@2x.png`（左右两侧的大幅装饰），渲染器却什么都不画；它的 `mania-stage-bottom` 又误中了 7K 专用的 `mania/arrows7k/` 里的同名文件。
**影响面**：20 套皮肤的实测里，命中错位的都是备份目录或别的键数专用目录里的同名文件——比如 `FKa/`、`mania/stage/4 key/`、`aro/hit/` 下的光效帧被拼进了根目录的动画。那只投皮 4K 的判定图改用 `mania/` 下的 1x 图，也就是 `skin.ini` 里写的那张。
**教训**：取图规则以 stable 为准，"子目录随便放"是推断不是行为。改取图规则后用 `skin-check` 跑全部皮肤语料，前后逐项对比，每一处差异都要能用 stable 的规则解释。
