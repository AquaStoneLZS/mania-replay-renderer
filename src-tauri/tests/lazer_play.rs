//! The lazer gameplay scene against the user's own lazer install (decision
//! D14): settings read from `game.ini` and `client.realm`, and the stage
//! the built-in skins resolve to. Skipped without a lazer install.

use osr_reply_loader::{
    lazer::{install, play, skin::info},
    lazer_play::spec::Piece,
};

fn chart() -> Option<std::path::PathBuf> {
    let osu = osr_reply_loader::shell::osu_path::auto_detect()?;
    let songs = std::path::Path::new(&osu).join("Songs");
    let dir = std::fs::read_dir(&songs).ok()?.flatten().find(|e| e.file_name().to_string_lossy().contains("Shikanoko"))?;
    std::fs::read_dir(dir.path()).ok()?.flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with("[UwU].osu"))
}

#[test]
fn settings_come_from_the_local_install() {
    if install::data_dir().is_none() {
        eprintln!("lazer is not installed: skipped");
        return;
    }
    let s = play::settings();
    eprintln!("lazer settings: {s:?}");
    assert!((1.0..=40.0).contains(&s.scroll_speed));
    assert!((0.0..=1.0).contains(&s.dim_level));
}

#[test]
fn built_in_skins_resolve_their_stages() {
    let (Some(_), Some(chart)) = (install::app_dir(), chart()) else {
        eprintln!("lazer or the test chart is missing: skipped");
        return;
    };
    let stack = |id: &str| vec![format!("lazer:{id}")];

    let argon = play::scene_spec(&chart, Some(&stack(info::ARGON)), None, None).unwrap().stage;
    assert_eq!(argon.columns.len(), 4);
    assert!(argon.columns.iter().all(|c| c.width == 60.0 && c.left_spacing == 1.0 && c.right_spacing == 1.0));
    assert_eq!((argon.padding_top, argon.padding_bottom), (30.0, 30.0));
    assert_eq!(argon.pieces.note, Piece::Argon);
    assert_eq!(argon.pieces.bar_line, Piece::Default);
    assert_eq!(argon.columns.iter().map(|c| c.accent).collect::<Vec<_>>(), [
        [255, 197, 40, 255], [252, 109, 1, 255], [213, 35, 90, 255], [203, 60, 236, 255],
    ]);

    let triangles = play::scene_spec(&chart, Some(&stack(info::TRIANGLES)), None, None).unwrap().stage;
    assert!(triangles.columns.iter().all(|c| c.width == 80.0));
    assert_eq!(triangles.hit_position, 110.0);
    assert_eq!(triangles.pieces.note, Piece::Default);

    let classic = play::scene_spec(&chart, Some(&stack(info::CLASSIC)), None, None).unwrap().stage;
    assert_eq!(classic.pieces.note, Piece::Legacy);
    assert_eq!(classic.hit_position, (480.0 - 402.0) * 1.6);

    // No stack: the skin lazer itself uses.
    let current = play::scene_spec(&chart, None, None, None).unwrap().stage;
    eprintln!("current skin stage: hit position {}, pieces {:?}", current.hit_position, current.pieces);
}
