use super::{ElementKind, LoadedSkin, load_stack, load_with};
use std::path::Path;

fn static_elements() -> [(ElementKind, &'static str); 9] {
    use ElementKind::*;
    [
        (StageLeft, "mania-stage-left"),
        (StageRight, "mania-stage-right"),
        (StageHint, "mania-stage-hint"),
        (RankingPanel, "ranking-panel"),
        (RankingTitle, "ranking-title"),
        (RankingGraph, "ranking-graph"),
        (
            RankingGrade {
                grade: 0,
                silver: false,
            },
            "ranking-x",
        ),
        (
            RankingGrade {
                grade: 1,
                silver: true,
            },
            "ranking-sh",
        ),
        (RankingGradeSmall { grade: 0 }, "ranking-x-small"),
    ]
}

#[test]
fn results_labels_use_only_the_first_frame_or_the_plain_image() {
    use ElementKind::*;
    for (kind, base) in [
        (RankingAccuracy, "ranking-accuracy"),
        (RankingMaxCombo, "ranking-maxcombo"),
        (RankingPerfect, "ranking-perfect"),
    ] {
        let plain = format!("{base}.png");
        let first = format!("{base}-0@2x.png");
        let second = format!("{base}-1.png");
        for (names, expected) in [
            (vec![&plain, &second], &plain),
            (vec![&first, &second], &first),
            (vec![&plain, &first, &second], &first),
        ] {
            let skin = load_with(
                &|name| names.iter().any(|n| n.as_str() == name).then(Vec::new),
                4,
            );
            assert_static(&skin, &kind, expected);
        }
    }
}

fn assert_static(skin: &LoadedSkin, kind: &ElementKind, path: &str) {
    assert_eq!(skin.path_of(kind), Some(Path::new(path)), "{kind:?}");
    assert!(!skin.anims.iter().any(|(k, _)| k == kind), "{kind:?}");
    assert_eq!(skin.found.iter().filter(|(k, _)| k == kind).count(), 1);
}

#[test]
fn static_images_ignore_numbered_siblings() {
    for suffixes in [
        &[".png"][..],
        &[".png", "-0.png"],
        &[".png", "-0.png", "-1.png"],
    ] {
        let names: Vec<_> = static_elements()
            .into_iter()
            .flat_map(|(_, base)| suffixes.iter().map(move |suffix| format!("{base}{suffix}")))
            .collect();
        let skin = load_with(&|name| names.iter().any(|n| n == name).then(Vec::new), 4);
        for (kind, base) in static_elements() {
            assert_static(&skin, &kind, &format!("{base}.png"));
        }
    }
}

#[test]
fn numbered_files_alone_do_not_block_static_fallbacks() {
    let mut names = vec!["skin0/skin.ini".to_owned(), "skin1/skin.ini".to_owned()];
    for (_, base) in static_elements() {
        names.push(format!("skin0/{base}-0.png"));
        names.push(format!("skin0/{base}-1.png"));
        names.push(format!("skin1/{base}@2x.png"));
    }
    let skin = load_stack(&|name| names.iter().any(|n| n == name).then(Vec::new), 4);
    for (kind, base) in static_elements() {
        assert_static(&skin, &kind, &format!("skin1/{base}@2x.png"));
    }
}

#[test]
fn explicit_frame_names_are_literal_and_missing_custom_names_use_defaults() {
    let probe = |name: &str| match name {
        "skin.ini" => Some(
            b"[Mania]\nKeys: 4\nStageLeft: art-0\nStageHint: other\nStageBottom: art\n".to_vec(),
        ),
        "art-0.png"
        | "art-1.png"
        | "art-0-0.png"
        | "other-0.png"
        | "other-1.png"
        | "mania-stage-hint.png" => Some(Vec::new()),
        _ => None,
    };
    let skin = load_with(&probe, 4);
    assert_static(&skin, &ElementKind::StageLeft, "art-0.png");
    assert_static(&skin, &ElementKind::StageHint, "mania-stage-hint.png");
    let (_, frames) = skin
        .anims
        .iter()
        .find(|(k, _)| *k == ElementKind::StageBottom)
        .unwrap();
    assert_eq!(frames, &[Path::new("art-0.png"), Path::new("art-1.png")]);
}
