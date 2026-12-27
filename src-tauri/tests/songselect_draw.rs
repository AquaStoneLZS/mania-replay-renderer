//! 选曲场景 draw-list 断言：皮肤贴图层原尺寸不裁剪、
//! 模式小图标在模式钮中心、carousel 弧形与行距（stable 实机录像反推）、
//! 行状态色、缩略图门控、光标随片头动作、转场分组、场景时间纯函数。
//!
//! 坐标系：x768 逻辑 × k(=canvas_h/768)；1920×1080 下 k = 1.40625。

use osr_reply_loader::gpu::songselect_draw::{
    build_select_draw_list, carousel_layout, c, cursor_at, PanelKind, SsData, SsDiff, SsPanel,
};
use osr_reply_loader::gpu::{GpuSkin, Sprite, SpriteBlend, SLOT_WHITE};
use osr_reply_loader::intro::{Action, Selection};
use osr_reply_loader::skin::ElementKind;

const K: f32 = 1080.0 / 768.0;
const W768: f32 = 1920.0 / K;
const SETTLED: f32 = c::CONFIRM_MS - 200.0;

fn png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    for px in img.pixels_mut() {
        *px = image::Rgba(rgba);
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn skin_with(files: &'static [(&'static str, u32, u32)], ini: &'static str) -> GpuSkin {
    let probe = move |name: &str| {
        if name == "skin.ini" {
            return (!ini.is_empty()).then(|| ini.as_bytes().to_vec());
        }
        let stem = name.split_once('.').map_or(name, |(s, _)| s);
        files.iter().find(|(n, _, _)| *n == stem).map(|(_, w, h)| png(*w, *h, [255, 255, 255, 255]))
    };
    let skin = osr_reply_loader::skin::load_with(&probe, 4);
    GpuSkin::build(&skin, &probe)
}

fn empty_skin() -> GpuSkin {
    skin_with(&[], "")
}

fn data() -> SsData {
    let diff = |i: usize| SsDiff {
        version: format!("Hard {i}"),
        keys: 4,
        stars: Some(3.0 + i as f64),
        selected: i == 1,
        thumb: Some("__ss_thumb0__".into()),
        ..Default::default()
    };
    let panel = |played: bool| SsPanel {
        title: "Other".into(),
        artist: "A".into(),
        creator: "C".into(),
        played,
        ..Default::default()
    };
    SsData {
        set_title: "Set".into(),
        diffs: (0..3).map(diff).collect(),
        above: vec![panel(true), panel(false)],
        below: vec![panel(false), panel(true)],
        thumbnails: true,
        ..Default::default()
    }
}

fn build(skin: &GpuSkin, data: &SsData, t: f32) -> Vec<Sprite> {
    let mut list = Vec::new();
    build_select_draw_list(&mut list, skin, 1920.0, 1080.0, None, data, t);
    list
}

/// Carousel fallback bars (empty skin): SLOT_WHITE, height = PANEL_H_FALLBACK.
fn bars(list: &[Sprite]) -> Vec<&Sprite> {
    list.iter()
        .filter(|sp| sp.tex == SLOT_WHITE && (sp.dst[3] - c::PANEL_H_FALLBACK * K).abs() < 0.5)
        .collect()
}

#[test]
fn selection_mode_is_drawn_whole_at_its_bottom_left_anchor() {
    // A packed skin's 1143×930 page art (selection-mode@2x
    // 2286×1860): stable draws it whole — not a 75×50 corner crop.
    let skin = skin_with(&[("selection-mode@2x", 2286, 1860)], "");
    let list = build(&skin, &data(), SETTLED);
    let meta = skin.meta(&ElementKind::SelectionMode).unwrap();
    let sp = list.iter().find(|sp| sp.tex == meta.slot).expect("selection-mode drawn");
    assert_eq!(sp.uv, [0.0, 0.0, 1.0, 1.0], "whole texture, no crop");
    assert!((sp.dst[0] - 224.0 * K).abs() < 0.5);
    assert!((sp.dst[1] + sp.dst[3] - 768.0 * K).abs() < 0.5, "bottom edge on the screen bottom");
    assert!((sp.dst[2] - 1143.0 * K).abs() < 0.5 && (sp.dst[3] - 930.0 * K).abs() < 0.5);
}

#[test]
fn standard_select_shifts_the_bottom_group_and_keeps_the_four_rightmost_tabs() {
    let skin = skin_with(&[
        ("selection-mode", 88, 90), ("selection-options", 77, 90),
        ("mode-mania-small", 32, 32), ("selection-tab", 142, 24),
        ("menu-back", 240, 92),
    ], "");
    let mut data = data();
    data.profile.level = Some(42.5);
    for (width, shift, tabs) in [(1440.0, -32.0, 4), (1728.0, 0.0, 5), (1920.0, 0.0, 5)] {
        let mut list = Vec::new();
        build_select_draw_list(&mut list, &skin, width, 1080.0, None, &data, SETTLED);
        let left = |kind| {
            let slot = skin.meta(&kind).unwrap().slot;
            list.iter().find(|sp| sp.tex == slot).unwrap().dst[0] / K
        };
        assert!((left(ElementKind::SelectionMode) - (224.0 + shift)).abs() < 0.01);
        assert!((left(ElementKind::SelectionOptions) - (469.76 + shift)).abs() < 0.01);
        assert!((left(ElementKind::ModeManiaSmall) + 16.0 - (270.0 + shift)).abs() < 0.01);
        assert_eq!(left(ElementKind::MenuBack), 0.0);
        assert!(list.iter().any(|sp| (sp.dst[0] / K - (757.0 + shift)).abs() < 0.01
            && (sp.dst[2] / K - 92.0).abs() < 0.01));
        let tab = skin.meta(&ElementKind::SelectionTab).unwrap().slot;
        let xs: Vec<_> = list.iter().filter(|sp| sp.tex == tab).map(|sp| sp.dst[0] / K).collect();
        assert_eq!(xs.len(), tabs);
        assert!((xs[tabs - 1] - (width / K - c::CLIENT_TAB_RIGHT_INSET)).abs() < 0.01);
    }
}

#[test]
fn standard_tabs_get_labels_while_skin_highlights_stay_below_the_mode_art() {
    for (w, h, standard) in [(286, 48, true), (280, 45, true), (204, 136, false)] {
        let probe = |name: &str| match name {
            "selection-tab@2x.png" => Some(png(w, h, [255; 4])),
            "mode-mania-small.png" => Some(png(32, 32, [0, 0, 0, 255])),
            _ => None,
        };
        let loaded = osr_reply_loader::skin::load_with(&probe, 4);
        let mut skin = GpuSkin::build(&loaded, &probe);
        let caption = skin.add_dynamic(c::TAB_TEXT[4], tiny_skia::Pixmap::new(50, 18).unwrap()).slot;
        let tab = skin.meta(&ElementKind::SelectionTab).unwrap().slot;
        let mode = skin.meta(&ElementKind::ModeManiaSmall).unwrap().slot;
        for (width, count) in [(1440.0, 4), (1728.0, 5), (1920.0, 5)] {
            let mut list = Vec::new();
            build_select_draw_list(&mut list, &skin, width, 1080.0, None, &data(), SETTLED);
            let mode_index = list.iter().position(|sp| sp.tex == mode).unwrap();
            let label = list.iter().position(|sp| sp.tex == caption);
            assert_eq!(label.is_some(), standard);
            if let Some(index) = label {
                assert!(index > list.iter().rposition(|sp| sp.tex == tab).unwrap());
                assert!(list[index].dst[0] + list[index].dst[2] < width);
            }
            let tabs: Vec<_> = list.iter().enumerate().filter(|(_, sp)| sp.tex == tab).collect();
            assert_eq!(tabs.len(), count);
            for (i, (index, sprite)) in tabs.iter().rev().enumerate() {
                assert_eq!(*index > mode_index, standard);
                if standard {
                    assert_eq!(sprite.tint, [220.0 / 255.0, 20.0 / 255.0, 60.0 / 255.0, 1.0]);
                    assert!((width - sprite.dst[0] - (156.8 + 118.4 * i as f32) * K).abs() < 0.01);
                } else {
                    assert_eq!(sprite.tint, [1.0; 4]);
                }
            }
        }
        let y = |time| build(&skin, &data(), time).into_iter().find(|sp| sp.tex == tab).unwrap().dst[1];
        assert!((y(SETTLED) - y(c::SEGMENT_MS) - c::EXIT_SHIFT * K).abs() < 0.01);
    }
}

#[test]
fn mode_watermark_is_native_sized_centered_and_additive() {
    for (name, w, h, density) in [("mode-mania.png", 248, 248, 1.0), ("mode-mania@2x.png", 1024, 512, 2.0)] {
        let probe = |file: &str| (file == name).then(|| png(w, h, [255; 4]));
        let skin = GpuSkin::build(&osr_reply_loader::skin::load_with(&probe, 4), &probe);
        let slot = skin.meta(&ElementKind::ModeMania).unwrap().slot;
        for width in [1440.0, 1728.0, 1920.0] {
            let mut list = Vec::new();
            build_select_draw_list(&mut list, &skin, width, 1080.0, None, &data(), SETTLED);
            let sp = list.iter().find(|sp| sp.tex == slot).unwrap();
            assert_eq!(sp.mode, SpriteBlend::Additive);
            assert!((sp.dst[2] - w as f32 * K / density).abs() < 0.01);
            assert!((sp.dst[3] - h as f32 * K / density).abs() < 0.01);
            assert!((2.0 * sp.dst[0] + sp.dst[2] - width).abs() < 0.01);
            assert!((2.0 * sp.dst[1] + sp.dst[3] - 1080.0).abs() < 0.01);
            assert!((sp.tint[0] * 255.0 - 18.0).abs() < 0.01);
        }
    }
}

#[test]
fn blank_and_fully_transparent_tabs_are_distinct() {
    for alpha in [0, 255] {
        let probe = |name: &str| (name == "selection-tab.png").then(|| png(141, 30, [255, 255, 255, alpha]));
        let mut skin = GpuSkin::build(&osr_reply_loader::skin::load_with(&probe, 4), &probe);
        let label = skin.add_dynamic(c::TAB_TEXT[3], tiny_skia::Pixmap::new(60, 18).unwrap()).slot;
        assert_eq!(build(&skin, &data(), SETTLED).iter().any(|sp| sp.tex == label), alpha > 0);
    }
}

#[test]
fn an_invisible_silver_badge_does_not_reveal_the_regular_one() {
    let probe = |name: &str| match name {
        "ranking-s-small.png" => Some(png(38, 34, [255; 4])),
        "ranking-sh-small.png" => Some(png(1, 1, [0; 4])),
        _ => None,
    };
    let skin = GpuSkin::build(&osr_reply_loader::skin::load_with(&probe, 4), &probe);
    let regular = skin.meta(&ElementKind::RankingGradeSmall { grade: 1 }).unwrap().slot;
    let mut d = data();
    d.diffs[1].rank = Some(1);
    d.diffs[1].silver = true;
    assert!(!build(&skin, &d, SETTLED).iter().any(|sp| sp.tex == regular));
}

#[test]
fn difficulty_grade_uses_the_left_edge_above_the_piano_at_both_densities() {
    for (name, w, h) in [("ranking-s-small", 40, 50), ("ranking-s-small@2x", 600, 400)] {
        let probe = |path: &str| (path == format!("{name}.png")).then(|| png(w, h, [255; 4]));
        let mut skin = GpuSkin::build(&osr_reply_loader::skin::load_with(&probe, 4), &probe);
        let slot = skin.meta(&ElementKind::RankingGradeSmall { grade: 1 }).unwrap().slot;
        let piano = skin.add_dynamic(osr_reply_loader::gpu::songselect_draw::art::PIANO,
            tiny_skia::Pixmap::new(32, 32).unwrap()).slot;
        let mut d = data();
        d.diffs[1].rank = Some(1);
        for enabled in [true, false] {
            d.thumbnails = enabled;
            let list = build(&skin, &d, SETTLED);
            let (i, badge) = list.iter().enumerate().find(|(_, sp)| sp.tex == slot).unwrap();
            let icon = list[..i].iter().rev().find(|sp| sp.tex == piano).unwrap();
            let scale = if name.ends_with("@2x") { K / 2.0 } else { K };
            assert_eq!(badge.uv, [0.0, 0.0, 1.0, 1.0]);
            assert_eq!(badge.dst[2..], [w as f32 * scale, h as f32 * scale]);
            assert!((badge.dst[0] + 4.0 * K - icon.dst[0]).abs() < 0.01);
            assert!((badge.dst[1] + badge.dst[3] / 2.0 - icon.dst[1] - 54.0 * K).abs() < 0.01);
            assert_eq!(badge.dst[1] < icon.dst[1], h == 400);
        }
    }
}

#[test]
fn local_grades_use_the_custom_small_badge_and_follow_the_thumbnail_switch() {
    let skin = skin_with(&[("ranking-s-small", 38, 34)], "");
    let badge = skin.meta(&ElementKind::RankingGradeSmall { grade: 1 }).unwrap().slot;
    let mut d = data();
    let position = |d: &SsData| build(&skin, d, SETTLED).into_iter()
        .filter(|sp| sp.tex == badge).map(|sp| sp.dst).collect::<Vec<_>>();
    assert!(position(&d).is_empty());
    d.diffs[1].rank = Some(1);
    let shown = position(&d);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0][2], 38.0 * K);
    d.thumbnails = false;
    assert!((shown[0][0] - position(&d)[0][0] - 112.0 * K).abs() < 0.01);
}

#[test]
fn bottom_bar_buttons_follow_the_wider_mode_button() {
    // Default-skin sizes: an 88-wide mode button, then 74 / 74 / 77.
    let skin = skin_with(&[
        ("selection-mode", 88, 90), ("selection-mods", 74, 90),
        ("selection-random", 74, 90), ("selection-options", 77, 90),
    ], "");
    let list = build(&skin, &data(), SETTLED);
    let spans = [
        ElementKind::SelectionMode, ElementKind::SelectionMods,
        ElementKind::SelectionRandom, ElementKind::SelectionOptions,
    ].map(|kind| {
        let slot = skin.meta(&kind).unwrap().slot;
        let dst = list.iter().find(|sp| sp.tex == slot).unwrap().dst;
        (dst[0] / K, (dst[0] + dst[2]) / K)
    });
    for (span, x480) in spans.iter().zip([140.0, 197.6, 245.6, 293.6]) {
        assert!((span.0 - x480 * 1.6).abs() < 0.01, "{spans:?}");
    }
    assert!(spans.windows(2).all(|w| w[1].0 > w[0].1), "buttons never overlap: {spans:?}");
}

#[test]
fn star_row_lights_up_to_the_rating() {
    const INI: &str = "[General]\nVersion: 2.7\n[Colours]\nSongSelectActiveText: 255,0,0\nSongSelectInactiveText: 0,0,255\n";
    let skin = skin_with(&[("star", 50, 40)], INI);
    let slot = skin.meta(&ElementKind::Star).unwrap().slot;
    // One row (the selected one), 3.5 stars.
    let row = |thumbnails: bool, t: f32| {
        let mut d = data();
        d.diffs = vec![SsDiff { stars: Some(3.5), selected: true, ..Default::default() }];
        d.thumbnails = thumbnails;
        let list = build(&skin, &d, t);
        let stars: Vec<Sprite> = list.into_iter().filter(|sp| sp.tex == slot).collect();
        let (base, fill): (Vec<_>, Vec<_>) = stars.into_iter().partition(|sp| sp.mode == SpriteBlend::Additive);
        (base, fill)
    };
    let centre = |sp: &Sprite| (sp.dst[0] + sp.dst[2] / 2.0) / K;
    let (base, fill) = row(true, SETTLED);
    assert_eq!((base.len(), fill.len()), (10, 4), "ten dim stars, four lit");
    assert!(base.iter().all(|sp| (sp.dst[2] - 50.0 * 0.21 * K).abs() < 0.05));
    assert!(base.windows(2).all(|w| (centre(&w[1]) - centre(&w[0]) - 30.0).abs() < 0.05), "pitch = 0.6 star");
    // Full stars grow by 0.04 each; the last one shows the fraction.
    for (sp, scale) in fill.iter().zip([1.0, 1.04, 1.08, 0.62]) {
        assert!((sp.dst[2] - 50.0 * 0.36 * scale * K).abs() < 0.05, "{} vs {scale}", sp.dst[2]);
        assert!(sp.tint[0] > 0.9 && sp.tint[2] < 0.01, "lit stars take the row's text colour");
    }
    // Without thumbnails the row starts 70 osu units further left.
    let (plain, _) = row(false, SETTLED);
    assert!((centre(&base[0]) - centre(&plain[0]) - 112.0).abs() < 0.05);
    // Star j waits 50 + 80j ms, whatever the thumbnail setting is.
    assert_eq!(row(true, 40.0).1.len(), 0);
    assert_eq!(row(false, 200.0).1.len(), 2);
}

#[test]
fn mode_small_icon_is_one_sprite_centred_on_the_mode_button() {
    let skin = skin_with(&[("mode-mania-small@2x", 4400, 2900)], "");
    let list = build(&skin, &data(), SETTLED);
    let slot = skin.meta(&ElementKind::ModeManiaSmall).unwrap().slot;
    let hits: Vec<&Sprite> = list.iter().filter(|sp| sp.tex == slot).collect();
    assert_eq!(hits.len(), 1, "drawn once, not on every carousel row");
    let sp = hits[0];
    let (cx, cy) = c::MODE_ICON_CENTRE;
    assert!((sp.dst[0] + sp.dst[2] / 2.0 - cx * K).abs() < 0.5);
    assert!((sp.dst[1] + sp.dst[3] / 2.0 - cy * K).abs() < 0.5);
    assert!((sp.dst[2] - 2200.0 * K).abs() < 0.5, "natural size");
}

#[test]
fn selected_caption_and_keys_share_the_first_active_colour() {
    let mut skin = skin_with(&[], "[Colours]\nSongSelectActiveText: 29,248,65\nSongSelectActiveText: 255,150,250\n");
    let piano = skin.add_dynamic(osr_reply_loader::gpu::songselect_draw::art::PIANO, tiny_skia::Pixmap::new(32, 32).unwrap()).slot;
    let selected = skin.add_dynamic("__ss_car1_ver", tiny_skia::Pixmap::new(10, 10).unwrap()).slot;
    let list = build(&skin, &data(), SETTLED);
    let tint = list.iter().find(|sp| sp.tex == selected).unwrap().tint;
    assert_eq!(tint, [29.0 / 255.0, 248.0 / 255.0, 65.0 / 255.0, 1.0]);
    assert_eq!(list.iter().filter(|sp| sp.tex == piano).nth(1).unwrap().tint, tint);
}

#[test]
fn carousel_layout_matches_the_stable_arc_and_pitch() {
    let rows = carousel_layout(3, 2, 2, Selection::new(1), 10_000.0, W768);
    let find = |kind| rows.iter().find(|p| p.kind == kind).copied().unwrap();
    // stable 实机录像反推: the selected row sits at 660px on a 1440px canvas.
    assert!((find(PanelKind::Diff(1)).y * 1440.0 / 768.0 - 660.0).abs() < 0.01);
    // Pitch: 92.8 after a difficulty row, 76.8 after a set row.
    assert!((find(PanelKind::Diff(2)).y - find(PanelKind::Diff(1)).y - 92.8).abs() < 0.01);
    assert!((find(PanelKind::Below(0)).y - find(PanelKind::Diff(2)).y - 92.8).abs() < 0.01);
    assert!((find(PanelKind::Below(1)).y - find(PanelKind::Below(0)).y - 76.8).abs() < 0.01);
    assert!((find(PanelKind::Diff(0)).y - find(PanelKind::Above(0)).y - 76.8).abs() < 0.01);
    // Arc: left edge moves right by 0.1544 per unit from centre; set rows
    // sit 80 units right of difficulty rows.
    for p in &rows {
        let base = match p.kind {
            PanelKind::Diff(_) => c::DIFF_X_FROM_RIGHT,
            _ => c::SET_X_FROM_RIGHT,
        };
        let want = W768 - base + 0.1544 * (p.y - 384.0).abs();
        assert!((p.x - want).abs() < 0.01, "{:?} x {} want {}", p.kind, p.x, want);
    }
    // Stable screenshot check: four expanded rows at 92.76 pitch centred
    // around 384 put thumbnail left edges at 780.3/766.0/751.6/762.5 for a
    // 1364.2-wide screen (thumb = row left + 9).
    let w = 2000.0 / (1126.0 / 768.0);
    for (dy, thumb_left) in [(-196.22, 780.28), (-103.46, 765.95), (-10.70, 751.63), (82.06, 762.54)] {
        let x = w - c::DIFF_X_FROM_RIGHT + c::ARC_SLOPE * f32::abs(dy) + c::THUMB.0;
        assert!((x - thumb_left).abs() < 1.5, "dy {dy}: {x} vs {thumb_left}");
    }
}

#[test]
fn rows_fan_out_from_the_group_on_entry() {
    let early = carousel_layout(3, 0, 0, Selection::new(0), 6.0, W768);
    let ys: Vec<f32> = early.iter().map(|p| p.y).collect();
    assert!(ys.iter().all(|y| (y - c::FOCUS_Y).abs() < 20.0), "entry: rows still bunched: {ys:?}");
}

#[test]
fn row_colours_follow_state() {
    let list = build(&empty_skin(), &data(), SETTLED);
    let bars = bars(&list);
    assert_eq!(bars.len(), 7, "2 above + 3 diffs + 2 below");
    let rgb = |sp: &Sprite| [sp.tint[0] / sp.tint[3], sp.tint[1] / sp.tint[3], sp.tint[2] / sp.tint[3]];
    // Push order: above[1], above[0], diff 0..2, below[0], below[1].
    let [a1, a0, d0, d1, _, b0, _] = bars[..] else { unreachable!() };
    assert!(rgb(d1).iter().all(|v| *v > 0.95), "selected row is white: {:?}", rgb(d1));
    assert!(rgb(d0)[0] < 0.01 && rgb(d0)[2] > 0.9, "sibling row is blue: {:?}", rgb(d0));
    assert!(rgb(a0)[2] > 0.6, "played set is pink: {:?}", rgb(a0));
    assert!(rgb(a1)[2] < 0.4 && rgb(b0)[2] < 0.4, "unplayed sets are orange");
}

#[test]
fn thumbnails_need_the_setting_and_skin_version_2_2() {
    let check = |ini: &'static str, enabled: bool| -> usize {
        let mut skin = skin_with(&[], ini);
        let thumb = skin.add_dynamic("__ss_thumb0__", tiny_skia::Pixmap::new(162, 120).unwrap());
        let mut d = data();
        d.thumbnails = enabled;
        build(&skin, &d, SETTLED).iter().filter(|sp| {
            sp.tex == thumb.slot
                && (sp.dst[2] - c::THUMB.1 * K).abs() < 0.5
                && (sp.dst[3] - c::THUMB.2 * K).abs() < 0.5
        }).count()
    };
    assert_eq!(check("[General]\nVersion: 2.7\n", true), 3, "every expanded row");
    assert_eq!(check("[General]\nVersion: 2.1\n", true), 0, "skins before 2.2 have none");
    assert_eq!(check("[General]\nVersion: 2.7\n", false), 0, "osu! setting off");
}

#[test]
fn cursor_rests_then_moves_to_the_clicked_row() {
    let actions = [Action { time_ms: 2_000.0, row: 2, expanded: true }];
    let counts = (3, 0, 0);
    assert_eq!(cursor_at(1_000.0, 1, &actions, counts, W768), c::CURSOR_REST);
    let arrived = cursor_at(2_000.0, 1, &actions, counts, W768);
    let before = Selection::at(1_999.99, 1, &actions);
    let row = carousel_layout(3, 0, 0, before, 2_000.0, W768)
        .into_iter()
        .find(|p| p.kind == PanelKind::Diff(2))
        .unwrap();
    assert!((arrived.1 - row.y).abs() < 0.01, "arrives on the clicked row");
    let midway = cursor_at(2_000.0 - c::CURSOR_MOVE_MS / 2.0, 1, &actions, counts, W768);
    assert!(midway.0 > c::CURSOR_REST.0 && midway.0 < arrived.0, "moving: {midway:?}");
    assert_eq!(cursor_at(3_000.0, 1, &actions, counts, W768), arrived, "stays after the click");
}

#[test]
fn transition_slides_bars_and_pulls_the_carousel() {
    let skin = skin_with(&[("songselect-top", 64, 32), ("selection-mode", 92, 90)], "");
    let pre = build(&skin, &data(), SETTLED);
    let end = build(&skin, &data(), c::SEGMENT_MS);
    let top = skin.meta(&ElementKind::SongselectTop).unwrap().slot;
    let mode = skin.meta(&ElementKind::SelectionMode).unwrap().slot;
    let y = |list: &[Sprite], slot| list.iter().find(|sp| sp.tex == slot).unwrap().dst[1];
    assert!((y(&pre, top) - y(&end, top) - c::EXIT_SHIFT * K).abs() < 1.0, "top bar slides up");
    assert!((y(&end, mode) - y(&pre, mode) - c::EXIT_SHIFT * K).abs() < 1.0, "bottom bar slides down");
    let min_x = |list: &[Sprite]| bars(list).iter().map(|sp| sp.dst[0]).fold(f32::MAX, f32::min);
    let pull = c::EXIT_CAR_PULL * (1.0 - 0.95f32.powf(c::TRANSITION_MS / 16.667)) * K;
    assert!((min_x(&end) - min_x(&pre) - pull).abs() < 1.0, "carousel pulled right once");
    assert!(bars(&end).iter().all(|sp| sp.tint[3] < 0.01), "carousel faded out");
}

#[test]
fn carousel_slides_in_whole_from_off_screen() {
    let skin = empty_skin();
    let widths = |t| bars(&build(&skin, &data(), t)).iter().map(|sp| sp.dst[2]).collect::<Vec<_>>();
    assert_eq!(widths(20.0), widths(SETTLED), "rows translate, never stretch");
    let first = bars(&build(&skin, &data(), 5.0)).iter().map(|sp| sp.dst[0]).fold(f32::MAX, f32::min);
    assert!(first >= 1920.0, "carousel starts fully off-screen: {first}");
}

#[test]
fn same_scene_time_builds_deep_identical() {
    let skin = skin_with(&[("selection-mode", 92, 90), ("cursor", 32, 32)], "");
    let a = build(&skin, &data(), 2500.0);
    let _ = build(&skin, &data(), 700.0);
    let b = build(&skin, &data(), 2500.0);
    assert_eq!(a.len(), b.len());
    for (sa, sb) in a.iter().zip(&b) {
        assert_eq!((sa.tex, sa.dst, sa.tint, sa.uv), (sb.tex, sb.dst, sb.tint, sb.uv));
    }
}

#[test]
fn new_score_arrow_marks_only_rows_with_an_age() {
    // stable behaviour (from recorded footage): the ring-and-arrow mark sits
    // at (248, J+15)@480 on rows whose score is under 96 hours old (those
    // carry an age text).
    use osr_reply_loader::gpu::songselect_art::new_score_arrow;
    use osr_reply_loader::gpu::songselect_draw::{art, SsScore};
    let mut skin = empty_skin();
    let (_, _, d) = c::LB_ARROW;
    let size = ((d + 2.0 * c::LB_ARROW_MARGIN) * K).round() as u32;
    let slot = skin.add_dynamic(art::NEW_SCORE, new_score_arrow(size, c::LB_ARROW_MARGIN * K, 1.0).unwrap()).slot;
    let score = |age: Option<&str>| SsScore {
        player: "p".into(), score: 1, combo: 1, acc: 100.0, grade: 0, mods: 0, current: false, time_ms: 0, age: age.map(Into::into),
    };
    let data = SsData { scores: vec![score(None), score(Some("20s")), score(None)], ..data() };
    let arrows: Vec<Sprite> = build(&skin, &data, SETTLED).into_iter().filter(|sp| sp.tex == slot).collect();
    assert_eq!(arrows.len(), 1, "only the row with an age gets the mark");
    let (cx, cy, _) = c::LB_ARROW;
    let row_y = c::LB_ROW_Y + c::LB_ROW_SPACING;
    let centre = [arrows[0].dst[0] + arrows[0].dst[2] / 2.0, arrows[0].dst[1] + arrows[0].dst[3] / 2.0];
    assert!((centre[0] - (c::LB_X + cx) * K).abs() < 0.5, "x {centre:?}");
    assert!((centre[1] - (row_y + cy) * K).abs() < 0.5, "y {centre:?}");
    let pm = new_score_arrow(size, c::LB_ARROW_MARGIN * K, 1.0).unwrap();
    let px = |x: u32, y: u32| pm.pixel(x, y).unwrap();
    let mid = size / 2;
    assert_eq!(px(mid, mid).alpha(), 255, "arrow shaft at the centre");
    assert_eq!(px(0, 0).alpha(), 0, "corner stays clear");
}

#[test]
fn info_lines_take_the_mod_colours() {
    // stable behaviour: DT/HT recolour the length/BPM line, HR/EZ the OD/HP
    // line; the other lines stay white.
    let mut skin = empty_skin();
    let slots: Vec<u32> = (0..5)
        .map(|i| skin.add_dynamic(&format!("__ss_info{i}"), tiny_skia::Pixmap::new(4, 4).unwrap()).slot)
        .collect();
    let colours = |data: &SsData| -> Vec<[u8; 3]> {
        let list = build(&skin, data, SETTLED);
        slots.iter().map(|slot| {
            let tint = list.iter().find(|sp| sp.tex == *slot).expect("info line drawn").tint;
            [0, 1, 2].map(|i| (tint[i] / tint[3] * 255.0).round() as u8)
        }).collect()
    };
    const WHITE: [u8; 3] = [255; 3];
    assert_eq!(colours(&data()), [WHITE; 5]);
    let modded = SsData { rate_colour: Some(c::INFO_RAISED), difficulty_colour: Some(c::INFO_LOWERED), ..data() };
    assert_eq!(colours(&modded), [WHITE, WHITE, c::INFO_RAISED, WHITE, c::INFO_LOWERED]);
}
