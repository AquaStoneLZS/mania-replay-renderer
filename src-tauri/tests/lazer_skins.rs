//! lazer skin list against the user's local lazer data (decision D14).
//! Skipped when lazer has no data folder.

use osr_reply_loader::lazer::{install, realm::Realm, skin::info as skins};

fn open() -> Option<(Realm, std::path::PathBuf)> {
    let Some(dir) = install::data_dir() else {
        eprintln!("lazer has no data folder: skipped");
        return None;
    };
    Some((Realm::open(&dir.join("client.realm")).unwrap(), dir))
}

/// The list starts with the five protected built-ins in dropdown order,
/// then live user skins whose every file is in the file store.
#[test]
fn usable_skins_follow_the_dropdown_order() {
    let Some((realm, dir)) = open() else { return };
    let list = skins::usable(&realm, &dir).unwrap();
    let ids: Vec<&str> = list.iter().take(5).map(|s| s.id.as_str()).collect();
    assert_eq!(ids, [skins::ARGON, skins::ARGON_PRO, skins::TRIANGLES, skins::CLASSIC, skins::RETRO]);
    for skin in &list[..5] {
        assert!(skin.protected, "{}", skin.display());
        let builtin = skins::LazerSkin::builtin(&skin.id).unwrap();
        assert_eq!(skin.kind, builtin.kind, "{}", skin.display());
    }
    for skin in &list[5..] {
        assert!(!skin.protected);
        for (name, path) in &skin.files {
            assert!(path.is_file(), "{}: {name} not in the file store", skin.display());
        }
    }
    for skin in &list {
        eprintln!("{:?} {} ({} files)", skin.kind, skin.display(), skin.files.len());
    }
}

/// The configured skin resolves to a listed skin or a built-in fallback.
#[test]
fn current_skin_resolves() {
    let Some((realm, dir)) = open() else { return };
    let current = skins::current(&realm, &dir).unwrap();
    let configured = skins::configured_id(&dir);
    eprintln!("configured {configured} → {:?} {}", current.kind, current.display());
    if current.id != configured {
        assert!([skins::TRIANGLES, skins::CLASSIC, skins::RETRO].contains(&current.id.as_str()));
    }
}
