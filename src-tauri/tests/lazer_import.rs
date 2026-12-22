//! lazer-mode import against lazer's own imports (decision D14): every
//! stable skin folder is imported here the way lazer imports stable skins;
//! where lazer's realm holds a skin of the same name, the file names and the
//! rewritten skin.ini must match lazer's stored copy byte for byte, unless
//! the skin was edited in lazer's skin editor or the folder changed after
//! lazer imported it. Skipped without both installs.

use std::{collections::BTreeSet, path::PathBuf};

use osr_reply_loader::{
    lazer::{install, realm::Realm, skin::{import, info}},
    shell::osu_path,
};

fn names(files: &[(String, PathBuf)]) -> BTreeSet<String> {
    files.iter().map(|f| f.0.to_lowercase()).collect()
}

fn ini(files: &[(String, PathBuf)]) -> Option<Vec<u8>> {
    files.iter().find(|f| f.0.eq_ignore_ascii_case("skin.ini")).map(|f| std::fs::read(&f.1).unwrap())
}

#[test]
fn stable_folders_import_like_lazer() {
    let (Some(dir), Some(osu)) = (install::data_dir(), osu_path::auto_detect()) else {
        eprintln!("needs lazer and stable: skipped");
        return;
    };
    let realm = Realm::open(&dir.join("client.realm")).unwrap();
    let installed = info::usable(&realm, &dir).unwrap();
    let store = std::env::temp_dir().join(format!("lazer-import-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&store);
    let (mut matched, mut compared, mut explained) = (0, 0, 0);
    for folder in std::fs::read_dir(osu_path::get_skins_path(&osu)).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        let imported = import::import(&name, import::folder_entries(&folder).unwrap(), &store).unwrap().skin;
        let ours = imported.to_lazer(&store);
        let Some(theirs) = installed.iter().find(|s| s.name == imported.name) else {
            eprintln!("  no lazer copy: {}", imported.name);
            continue;
        };
        compared += 1;
        let same_ini = ini(&ours.files) == ini(&theirs.files);
        if names(&ours.files) == names(&theirs.files) && same_ini && ours.creator == theirs.creator && ours.kind == theirs.kind {
            matched += 1;
            continue;
        }
        let (a, b) = (names(&ours.files), names(&theirs.files));
        // Edited in lazer's skin editor afterwards: only layout files added.
        let editor_files = same_ini && a.is_subset(&b) && b.difference(&a).all(|n| n.ends_with(".json"));
        // The stable folder changed after lazer imported it.
        let imported_at = theirs.files.iter().filter_map(|f| std::fs::metadata(&f.1).and_then(|m| m.modified()).ok()).min();
        let changed_since = imported_at.is_some_and(|t| {
            import::folder_entries(&folder).unwrap().iter().any(|(rel, _)| {
                std::fs::metadata(folder.join(rel)).and_then(|m| m.modified()).is_ok_and(|m| m > t)
            })
        });
        eprintln!("  differs: {} (skin.ini {same_ini}; editor files {editor_files}; folder changed since {changed_since})", imported.name);
        assert!(editor_files || changed_since, "{}: unexplained difference", imported.name);
        explained += 1;
    }
    let _ = std::fs::remove_dir_all(&store);
    eprintln!("{matched}/{compared} stable folders import exactly like lazer's copies; {explained} edited since");
    assert_eq!(matched + explained, compared);
}
