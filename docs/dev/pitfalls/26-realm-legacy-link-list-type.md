# §26 升级过的 lazer 数据库里，链接列表还是旧的类型编号

**机制**：realm-core 13 及更早把链接列表单独编成类型 13（LinkList）；14 起取消这个编号，改用 12（Link）加列表属性。旧文件升级到格式 24 时只重写列键，类型数组里的 13 原样留下（realm-core `Spec::migrate_column_keys`）。读取器的字段类型取自类型数组。
**触发**：从旧版 lazer 一路升级上来的 `client.realm`。新建的库里全是 12，在这样的机器上测试全绿也发现不了。
**现象**：`realm: class_Score.Files has type 13, not 12`。最近回放的 lazer 列表整个为空，只在 lazer 库里的谱面找不到；lazer 皮肤列表退回内置皮肤、选曲画面的谱面库为空，这两处界面上没有提示。
**现状**：`lazer/realm.rs` 的 `read_table` 只在"类型 13 且集合属性恰好是列表"时按 12 处理，13 配其它属性照旧报错。升级不改写列表内容，读法不变。
**用例**：同文件的 `link_lists_read_the_same_in_both_type_encodings`、`only_a_list_may_carry_the_legacy_link_list_type`；`local_library_reads_the_same_with_legacy_link_list_types`（`--ignored`）拿本机库的内存副本改成旧编号来对照，是模拟，不等于真正升级过的库。
