# §24 皮肤取图：按相对路径精确找，`[Mania]` 自定义路径找不到就回退默认名

- **机制**：stable 取图 = 皮肤根目录 + 相对路径 + 扩展名，判断文件在不在（不分大小写），不会到别的子目录按文件名搜。`[Mania]` 段的图片键（StageLeft/Right/Bottom/Hint/Light、LightingN/L、Hit*、NoteImage*、KeyImage*）写的路径加载失败时，改用该元素的默认名（如 `mania-stage-left`）再走常规查找，动画帧照常枚举（stable 实机取证）。
- **触发**：取图若带"按文件名兜底"（会命中备份目录或其它键数专用目录里的同名文件）又缺"自定义路径→默认名"这一层，就会画错/画丢。某投皮的 4K 段写 `StageLeft: mania/stage/70/stageleft`（文件不存在），stable 显示根目录的 `mania-stage-left@2x.png`（左右两侧大幅装饰），渲染器却什么都不画；`mania-stage-bottom` 又误中了 7K 段专用的 `mania/arrows7k/` 同名文件。
- **影响面**：实测 20 套皮肤里，命中错位的都是备份目录或其它键数专用目录里的同名文件，例如 `FKa/`、`mania/stage/4 key/`、`aro/hit/` 下的光效帧被拼进根目录动画。该投皮的 4K 判定图改用 `mania/` 下的 1x 图，即 skin.ini 写的那张。
- **教训**：取图规则以 stable 为准，"子目录随便放"是推断不是行为；改取图规则后用 `skin-check` 跑全部皮肤语料，前后逐项对比，每处差异都要能用 stable 规则解释。
