# §25 皮肤栈按字节表二次解析时，会丢掉可选元素

只保留命中文件后，文件表无法完整表达每个元素的选择。按这份表再次查找有两种风险。

- **漏掉上层独有的可选图。** Mod 图标、`scoreentry` 字形和排行榜爆炸光不进缺失表。如果只看最底层的命中与缺失，可能漏掉上层的 MR 图标和全透明的 `scoreentry-x`。直接解析原始文件表时，候选清单要追加上层命中的元素，并保留底层原有顺序。见 `skin_stack.rs` 的 `optional_elements_survive_a_byte_map_without_the_bottom_copy`。
- **把被拒绝的动画重新当成静态图。** 本机默认层的 `mania-hit300g-0` 完好，第 1 帧损坏。游玩应整组回退，结算标签仍能单独选中第 0 帧。若根据传来的文件重新选图，游玩只看到第 0 帧，便会将它当成单帧静态图。预览在结算图传完前还可能完全看不到游玩判定。见 `commands/preview.rs` 的 `shared_result_frame_preserves_gameplay_animation_selection`。

预览和导出都从原生端接收[选图清单](../skin.md#8-分批加载)。会话沿用每个元素的路径、来源和动画顺序，延迟上传只补齐对应纹理槽的像素。
