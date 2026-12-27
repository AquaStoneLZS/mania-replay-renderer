//! Skin stacking: per-element fallthrough, whole-element frames, layout
//! pick, and the built-in default skin's coverage.

use std::collections::HashMap;
use std::path::PathBuf;

use osr_reply_loader::skin::{self, ElementKind, LoadedSkin, SkinStack};

/// A layered byte map: `layers[i]` = (skin.ini text, file names).
fn stacked(layers: &[(&str, &[&str])]) -> HashMap<String, Vec<u8>> {
    let mut map = HashMap::new();
    for (i, (ini, files)) in layers.iter().enumerate() {
        map.insert(skin::layer_key(i, "skin.ini"), ini.as_bytes().to_vec());
        for file in *files {
            map.insert(skin::layer_key(i, file), vec![1]);
        }
    }
    map
}

fn load(map: &HashMap<String, Vec<u8>>, keys: usize) -> LoadedSkin {
    skin::load_stack(&|rel: &str| map.get(rel).cloned(), keys)
}

fn path(skin: &LoadedSkin, kind: ElementKind) -> String {
    skin.path_of(&kind).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default()
}

#[test]
fn global_text_colours_fall_through_independently_of_mania_layouts() {
    let map = stacked(&[
        ("[Colours]\nSongSelectActiveText: 21,22,23\n", &[]),
        ("[Mania]\nKeys: 4\n[Colours]\nSongSelectActiveText: 1,2,3\nSongSelectInactiveText: 4,5,6\n", &[]),
    ]);
    let layout = load(&map, 4).layout;
    assert_eq!(layout.song_select_active_text, [21, 22, 23, 255]);
    assert_eq!(layout.song_select_inactive_text, [4, 5, 6, 255]);
}

#[test]
fn missing_elements_fall_through_to_the_next_layer() {
    let map = stacked(&[
        ("", &["mania-note1.png"]),
        ("", &["mania-note1@2x.png", "mania-note2.png", "mania-key1.png"]),
    ]);
    let skin = load(&map, 4);
    assert_eq!(path(&skin, ElementKind::Note { column: 0 }), "skin0/mania-note1.png");
    assert_eq!(path(&skin, ElementKind::Note { column: 1 }), "skin1/mania-note2.png");
    assert_eq!(path(&skin, ElementKind::Key { column: 0 }), "skin1/mania-key1.png");
    // Elements nobody has stay missing; with two layers the bottom one
    // counts as the "default" that filled the rest.
    assert!(skin.missing.iter().any(|(k, _)| *k == ElementKind::StageHint));
    assert!(skin.from_base.contains(&ElementKind::Note { column: 1 }));
    assert!(!skin.from_base.contains(&ElementKind::Note { column: 0 }));
}

/// The meter arrow comes from the stable install only; a user skin that
/// ships a same-named file is ignored.
#[test]
fn editor_rate_arrow_ignores_user_skins() {
    let mut map = stacked(&[("", &["editor-rate-arrow.png"]), ("", &[])]);
    assert!(load(&map, 4).path_of(&ElementKind::EditorRateArrow).is_none());
    map.insert("__stable_fx/editor-rate-arrow@2x.png".to_string(), vec![]);
    assert_eq!(path(&load(&map, 4), ElementKind::EditorRateArrow), "__stable_fx/editor-rate-arrow@2x.png");
}

#[test]
fn original_stable_effects_resolve_without_bundled_fallback_bytes() {
    let mut map = stacked(&[("", &["scoreboard-explosion-1.png"]), ("", &[])]);
    for name in [
        "scoreboard-explosion-1@2x.png",
        "scoreboard-explosion-2.png",
        "ranking-background-overlay@2x.png",
    ] {
        map.insert(format!("__stable_fx/{name}"), vec![]);
    }
    let skin = load(&map, 4);
    assert_eq!(path(&skin, ElementKind::ScoreboardExplosion(1)), "__stable_fx/scoreboard-explosion-1@2x.png");
    assert_eq!(path(&skin, ElementKind::ScoreboardExplosion(2)), "__stable_fx/scoreboard-explosion-2.png");
    assert_eq!(path(&skin, ElementKind::RankingBackgroundOverlay), "__stable_fx/ranking-background-overlay@2x.png");
}

/// The handover byte map carries only the file each element resolved to,
/// so an optional element the top layer won (mod icons, scoreboard
/// glyphs) is absent from the bottom layer on the second load.
#[test]
fn optional_elements_survive_a_byte_map_without_the_bottom_copy() {
    let mirror = ElementKind::ModIcon(1 << 30);
    let glyph = ElementKind::ScoreEntryGlyph(0);
    let map = stacked(&[
        ("", &["selection-mod-mirror@2x.png", "scoreentry-0.png"]),
        ("", &["selection-mod-key5@2x.png"]),
    ]);
    let skin = load(&map, 4);
    assert_eq!(path(&skin, mirror), "skin0/selection-mod-mirror@2x.png");
    assert_eq!(path(&skin, glyph), "skin0/scoreentry-0.png");
    assert_eq!(path(&skin, ElementKind::ModIcon(1 << 16)), "skin1/selection-mod-key5@2x.png");
}

#[test]
fn an_element_never_mixes_frames_from_two_layers() {
    let map = stacked(&[
        ("", &["mania-note1.png"]),
        ("", &["mania-note1-0.png", "mania-note1-1.png", "mania-note1-2.png"]),
    ]);
    let skin = load(&map, 4);
    let note = ElementKind::Note { column: 0 };
    assert_eq!(path(&skin, note.clone()), "skin0/mania-note1.png");
    assert!(skin.anims.iter().all(|(k, _)| *k != note));

    let map = stacked(&[
        ("", &["mania-note1-0.png", "mania-note1-1.png"]),
        ("", &["mania-note1.png", "mania-note1-2.png"]),
    ]);
    let skin = load(&map, 4);
    let frames: Vec<PathBuf> = skin.anims.iter().find(|(k, _)| *k == note).unwrap().1.clone();
    assert_eq!(frames, vec![PathBuf::from("skin0/mania-note1-0.png"), PathBuf::from("skin0/mania-note1-1.png")]);
}

#[test]
fn in_skin_fallbacks_resolve_before_the_next_layer() {
    // KeyDown falls back to the same skin's idle key (stable in-skin rule)
    // rather than the lower layer's pressed key.
    let map = stacked(&[("", &["mania-key1.png"]), ("", &["mania-key1D.png"])]);
    let skin = load(&map, 4);
    assert_eq!(path(&skin, ElementKind::KeyDown { column: 0 }), "skin0/mania-key1.png");
}

#[test]
fn each_layer_uses_its_own_ini_names() {
    let map = stacked(&[
        ("[Mania]\nKeys: 4\nNoteImage0: custom/a\n", &[]),
        ("[Mania]\nKeys: 4\nNoteImage0: other/b\n", &["other/b.png"]),
    ]);
    let skin = load(&map, 4);
    assert_eq!(path(&skin, ElementKind::Note { column: 0 }), "skin1/other/b.png");
}

#[test]
fn results_suffix_keeps_the_selected_score_prefix_across_layers() {
    let fonts = "[Fonts]\nScorePrefix: berlin\nComboPrefix: combo\n";
    let lower = ("[Fonts]\nScorePrefix: score\n", &["score-x@2x.png"][..]);
    let unrelated = ["default-x.png", "combo-x@2x.png", "berlin-x-0.png"];
    let map = stacked(&[(fonts, &unrelated), lower]);
    let skin = load(&map, 4);
    assert_eq!(skin.path_of(&ElementKind::ScoreX), None);
    assert!(!skin.missing.iter().any(|(kind, _)| *kind == ElementKind::ScoreX));

    let map = stacked(&[
        (fonts, &["berlin-x.png", "berlin-x@2x.png"]),
        lower,
    ]);
    assert_eq!(path(&load(&map, 4), ElementKind::ScoreX), "skin0/berlin-x@2x.png");

    let map = stacked(&[
        (fonts, &unrelated),
        (lower.0, &["score-x@2x.png", "berlin-x.png"]),
    ]);
    assert_eq!(path(&load(&map, 4), ElementKind::ScoreX), "skin1/berlin-x.png");
}

#[test]
fn results_icons_and_layout_are_independent_of_gameplay_overrides() {
    let legacy = "[General]\nVersion: 1\n[Fonts]\nScoreOverlap: 4\n[Mania]\nKeys: 4\nHit300: in-play.png\n";
    let modern = "[General]\nVersion: latest\n[Mania]\nKeys: 4\n";
    let user_files = [
        "in-play.png",
        "mania-hit300.png",
        "mania-hit300-0@2x.png",
        "mania-hit300-1.png",
        "ranking-replay.png",
        "pause-replay.png",
        "ranking-background-overlay.png",
    ];
    let base = (modern, &["ranking-background-overlay.png"][..]);

    let skin = load(&stacked(&[(legacy, &user_files), base]), 4);
    assert!(!skin.results_wide);
    assert_eq!(skin.results_score_overlap, 4);
    assert_eq!(path(&skin, ElementKind::RankingHit { judgement: 1 }), "skin0/mania-hit300-0@2x.png");
    assert_eq!(path(&skin, ElementKind::RankingReplay), "skin0/ranking-replay.png");
    assert_eq!(path(&skin, ElementKind::RankingBackgroundOverlay), "skin1/ranking-background-overlay.png");
    assert!(skin.anims.iter().all(|(kind, _)| *kind != ElementKind::RankingHit { judgement: 1 }));

    let skin = load(&stacked(&[(modern, &user_files), base]), 4);
    assert!(skin.results_wide);
    assert_eq!(path(&skin, ElementKind::RankingReplay), "skin0/pause-replay.png");

    // No skin.ini (read as empty) = latest; a skin.ini without Version = 1.0.
    assert!(load(&stacked(&[("", &user_files), base]), 4).results_wide);
    assert!(!load(&stacked(&[("[General]\nName: x\n", &user_files), base]), 4).results_wide);
}

#[test]
fn layout_comes_whole_from_the_first_layer_with_the_key_count_section() {
    let map = stacked(&[
        ("[Mania]\nKeys: 7\nHitPosition: 300\n", &[]),
        ("[Mania]\nKeys: 4\nHitPosition: 420\nColumnWidth: 40\n", &[]),
        ("[Mania]\nKeys: 4\nHitPosition: 380\n", &[]),
    ]);
    let skin = load(&map, 4);
    assert_eq!(skin.layout.hit_position, 420.0);
    assert_eq!(skin.layout.column_width, vec![40.0; 4]);
    // No layer has a 5K section: the bottom layer's layout (defaults here).
    let skin = load(&map, 5);
    assert_eq!(skin.layout, skin::ManiaLayout::resolve(&[], 5));
}

#[test]
fn a_map_without_layers_loads_as_one_skin() {
    let mut map = HashMap::new();
    map.insert("mania-note1.png".to_string(), vec![1]);
    let skin = load(&map, 4);
    assert_eq!(path(&skin, ElementKind::Note { column: 0 }), "mania-note1.png");
}

#[test]
fn builtin_default_skin_covers_every_element() {
    let stack = SkinStack::new(&[]);
    for keys in 1..=10 {
        let skin = stack.load(keys);
        assert!(skin.missing.is_empty(), "{keys}K missing {:?}", skin.missing);
        // Optional elements are drawn too.
        for kind in [ElementKind::ModIcon(1 << 6), ElementKind::ScoreEntryGlyph(13), ElementKind::ScoreboardExplosion(2)] {
            assert!(skin.path_of(&kind).is_some(), "{keys}K lacks {kind:?}");
        }
        assert_eq!(path(&skin, ElementKind::ScoreX), "skin0/score-x@2x.png");
        for (_, name) in &skin.found {
            assert!(stack.read(&name.to_string_lossy()).is_some(), "unreadable {name:?}");
        }
    }
}

#[test]
fn user_skin_sits_above_the_builtin_layer() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skins/mini-4k");
    let stack = SkinStack::new(&[dir]);
    let skin = stack.load(4);
    assert!(skin.missing.is_empty());
    assert!(path(&skin, ElementKind::Key { column: 0 }).starts_with("skin0/"));
    assert!(path(&skin, ElementKind::StageLeft).starts_with("skin1/"));
    assert!(skin.from_base.contains(&ElementKind::StageLeft));
}

#[test]
fn auto_falls_back_without_an_install_and_builtin_never_needs_one() {
    use skin::StableSkinSource::{Auto, Builtin};
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skins/mini-4k");
    for source in [Auto, Builtin] {
        let stack = SkinStack::new(&[]).with_default_source(&root, source);
        assert!(!stack.has_stable_defaults());
        assert_eq!(stack.layers(), 1);
        let loaded = stack.load(4);
        assert!(loaded.from_stable.is_empty());
        assert_eq!(path(&loaded, ElementKind::SongselectTop), "skin0/songselect-top@2x.png");
    }
}

/// Set OSU_STABLE_DIR to a local installation. No client assets are fixtures.
#[test]
#[ignore]
fn client_default_frames_and_layer_provenance_survive_preview_handover() {
    use skin::{StableSkinSource::{Auto, Builtin}, TextureMode::{Hd, Sd, SdStrict}};
    use ElementKind::*;
    let root = PathBuf::from(std::env::var("OSU_STABLE_DIR").expect("OSU_STABLE_DIR"));
    let builtin = SkinStack::new(&[]).with_default_source(&root, Builtin);
    assert!(!builtin.has_stable_defaults());
    for mode in [Hd, Sd, SdStrict] {
        let stack = SkinStack::new(&[]).with_texture_mode(mode).with_stable_effects(&root)
            .with_default_source(&root, Auto);
        assert!(stack.has_stable_defaults());
        assert_eq!(stack.layers(), 2);
        let loaded = stack.load(4);
        let mut bytes = HashMap::new();
        for layer in 0..stack.layers() {
            let name = skin::layer_key(layer, "skin.ini");
            bytes.insert(name.clone(), stack.read(&name).unwrap());
        }
        for (_, name) in &loaded.found {
            let key = name.to_string_lossy().into_owned();
            bytes.insert(key.clone(), stack.read(&key).unwrap());
        }
        let handover = load(&bytes, 4);
        for kind in [SongselectTop, SongselectBottom, SelectionTab, SelectionMode, Star,
                     Note { column: 0 }, ScoreDigit { digit: 0 }, RankingPanel, RankingTitle, Hit300g] {
            assert!(loaded.from_stable.contains(&kind), "{kind:?}");
            assert!(handover.from_stable.contains(&kind), "{kind:?}");
            assert_eq!(loaded.path_of(&kind), handover.path_of(&kind));
            assert_eq!(path(&loaded, kind).contains("@2x.png"), mode == Hd);
        }
        for (kind, count) in [(NoteBody { column: 0 }, 6), (Hit300g, 2)] {
            let frames = |s: &LoadedSkin| s.anims.iter().find(|(k, _)| *k == kind).unwrap().1.clone();
            assert_eq!(frames(&loaded).len(), count);
            assert_eq!(frames(&loaded), frames(&handover));
        }
        assert!(loaded.missing.is_empty());
        assert!(handover.missing.is_empty());
        assert_eq!(path(&loaded, MenuBack), "skin1/menu-back@2x.png");
        for extra in [skin::SelectExtra::Logo, skin::SelectExtra::BackLayer, skin::SelectExtra::Forum,
                      skin::SelectExtra::CursorMiddle, skin::SelectExtra::LevelBar, skin::SelectExtra::StarBurst] {
            let kind = SelectExtra(extra);
            assert!(loaded.from_stable.contains(&kind));
            assert_eq!(loaded.path_of(&kind), handover.path_of(&kind));
        }
        let mut custom = stacked(&[("", &["menu-back-0.png", "cursor.png", "star2.png"])]);
        for (key, data) in bytes {
            let key = key.replacen("skin1/", "skin2/", 1).replacen("skin0/", "skin1/", 1);
            custom.insert(key, data);
        }
        let custom = load(&custom, 4);
        for extra in [skin::SelectExtra::BackLayer, skin::SelectExtra::CursorMiddle] {
            assert!(custom.path_of(&SelectExtra(extra)).is_none());
        }
        assert_eq!(path(&custom, SelectExtra(skin::SelectExtra::StarBurst)), "skin0/star2.png");
        assert!(custom.from_stable.contains(&SelectExtra(skin::SelectExtra::Logo)));
        let top = stack.read(&path(&loaded, SongselectTop)).unwrap();
        let top = image::load_from_memory(&top).unwrap().into_rgba8();
        let scale = if mode == Hd { 2 } else { 1 };
        assert_eq!(top.get_pixel(395 * scale, 138 * scale)[3], 0);
    }
}

/// Manual check against a real stable install:
/// `OSU_STABLE_DIR=<install> cargo test --test skin_stack -- --ignored editor_rate_arrow_reads`.
#[test]
#[ignore]
fn editor_rate_arrow_reads_from_a_stable_install() {
    let root = PathBuf::from(std::env::var("OSU_STABLE_DIR").expect("OSU_STABLE_DIR"));
    let stack = SkinStack::new(&[]).with_stable_effects(&root);
    let skin = stack.load(4);
    let arrow = path(&skin, ElementKind::EditorRateArrow);
    let bytes = stack.read(&arrow).expect("arrow bytes");
    assert!(bytes.starts_with(b"\x89PNG"));
    println!("{arrow}: {} bytes, size {:?}", bytes.len(), (u32::from_be_bytes(bytes[16..20].try_into().unwrap()), u32::from_be_bytes(bytes[20..24].try_into().unwrap())));
}
