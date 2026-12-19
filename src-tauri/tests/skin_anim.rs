//! Animation loading acceptance: frame-sequence discovery (stable `-N`
//! naming, lazer LegacySkinExtensions.GetTextures parity) and the frame-rate
//! keys (`[General] AnimationFramerate`, `[Mania] LightFramePerSecond`).
//! Playback (frame selection over time) is pinned in tests/render.rs and
//! tests/gpu_drawlist.rs.

use osr_reply_loader::shell::ini_reader;
use osr_reply_loader::skin::{self, layout::ManiaLayout, elements::ElementSource, ElementKind};

const MINI_ANIM: &str = "tests/fixtures/skins/mini-anim-4k";

#[test]
fn framerate_keys_resolution() {
    let text = std::fs::read_to_string(format!("{MINI_ANIM}/skin.ini")).unwrap();
    let layout = ManiaLayout::resolve(&ini_reader::parse_ini(&text), 4);
    assert_eq!(layout.animation_framerate, Some(40));
    assert_eq!(layout.light_frame_per_second, 60, "unset → default 60");

    // AnimationFramerate: unset / ≤0 all collapse to None (the stable "-1"
    // semantic: all frames within one second).
    for (v, want) in [("-1", None), ("0", None)] {
        let text = format!("[General]\nAnimationFramerate: {v}\n\n[Mania]\nKeys: 4\n");
        let layout = ManiaLayout::resolve(&ini_reader::parse_ini(&text), 4);
        assert_eq!(layout.animation_framerate, want, "AnimationFramerate: {v}");
    }
    // A [General]-only skin still resolves the rate (default [Mania] layout).
    let layout = ManiaLayout::resolve(&ini_reader::parse_ini("[General]\nAnimationFramerate: 30\n"), 7);
    assert_eq!(layout.animation_framerate, Some(30));

    // LightFramePerSecond: explicitly ≤0 → 24; unparsable → 60 (lazer's
    // GetConfig returns null on parse failure → default); positive → value.
    for (v, want) in [("0", 24), ("-5", 24), ("90", 90), ("fast", 60)] {
        let text = format!("[Mania]\nKeys: 4\nLightFramePerSecond: {v}\n");
        let layout = ManiaLayout::resolve(&ini_reader::parse_ini(&text), 4);
        assert_eq!(layout.light_frame_per_second, want, "LightFramePerSecond: {v}");
    }
}

#[test]
fn frame_sequences_load_and_ship_through_found() {
    let dir = std::path::Path::new(MINI_ANIM);
    let probe = |rel: &str| std::fs::read(dir.join(rel)).ok();
    let skin = skin::load_with(&probe, 4);

    // 4K key-colour table: note1 on cols 0/3, note2 on cols 1/2.
    let note0 = ElementKind::Note { column: 0 };
    let frames = skin
        .anims
        .iter()
        .find(|(k, _)| *k == note0)
        .expect("note1 should resolve as a frame sequence");
    assert_eq!(
        frames.1,
        [
            std::path::Path::new("mania-note1-0.png"),
            std::path::Path::new("mania-note1-1.png"),
            std::path::Path::new("mania-note1-2.png"),
        ]
    );
    // Every frame rides `found` — that list is the wasm byte manifest; a
    // frame missing there silently degrades the preview.
    for f in ["mania-note1-0.png", "mania-note1-1.png", "mania-note1-2.png"] {
        assert!(
            skin.found.iter().any(|(k, p)| *k == note0 && p.to_str() == Some(f)),
            "frame {f} must ship in found"
        );
    }
    // note2 has no frames → static, not in anims.
    assert!(skin.path_of(&ElementKind::Note { column: 1 }).is_some());
    assert!(!skin.anims.iter().any(|(k, _)| *k == ElementKind::Note { column: 1 }));
    // The head name (mania-note1H) is independent of the note body's frames.
    assert!(skin.path_of(&ElementKind::NoteHead { column: 0 }).is_some());
    assert!(!skin.anims.iter().any(|(k, _)| matches!(k, ElementKind::NoteHead { .. })));

    // Exactly one `-0` frame → static sprite OF THAT FRAME (not the base
    // name) — lazer returns a Sprite for a 1-texture animation.
    let sl = skin.path_of(&ElementKind::StageLight).unwrap();
    assert_eq!(sl.to_str().unwrap(), "mania-stage-light-0.png");

    // Receptors follow the same mechanism (2-frame key1).
    assert!(skin.anims.iter().any(|(k, _)| matches!(k, ElementKind::Key { column: 0 })));
}

#[test]
fn frame_enumeration_stops_at_first_gap() {
    let probe = |rel: &str| match rel {
        "gap-0.png" | "gap-1.png" | "gap-3.png" => Some(vec![]),
        _ => None,
    };
    let src = skin::elements::search_element(&probe, "gap", None).unwrap();
    let ElementSource::Frames(frames) = src else {
        panic!("expected a frame sequence");
    };
    assert_eq!(frames, ["gap-0.png", "gap-1.png"], "the -3 frame is behind a gap: drop it");

    // Per-frame @2x beats plain per frame (hd-0@2x.png, hd-1.png mix).
    let probe = |rel: &str| match rel {
        "hd-0.png" | "hd-0@2x.png" | "hd-1.png" => Some(vec![]),
        _ => None,
    };
    let src = skin::elements::search_element(&probe, "hd", None).unwrap();
    let ElementSource::Frames(frames) = src else {
        panic!("expected a frame sequence");
    };
    assert_eq!(frames, ["hd-0@2x.png", "hd-1.png"]);
}

#[test]
fn animation_accepts_tiff_frames_after_legacy_extensions() {
    let probe = |name: &str| match name {
        "mixed-0.png" | "mixed-0@2x.tiff" | "mixed-1.tif" | "mixed-2@2x.tiff" => Some(vec![]),
        _ => None,
    };
    let ElementSource::Frames(frames) =
        skin::elements::search_element(&probe, "mixed", None).unwrap() else {
            panic!("expected a frame sequence");
        };
    assert_eq!(frames, ["mixed-0.png", "mixed-1.tif", "mixed-2@2x.tiff"]);
}

#[test]
fn missing_element_reports_frame_probes_too() {
    let probe = |_rel: &str| -> Option<Vec<u8>> { None };
    let err = skin::elements::search_element(&probe, "no-such", Some("also-missing")).unwrap_err();
    assert!(err.iter().any(|t| t == "no-such-0.png"), "frame probes feed the missing report");
    assert!(err.iter().any(|t| t == "no-such.png"));
    assert!(err.iter().any(|t| t == "also-missing.png"));
}

/// 前缀内嵌 @2x 的 HD 字体方言：`score@2x-0` 应剥成 `score-0` 探测
/// （stable/lazer 同款"strip and retry"），命中 `score-0@2x.png`。
#[test]
fn embedded_2x_in_prefix_is_stripped() {
    let probe = |rel: &str| match rel {
        "score-0@2x.png" | "score-1@2x.png" => Some(vec![]),
        _ => None,
    };
    let src = skin::elements::search_element(&probe, "score@2x", None).unwrap();
    let ElementSource::Frames(frames) = src else {
        panic!("expected frames");
    };
    assert_eq!(frames, ["score-0@2x.png", "score-1@2x.png"]);
}
