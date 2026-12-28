use super::*;
use crate::shell::import::{
    import_skin_pack, inspect_skin_packs, install_skin_packs, publish_skins,
};
use std::{
    io::Write,
    sync::atomic::{AtomicU64, Ordering},
};

fn isolated(test: impl FnOnce(&Path)) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let temp = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("temp");
    fs::create_dir_all(&temp).unwrap();
    let dir = temp.join(format!("owned-skin-test-{}-{n}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let root = dir.join("skins");
    fs::create_dir(&root).unwrap();
    test(&root);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    for &(name, bytes) in entries {
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn skin(asset: &[u8]) -> Vec<u8> {
    zip(&[
        (
            "wrap/skin.ini",
            b"\xef\xbb\xbf[General]\nName = Letters // note\n",
        ),
        ("wrap/notes/mania-key1.png", asset),
    ])
}

#[test]
fn accepts_asset_only_skins_and_rejects_unsafe_folders() {
    isolated(|root| {
        for bad in ["../x", r"C:\x", "a:b", "NUL.bin", "com1", ".", ""] {
            assert!(folder_name(bad).is_none());
        }
        let base = root.parent().unwrap();
        let paths = [
            base.join("image.osk"),
            base.join("audio.osk"),
            base.join("safe.osk"),
        ];
        fs::write(&paths[0], zip(&[("mania-key1.png", b"note")])).unwrap();
        fs::write(&paths[1], zip(&[("applause.wav", b"sound")])).unwrap();
        fs::write(
            &paths[2],
            zip(&[("skin.ini", b"[General]\nName:../other\n")]),
        )
        .unwrap();
        let expected = inspect_skin_packs(&paths).unwrap();
        assert_eq!(expected, ["image", "audio", "safe"]);
        assert_eq!(
            install_skin_packs(&paths, root, true, &expected).unwrap(),
            expected
        );
        for file in paths {
            fs::remove_file(file).unwrap();
        }
    });
}

#[test]
fn rejects_empty_chart_and_broken_collection_without_partial_install() {
    isolated(|root| {
        let paths = [root.parent().unwrap().join("test.osk")];
        for invalid in [
            zip(&[]),
            zip(&[("readme.txt", b"text")]),
            zip(&[("map.osu", b"[General]"), ("bg.png", b"photo")]),
            zip(&[("maps.osz", b"pack")]),
            zip(&[("one.osk", &skin(b"a")), ("broken.osk", b"corrupt")]),
        ] {
            fs::write(&paths[0], invalid).unwrap();
            assert!(inspect_skin_packs(&paths).is_err());
            assert!(install_skin_packs(&paths, root, true, &["test".into()]).is_err());
            assert!(fs::read_dir(root).unwrap().next().is_none());
        }
        fs::remove_file(&paths[0]).unwrap();
    });
}

#[test]
fn collection_shares_budget() {
    let first = skin(b"one");
    let bundle = zip(&[("one.osk", &first)]);
    let mut budget = first.len() as u64;
    let err = read_pack(
        io::Cursor::new(bundle),
        None,
        "bundle",
        0,
        &mut Vec::new(),
        &mut budget,
    )
    .unwrap_err();
    assert_eq!(err, "package too large");
    assert_eq!(budget, 0);
}

#[test]
fn rollback_only_moves_newly_published_directories() {
    isolated(|root| {
        let installed = import_skin_pack(&skin(b"one"), root, "test").unwrap();
        let stage = root.parent().unwrap().join("stage");
        fs::create_dir(&stage).unwrap();
        let mut staged = Vec::new();
        let mut budget = MAX_TOTAL_BYTES;
        for data in [b"one", b"two"] {
            read_pack(
                io::Cursor::new(skin(data)),
                Some(&stage),
                "test",
                0,
                &mut staged,
                &mut budget,
            )
            .unwrap();
        }
        staged.push(StagedSkin {
            source: stage.join("missing"),
            name: "last".into(),
            has_ini: false,
        });
        assert!(publish_skins(root, &staged, true).is_err());
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
        assert_eq!(
            fs::read(installed.dest.join("notes/mania-key1.png")).unwrap(),
            b"one"
        );
        assert_eq!(
            fs::read(staged[1].source.join("notes/mania-key1.png")).unwrap(),
            b"two"
        );
        fs::remove_dir_all(stage).unwrap();
    });
}

#[test]
fn inspection_and_batch_publish_preserve_nested_order_for_both_targets() {
    isolated(|root| {
        let base = root.parent().unwrap();
        let paths = [base.join("Z.osk"), base.join("A.zip")];
        fs::write(&paths[0], skin(b"one")).unwrap();
        let nested = zip(&[("applause.wav", b"sample")]);
        fs::write(
            &paths[1],
            zip(&[
                ("sub/Music.OSK", &nested),
                ("second.osk", &skin(b"two")),
                ("skin.ini", b"[General]\nName: Outer"),
            ]),
        )
        .unwrap();
        let expected = inspect_skin_packs(&paths).unwrap();
        assert_eq!(expected, ["Letters", "Outer", "Music", "Letters"]);
        assert_eq!(fs::read_dir(base).unwrap().count(), 3);
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
        let installed = install_skin_packs(&paths, root, true, &expected).unwrap();
        assert_eq!(installed, ["Letters", "Outer", "Music", "Letters (1)"]);
        assert_eq!(
            fs::read(root.join("Letters/notes/mania-key1.png")).unwrap(),
            b"one"
        );
        assert_eq!(
            fs::read(root.join("Letters (1)/notes/mania-key1.png")).unwrap(),
            b"two"
        );
        assert_eq!(
            install_skin_packs(&paths, root, true, &expected).unwrap(),
            installed
        );
        fs::rename(root.join("Letters"), root.join("Renamed")).unwrap();
        assert_eq!(
            install_skin_packs(&paths[1..], root, true, &expected[1..]).unwrap(),
            installed[1..]
        );
        fs::write(root.join("osu!.db"), b"client").unwrap();
        let stable = root.join("Skins");
        assert!(install_skin_packs(&paths, &stable, true, &expected).is_err());
        assert_eq!(
            install_skin_packs(&paths, &stable, false, &expected).unwrap(),
            installed
        );
        assert_eq!(
            install_skin_packs(&paths, &stable, false, &expected).unwrap(),
            installed
        );
        for file in paths {
            fs::remove_file(file).unwrap();
        }
    });
}

#[test]
fn selection_changes_or_invalid_later_packages_cancel_entire_batch() {
    isolated(|root| {
        let base = root.parent().unwrap();
        let paths = [base.join("first.osk"), base.join("second.osk")];
        fs::write(&paths[0], skin(b"one")).unwrap();
        fs::write(&paths[1], skin(b"two")).unwrap();
        let expected = inspect_skin_packs(&paths).unwrap();
        assert_eq!(
            install_skin_packs(&paths, root, true, &expected[..1]).unwrap_err(),
            "skin selection changed"
        );
        fs::write(&paths[1], zip(&[("skin.ini", b"[General]\nName:New")])).unwrap();
        assert_eq!(
            install_skin_packs(&paths, root, true, &expected).unwrap_err(),
            "skin selection changed"
        );
        fs::write(&paths[1], b"broken").unwrap();
        assert!(inspect_skin_packs(&paths).is_err());
        assert!(install_skin_packs(&paths, root, true, &expected).is_err());
        assert!(fs::read_dir(root).unwrap().next().is_none());
        for file in paths {
            fs::remove_file(file).unwrap();
        }
    });
}
