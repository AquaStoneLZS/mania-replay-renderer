//! osu!.db parsing acceptance: the synthetic mini.db (2 entries, one
//! mania) exercises the full field walk including the protobuf-style
//! star-rating pairs and the tail int+byte that the wiki marks
//! uncertainly. Field order was additionally verified against a real
//! 20260924 database (18 355 entries) during development.

use osr_reply_loader::osu_db;

const MINI_DB: &str = "tests/fixtures/osudb/mini.db";

#[test]
fn parses_entries_and_maps_md5_to_osu_path() {
    let bytes = std::fs::read(MINI_DB).unwrap();
    let entries = osu_db::read(&bytes).unwrap();

    assert_eq!(entries.len(), 2);

    let mania = osu_db::find(&entries, "A02D276E21FD3C32C9DDD586EC6BA2C6")
        .expect("mania entry found (case-insensitive md5)");
    assert_eq!(mania.mode, 3);
    assert_eq!(mania.filename, "map [1.1x].osu");
    assert_eq!(mania.folder_name, "Folder A");

    // Non-mania entries are kept too (mode filtering happens at lookup).
    let std = osu_db::find(&entries, "ffffffffffffffffffffffffffffffff").unwrap();
    assert_eq!(std.mode, 0);
    assert_eq!(std.folder_name, "", " Songs-root map has no folder");
    assert_eq!(std.filename, "other [Insane].osu");

    assert!(osu_db::find(&entries, "00000000000000000000000000000000").is_none());
}
