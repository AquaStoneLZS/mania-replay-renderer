//! Skin layout resolution + element fallback chain acceptance.
//!
//! The mini-4k fixture is a synthetic 4K skin (committed, placeholder 0-byte
//! images — these tests only resolve paths; pixel decoding is covered
//! elsewhere). It exercises:
//! per-K [Mania] section override, comma-list expansion, subfolder element
//! paths, @2x priority, jpg probing, and the LN head/body/tail fallback.

use osr_reply_loader::shell::ini_reader;
use osr_reply_loader::skin::layout::ManiaLayout;
use osr_reply_loader::skin::{self, layout::key_texture, ElementKind};

const MINI_4K: &str = "tests/fixtures/skins/mini-4k";

fn fixture_sections() -> Vec<ini_reader::Section> {
    let text = std::fs::read_to_string(format!("{MINI_4K}/skin.ini")).unwrap();
    ini_reader::parse_ini(&text)
}

#[test]
fn default_layout_matches_prelude_constants() {
    let layout = ManiaLayout::default_for(4);
    // Ported defaults (prelude Parser.fs): the osu! default skin stage.
    assert_eq!(layout.column_start, 136.0);
    assert_eq!(layout.column_right, 19.0);
    assert_eq!(layout.column_width, vec![30.0]);
    assert_eq!(layout.column_spacing, vec![0.0]);
    assert_eq!(layout.hit_position, 402.0);
    assert_eq!(layout.light_position, 413.0);
    assert!(!layout.judgement_line);
    assert!(!layout.keys_under_notes);
    // Default element names follow the key-colour table (4K = 1-2-2-1).
    assert_eq!(layout.note_image, ["mania-note1", "mania-note2", "mania-note2", "mania-note1"]);
    assert_eq!(layout.note_head[0], "mania-note1H");
    assert_eq!(layout.note_body[1], "mania-note2L");
    assert_eq!(layout.stage_hint, "mania-stage-hint");
    assert_eq!(layout.hit_300g, "mania-hit300g");
}

#[test]
fn key_texture_table_matches_osu_default_grouping() {
    assert_eq!(key_texture(4, 0), "1");
    assert_eq!(key_texture(4, 1), "2");
    assert_eq!(key_texture(4, 2), "2");
    assert_eq!(key_texture(4, 3), "1");
    assert_eq!(key_texture(7, 3), "S");
    assert_eq!(key_texture(7, 0), "1");
    assert_eq!(key_texture(2, 0), "1");
    assert_eq!(key_texture(1, 0), "S");
    assert_eq!(key_texture(11, 0), ""); // unsupported key counts have no default table
}

#[test]
fn section_resolution_and_comma_expansion() {
    let sections = fixture_sections();
    let layout = ManiaLayout::resolve(&sections, 4);
    assert_eq!(layout.column_start, 200.0, "section overrides default");
    assert_eq!(layout.column_width, vec![60.0, 60.0, 60.0, 60.0], "single value expands");
    assert_eq!(layout.hit_position, 447.0);
    assert_eq!(layout.light_position, 420.0, "unset fields keep defaults");
    assert!(layout.keys_under_notes);
    assert_eq!(
        layout.note_head[0], "heads/note-1",
        "subfolder paths survive normalisation direction"
    );
    assert_eq!(layout.note_head[1], "note-2h");
    // Columns without explicit H entries fall back to the mania-* defaults.
    assert_eq!(layout.note_head[2], "mania-note2H");
}

#[test]
fn no_mania_section_yields_default_layout() {
    let text = "osu file format v3\n\n[General]\nName: x\n";
    let sections = ini_reader::parse_ini(text);
    let layout = ManiaLayout::resolve(&sections, 7);
    assert_eq!(layout.column_start, 136.0);
    assert_eq!(layout.hit_position, 402.0);
    assert_eq!(layout.note_image.len(), 7);
}

#[test]
fn trailing_comment_is_stripped_from_values() {
    // stable drops everything from the first `//` on a line (lazer
    // LegacyDecoder.StripComments). Some skins ship annotated values —
    // without stripping, the 4th ColumnWidth entry fails the int parse and
    // collapses to 0 (a 4K chart would render only three tracks), and
    // `JudgementLine: 0 // x` flips to true because the raw value ≠ "0".
    let text = "[Mania]\n\
                Keys: 4\n\
                ColumnWidth: 70,70,70,70 // #464646\n\
                HitPosition: 436 //446\n\
                JudgementLine: 0 // off\n\
                ColourColumnLine: 30,30,30 // #1E1E1E\n";
    let layout = ManiaLayout::resolve(&ini_reader::parse_ini(text), 4);
    assert_eq!(layout.column_width, vec![70.0, 70.0, 70.0, 70.0]);
    assert_eq!(layout.hit_position, 436.0);
    assert!(!layout.judgement_line, "`0 // x` must not flip to true");
    assert_eq!(layout.column_line_colour, [30, 30, 30, 255]);
}

#[test]
fn full_line_comment_stays_ignored() {
    // The alphabetic-key filter handles other junk prefixes; a `//` whole
    // line must not turn into a key either (it strips to an empty line).
    let text = "[Mania]\nKeys: 4\n//ColumnStart: 999\n// note: 4K stuff\n";
    let layout = ManiaLayout::resolve(&ini_reader::parse_ini(text), 4);
    assert_eq!(layout.column_start, 136.0);
    assert_eq!(layout.note_image.len(), 4);
}

#[test]
fn element_search_priority_and_fallback_chain() {
    let dir = std::path::Path::new(MINI_4K);
    let probe = |rel: &str| std::fs::read(dir.join(rel)).ok();

    // @2x beats plain .png.
    let p = skin::elements::search_texture(&probe, "mania-note1", None).unwrap();
    assert_eq!(p, "mania-note1@2x.png");
    // .jpg probed after .png.
    let p = skin::elements::search_texture(&probe, "note3", None).unwrap();
    assert_eq!(p, "note3.jpg");
    // Subfolder paths (lowercased, backslashes normalised) resolve.
    let p = skin::elements::search_texture(&probe, r"heads\NOTE-1", None).unwrap();
    assert_eq!(p, "heads/note-1.png");
    // Missing names report every probed candidate.
    let err = skin::elements::search_texture(&probe, "does-not-exist", None).unwrap_err();
    assert!(err.iter().any(|t| t == "does-not-exist.png"));
    // Fallback name is tried after the requested one.
    let p = skin::elements::search_texture(&probe, "no-such-note", Some("mania-note1")).unwrap();
    assert_eq!(p, "mania-note1@2x.png");
}

#[test]
fn full_load_with_ln_fallback_chain() {
    let skin = skin::load(std::path::Path::new(MINI_4K), 4);
    // col0 head resolves through the subfolder; body/tail have no files so
    // they must fall back to the head image.
    let head = skin.path_of(&ElementKind::NoteHead { column: 0 }).unwrap();
    assert_eq!(head.to_str().unwrap(), "heads/note-1.png");
    let body = skin.path_of(&ElementKind::NoteBody { column: 0 }).unwrap();
    assert_eq!(body.to_str().unwrap(), "heads/note-1.png", "body falls back to head");
    let tail = skin.path_of(&ElementKind::NoteTail { column: 0 }).unwrap();
    assert_eq!(tail.to_str().unwrap(), "heads/note-1.png");
    // col1 head has its own file (explicit ini value).
    let head1 = skin.path_of(&ElementKind::NoteHead { column: 1 }).unwrap();
    assert_eq!(head1.to_str().unwrap(), "note-2h.png");
    // Pressed key falls back to the idle key image when KeyImage{i}D is absent.
    let kd = skin.path_of(&ElementKind::KeyDown { column: 0 }).unwrap();
    assert_eq!(kd.to_str().unwrap(), "mania-key1.png");
    // Judgement image via @2x.
    let j = skin.path_of(&ElementKind::Hit300g).unwrap();
    assert_eq!(j.to_str().unwrap(), "mania-hit300g@2x.png");
    // Missing elements carry the probe list.
    assert!(
        skin.missing
            .iter()
            .any(|(k, tried)| *k == ElementKind::StageLeft && tried.iter().any(|t| t == "mania-stage-left.png")),
        "missing report should record mania-stage-left probes"
    );
}

#[test]
fn hit_position_clamps_to_stable_range() {
    // stable clamps HitPosition into [240, 480] (the same clamp exists in
    // the lazer source; stable reads 0 as 240). 0/negatives put the
    // line mid-playfield; unclamped out-of-range values collapse the scroll
    // speed and pin every note above the canvas.
    for (v, want) in [("0", 240.0), ("-5", 240.0), ("900", 480.0), ("240", 240.0), ("447", 447.0), ("480", 480.0)] {
        let text = format!("[Mania]\nKeys: 4\nHitPosition: {v}\n");
        let layout = ManiaLayout::resolve(&ini_reader::parse_ini(&text), 4);
        assert_eq!(layout.hit_position, want, "HitPosition: {v}");
    }
}

#[test]
fn light_draw_size_is_texture_based() {
    // The light sprite's base is its own texture (1x px
    // / 1.6 units), scaled by Width/30 (LightingLWidth or the column
    // width); Version < 2.5 keeps scale 1. Anchor measured against
    // stable: 52px × (75/30) / 1.6 = 81.25 units ≈ 1.08 columns.
    let text = "[General]\nVersion: 2.5\n\n[Mania]\nKeys: 4\nColumnWidth: 75\n";
    let l = ManiaLayout::resolve(&ini_reader::parse_ini(text), 4);
    assert!((l.light_draw_units(52.0, 0.0, 0) - 81.25).abs() < 1e-6, "52px glow on a 75-wide column");
    // Explicit LightingLWidth (90 → ×3).
    let text = "[General]\nVersion: 2.5\n\n[Mania]\nKeys: 4\nColumnWidth: 75\nLightingLWidth: 90\n";
    let l = ManiaLayout::resolve(&ini_reader::parse_ini(text), 4);
    assert!((l.light_draw_units(52.0, 90.0, 0) - 97.5).abs() < 1e-6);
    // Pre-2.5 skins: native size regardless of widths.
    let text = "[General]\nVersion: 2.4\n\n[Mania]\nKeys: 4\nColumnWidth: 75\nLightingLWidth: 90\n";
    let l = ManiaLayout::resolve(&ini_reader::parse_ini(text), 4);
    assert!((l.light_draw_units(52.0, 90.0, 0) - 32.5).abs() < 1e-6);
}

#[test]
fn comma_lists_and_geometry_parse_as_floats() {
    // stable parses [Mania] geometry as floats (lazer parseArrayValue uses
    // float.TryParse). Real skins ship fractional values — a 5K section with
    // `66.66×5` would zero all five columns under i32 parsing; some ship a
    // fractional ColumnStart.
    let text = "[General]\nVersion: 2.5\n\n[Mania]\nKeys: 5\nColumnWidth: 66.66,66.66,66.66,66.66,66.66\n";
    let l = ManiaLayout::resolve(&ini_reader::parse_ini(&text), 5);
    assert_eq!(l.column_width, vec![66.66, 66.66, 66.66, 66.66, 66.66]);

    let text = "[Mania]\nKeys: 4\nColumnStart: 394.17\n";
    let l = ManiaLayout::resolve(&ini_reader::parse_ini(&text), 4);
    assert!((l.column_start - 394.17).abs() < 1e-4, "fractional ColumnStart");
}

#[test]
fn hub_font_elements_follow_the_fonts_prefix() {
    // [Fonts] 前缀：数字/标点全部吃前缀（某皮肤形态），缺省复用 score。
    let text = "[Fonts]\nScorePrefix: fonts/score/score\nComboPrefix: fonts/combo/combo\nScoreOverlap: 2\nComboOverlap: 3\n\n[Mania]\nKeys: 4\n";
    let l = ManiaLayout::resolve(&ini_reader::parse_ini(text), 4);
    assert_eq!(l.score_prefix, "fonts/score/score");
    assert_eq!(l.combo_prefix, "fonts/combo/combo");
    assert_eq!(l.score_overlap, 2);
    assert_eq!(l.combo_overlap, 3);

    // 缺省：双前缀都落 "score"（某皮肤形态——无 [Fonts] 段）。
    let l = ManiaLayout::resolve(&ini_reader::parse_ini("[Mania]\nKeys: 4\n"), 4);
    assert_eq!(l.score_prefix, "score");
    assert_eq!(l.combo_prefix, "score", "ComboPrefix 缺省复用 score（wiki 明文）");

    // 边界：空前缀落默认、非法 Overlap 保持 0（lazer parse 语义）。
    let text = "[Fonts]
ScorePrefix:
ScoreOverlap: abc

[Mania]
Keys: 4
";
    let l = ManiaLayout::resolve(&ini_reader::parse_ini(text), 4);
    assert_eq!(l.score_prefix, "score", "empty prefix falls back");
    assert_eq!(l.score_overlap, 0, "unparsable overlap stays 0");

    // 前缀内嵌 @2x 保留原串（剥离发生在探测层，见 skin_anim 测试）。
    let text = "[Fonts]
ScorePrefix: score@2x

[Mania]
Keys: 4
";
    let l = ManiaLayout::resolve(&ini_reader::parse_ini(text), 4);
    assert_eq!(l.score_prefix, "score@2x");

    // ColourHold/Break（[Mania]）。
    let text = "[Mania]\nKeys: 4\nColourHold: 10,20,30\nColourBreak: 200\n";
    let l = ManiaLayout::resolve(&ini_reader::parse_ini(text), 4);
    assert_eq!(l.colour_hold, [10, 20, 30, 255]);
    assert_eq!(l.colour_break, [200, 0, 0, 255]);
}

#[test]
fn hub_elements_load_and_ship_through_found() {
    // 数字/标点/血条元素按前缀与固定名装载；每一帧/每一元素进 found
    // （wasm 货运清单规则）。
    let mut files: std::collections::HashMap<String, Vec<u8>> = [
        ("score-0.png", "digit0"),
        ("score-5.png", "digit5"),
        ("score-comma.png", "comma"),
        ("fonts/combo/combo-3.png", "combo3"),
        ("scorebar-bg.png", "barbg"),
        ("scorebar-colour-0.png", "bar0"),
        ("scorebar-colour-1.png", "bar1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.as_bytes().to_vec()))
    .collect();
    // ComboPrefix 显式指向子文件夹；Score 走缺省根目录（某皮肤形态）。
    files.insert(
        "skin.ini".to_string(),
        b"[Fonts]
ComboPrefix: fonts/combo/combo

[Mania]
Keys: 4
".to_vec(),
    );
    let probe = |rel: &str| files.get(rel).cloned();
    let skin = skin::load_with(&probe, 4);

    let d0 = skin.path_of(&ElementKind::ScoreDigit { digit: 0 }).unwrap();
    assert_eq!(d0.to_str().unwrap(), "score-0.png");
    let d5 = skin.path_of(&ElementKind::ScoreDigit { digit: 5 }).unwrap();
    assert_eq!(d5.to_str().unwrap(), "score-5.png");
    let c = skin.path_of(&ElementKind::ScoreComma).unwrap();
    assert_eq!(c.to_str().unwrap(), "score-comma.png");
    let cb3 = skin.path_of(&ElementKind::ComboDigit { digit: 3 }).unwrap();
    assert_eq!(cb3.to_str().unwrap(), "fonts/combo/combo-3.png");
    let bg = skin.path_of(&ElementKind::ScorebarBg).unwrap();
    assert_eq!(bg.to_str().unwrap(), "scorebar-bg.png");
    // 血条填充 = 帧序列（scorebar-colour-{n}），帧走 found 货运。
    let bar = skin
        .anims
        .iter()
        .find(|(k, _)| *k == ElementKind::ScorebarColour)
        .expect("scorebar-colour frame sequence");
    assert_eq!(bar.1.len(), 2);
    assert!(skin.found.iter().any(
        |(k, p)| *k == ElementKind::ScorebarColour && p.to_str() == Some("scorebar-colour-1.png")
    ));
    // 红线：每一帧（不止帧 0/1）都必须进 found 货运清单。
    for (i, frame) in bar.1.iter().enumerate() {
        assert!(
            skin.found.iter().any(
                |(k, p)| *k == ElementKind::ScorebarColour
                    && p.to_str() == frame.to_str()
            ),
            "frame {i} ({:?}) must ship in found",
            frame
        );
    }
    // 缺失的数字（1-4 等）进 missing 报告。
    assert!(skin.missing.iter().any(
        |(k, _)| matches!(k, ElementKind::ScoreDigit { digit: 1 })
    ));
}
