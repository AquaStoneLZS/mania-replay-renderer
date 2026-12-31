//! GPU draw-list generation acceptance (decision D11).
//!
//! The draw list shares the software renderer's stage and note walks.
//! These tests check the GPU translation, including cap bottom-anchoring,
//! LN body tile phase (viewport clipping must NOT re-anchor it), the four
//! LN head states (completed vanish / dropped head gone), the tail vflip
//! encoding and the transparent-texture skip. Geometry is asserted against
//! the DEFAULT 4K layout (no skin.ini → `ManiaLayout::default_for(4)`):
//! scale 1.5, origin_x 160, stage_x 260, column 0 at x=550px, col_w=45px,
//! hit_y=603px, playfield bottom=720px.

use std::collections::HashSet;

use osr_reply_loader::gpu::{
    build_frame_draw_list, GpuSkin, DISC_MARK, SLOT_STATIC, SLOT_WHITE, GPU_TIER_FULL, GPU_TIER_STATIC,
    GPU_TIER_TAPS, GPU_TIER_WHITE_RECEP,
};
use osr_reply_loader::judge::note_data;
use osr_reply_loader::osu::Beatmap;
use osr_reply_loader::render::FrameParams;
use osr_reply_loader::skin;

fn chart_notes(hit_objects: &str) -> osr_reply_loader::judge::NoteData {
    let text = format!(
        "osu file format v14\n\n[General]\nMode: 3\n\n[Difficulty]\nCircleSize: 4\nOverallDifficulty: 8\n\n[HitObjects]\n{hit_objects}\n"
    );
    let chart = Beatmap::parse(&text).unwrap();
    note_data(&chart).unwrap()
}

fn params(now: f32, pressed: u16) -> FrameParams {
    FrameParams {
        now_ms: now,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    }
}

fn feq(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

/// A probe that finds nothing — every element renders as its fallback
/// colour block, the same deterministic path the CPU pixel tests use.
fn empty_probe() -> impl Fn(&str) -> Option<Vec<u8>> {
    |_| None
}

/// A probe that answers only exact names from the map (plus nothing for
/// skin.ini → default layout).
fn map_probe(map: Vec<(&'static str, Vec<u8>)>) -> impl Fn(&str) -> Option<Vec<u8>> {
    move |rel: &str| map.iter().find(|(k, _)| *k == rel).map(|(_, v)| v.clone())
}

/// Encode a solid-colour RGBA PNG (test-only encoder via the dev-dep).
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

fn build_skin(probe: &dyn Fn(&str) -> Option<Vec<u8>>) -> GpuSkin {
    let loaded = skin::load_with(probe, 4);
    GpuSkin::build(&loaded, probe)
}

#[test]
fn stage_bottom_covers_notes_at_native_size_and_skips_clear_frames() {
    let probe = map_probe(vec![
        ("skin.ini", b"[General]\nAnimationFramerate:2\n[Mania]\nKeys:4\nStageBottom:stage/mask".to_vec()),
        ("stage/mask-0@2x.png", png(80, 800, [0, 0, 0, 255])),
        ("stage/mask-1@2x.png", png(80, 800, [0; 4])),
    ]);
    let loaded = skin::load_with(&probe, 4);
    let mut gpu = GpuSkin::build(&loaded, &probe);
    let mut cpu = osr_reply_loader::render::StageRenderer::with_probe(&loaded, &probe);
    let notes = chart_notes("320,192,600,1,0,0:0:0:0:\n320,192,1100,1,0,0:0:0:0:");
    let empty = HashSet::new();
    let mut list = Vec::new();
    for (now, covered) in [(100.0, true), (600.0, false)] {
        let mut p = params(now, 0);
        p.stage_pan_x = 16.0;
        let frame = cpu.render(&notes, &empty, &empty, &empty, &empty, &empty, &p);
        let tap = |x| frame.pixel(x, 170).unwrap().red();
        assert_eq!(tap(680), if covered { 0 } else { 220 });
        assert_eq!(tap(700), 220);
        build_frame_draw_list(&mut list, &gpu, &notes, &empty, &empty, &empty, &empty, &empty, &p, GPU_TIER_FULL);
        let slot = gpu.meta_anim(&skin::ElementKind::StageBottom, now).unwrap().slot;
        if covered {
            let mask = list.last().unwrap();
            assert_eq!(mask.tex, slot);
            assert_eq!(mask.dst, [634.0, 120.0, 60.0, 600.0]);
            gpu.layout.upside_down = true;
            build_frame_draw_list(&mut list, &gpu, &notes, &empty, &empty, &empty, &empty, &empty, &p, GPU_TIER_FULL);
            assert_eq!(list.last().unwrap().dst, [634.0, 0.0, 60.0, 600.0]);
        } else {
            assert!(list.iter().all(|s| s.tex != slot));
        }
    }
}

#[test]
fn warning_arrow_uses_the_scroll_clock_and_mirrors_its_anchor() {
    let chart = Beatmap::parse("osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\n[TimingPoints]\n0,500,4,2,1,100,1,0\n1000,-50,4,2,1,100,0,0\n[HitObjects]\n64,192,4000,1,0").unwrap();
    let notes = note_data(&chart).unwrap();
    let probe = map_probe(vec![
        ("skin.ini", b"[General]\nVersion:2.4\n[Mania]\nKeys:4\nColumnWidth:15\nWarningArrow:stage/intro".to_vec()),
        ("stage/intro@2x.png", png(64, 32, [255, 255, 255, 255])),
        ("stage/intro-0.png", png(8, 8, [255, 255, 255, 255])),
    ]);
    let mut skin = build_skin(&probe);
    let slot = skin.meta(&skin::ElementKind::WarningArrow).unwrap().slot;
    let render = |skin: &GpuSkin, time| {
        let mut sprites = Vec::new();
        let empty = HashSet::new();
        build_frame_draw_list(&mut sprites, skin, &notes, &empty, &empty, &empty, &empty, &empty, &params(time, 0), GPU_TIER_FULL);
        sprites.into_iter().filter(|sprite| sprite.tex == slot).collect::<Vec<_>>()
    };

    let at_line = render(&skin, 3000.0);
    assert_eq!(at_line.len(), 1);
    assert_eq!(at_line[0].dst, [632.5, 603.0, 15.0, 7.5]);
    let falling = render(&skin, 2900.0);
    assert!(feq(falling[0].dst[1], 435.0)); // 100 ms at 2× SV.
    assert!(render(&skin, 3100.0).is_empty());

    skin.layout.upside_down = true;
    let at_line = render(&skin, 3000.0);
    assert_eq!(at_line[0].dst, [632.5, 109.5, 15.0, 7.5]);
    assert_eq!(at_line[0].uv, [0.0, 1.0, 1.0, 0.0]);
}

#[test]
fn fallback_tap_and_receptor_geometry() {
    // One tap on column 0 at t=1000, viewed 500ms early: the cap's BOTTOM
    // edge sits at head_y = (402 − 500×0.56)×1.5 = 183px.
    let notes = chart_notes("64,192,1000,1,0,0:0:0:0:");
    let skin = build_skin(&empty_probe());
    let p = params(500.0, 0);
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL);

    // static layer + tap cap + 4 receptors.
    assert_eq!(list.len(), 6, "sprite count: {list:?}");
    assert_eq!(list[0].tex, SLOT_STATIC);
    assert!(feq(list[0].dst[2], 1280.0) && feq(list[0].dst[3], 720.0));
    // Tap cap: solid pink block, bottom-anchored at 183, column 0 x=550.
    let cap = &list[1];
    assert_eq!(cap.tex, SLOT_WHITE, "missing texture → white slot + tint");
    assert!(feq(cap.dst[0], 550.0) && feq(cap.dst[1], 138.0)
        && feq(cap.dst[2], 45.0) && feq(cap.dst[3], 45.0), "cap dst: {:?}", cap.dst);
    assert!(feq(cap.dst[1] + cap.dst[3], 183.0), "BOTTOM edge = the hit anchor");
    assert!(feq(cap.tint[0], 220.0 / 255.0) && feq(cap.tint[3], 1.0), "premultiplied pink tint");
    // Receptors: unpressed grey blocks, bottom at the playfield bottom 720.
    for (i, sp) in list[2..6].iter().enumerate() {
        let x = 550.0 + 45.0 * i as f32;
        assert!(feq(sp.dst[0], x) && feq(sp.dst[1], 675.0)
            && feq(sp.dst[2], 45.0) && feq(sp.dst[3], 45.0), "receptor {i}: {:?}", sp.dst);
        assert!(feq(sp.tint[0], 40.0 / 255.0), "unpressed grey");
    }
}

#[test]
fn unequal_taps_share_height_but_keep_column_width_and_bottom_anchor() {
    let notes = chart_notes("64,192,1000,1,0\n192,192,1000,1,0");
    let mut skin = build_skin(&map_probe(vec![
        ("mania-note1.png", png(4, 2, [255; 4])),
        ("mania-note2.png", png(4, 2, [255; 4])),
    ]));
    skin.layout.column_width = vec![40.0, 20.0, 20.0, 40.0];
    let empty = HashSet::new();
    let mut list = Vec::new();
    for (setting, height) in [(None, 15.0), (Some(25.5), 19.125)] {
        skin.layout.width_for_note_height_scale = setting;
        let count = build_frame_draw_list(
            &mut list, &skin, &notes, &empty, &empty, &empty, &empty, &empty, &params(1000.0, 0), GPU_TIER_FULL,
        );
        assert_eq!(count, 2);
        assert_eq!(list[1].dst, [550.0, 603.0 - height, 60.0, height]);
        assert_eq!(list[2].dst, [610.0, 603.0 - height, 30.0, height]);
        assert_eq!(list[3].dst, [550.0, 660.0, 60.0, 60.0]); // Receptor stays square.
    }
}

#[test]
fn missing_and_undecodable_caps_use_the_same_height_for_visibility() {
    let notes = chart_notes("64,192,1000,1,0");
    let mut p = params(1100.0, 0);
    p.scroll_px_per_ms = 1.0; // Bottom at 753, 33 px below the viewport.
    let empty = HashSet::new();
    let mut list = Vec::new();
    for mut skin in [build_skin(&empty_probe()), build_skin(&map_probe(vec![("mania-note1.png", vec![0])]))] {
        skin.layout.column_width = vec![40.0, 20.0, 20.0, 40.0];
        for (setting, height, visible) in [(None, 30.0, 0), (Some(24.0), 36.0, 1)] {
            skin.layout.width_for_note_height_scale = setting;
            let count = build_frame_draw_list(
                &mut list, &skin, &notes, &empty, &empty, &empty, &empty, &empty, &p, GPU_TIER_FULL,
            );
            assert_eq!(count, visible);
            assert_eq!(list[1].tex, SLOT_WHITE);
            assert_eq!(list[1].dst, [550.0, 753.0 - height, 60.0, height]);
        }
    }
}

/// 轨道平移：pan 以 osu 单位整体平移列几何（受体/note x 全体
/// +pan×scale，Y 不动）；皮肤模式（centered=false）pan 被忽略——
/// ColumnStart 权威。CPU 像素侧对应断言在 tests/render.rs。
#[test]
fn stage_pan_shifts_column_geometry() {
    let notes = chart_notes("64,192,1000,1,0,0:0:0:0:");
    let skin = build_skin(&empty_probe());
    let mut p = params(500.0, 0);
    p.stage_pan_x = 64.0;
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL);
    // 默认 4K 基线：列 0 = 550px；+64u ⇒ +96px（scale 1.5）。
    let cap = &list[1];
    assert!(feq(cap.dst[0], 550.0 + 96.0), "pan 平移 tap cap: {:?}", cap.dst);
    assert!(feq(cap.dst[1] + cap.dst[3], 183.0), "pan 不动 Y: {:?}", cap.dst);
    for (i, sp) in list[2..6].iter().enumerate() {
        let x = 550.0 + 96.0 + 45.0 * i as f32;
        assert!(feq(sp.dst[0], x), "pan 平移受体 {i}: {:?}", sp.dst);
    }

    // 皮肤模式：pan 不参与（与 pan=0 的列 x 全同）。
    let mut p_skin = params(500.0, 0);
    p_skin.stage_centered = false;
    let mut skin0 = Vec::new();
    build_frame_draw_list(&mut skin0, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &p_skin, GPU_TIER_FULL);
    p_skin.stage_pan_x = 64.0;
    let mut skin64 = Vec::new();
    build_frame_draw_list(&mut skin64, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &p_skin, GPU_TIER_FULL);
    // 皮肤模式列 x = column_start×scale（屏幕空间直用）：默认布局
    // ColumnStart 136 → 136×1.5 = 204px。
    assert!(feq(skin0[1].dst[0], 204.0), "skin-mode cap x: {:?}", skin0[1].dst);
    let xs = |l: &Vec<osr_reply_loader::gpu::Sprite>| -> Vec<f32> {
        l.iter().map(|sp| sp.dst[0]).collect()
    };
    assert_eq!(xs(&skin0), xs(&skin64), "皮肤模式 pan 必须被忽略");
}

#[test]
fn client_hold_and_perfect_animations_keep_the_static_results_label() {
    use skin::ElementKind::{Hit300g, NoteBody, RankingHit};

    let probe = |name: &str| {
        let stem = name.strip_suffix("@2x.png")?;
        let (width, count, index) = if let Some(i) = stem.strip_prefix("mania-note1l-") {
            (8, 6, i)
        } else {
            (12, 2, stem.strip_prefix("mania-hit300g-")?)
        };
        let frame: u32 = index.parse().ok()?;
        (frame < count).then(|| png(width + frame, 4, [255; 4]))
    };
    let loaded = skin::load_with(&probe, 4);
    let result = RankingHit { judgement: 0 };
    assert_eq!(loaded.path_of(&result), loaded.path_of(&Hit300g));
    let gpu = GpuSkin::build(&loaded, &probe);
    for (kind, step, width, count) in [(NoteBody { column: 0 }, 30.0, 8u32, 6u32), (Hit300g, 50.0, 12, 2)] {
        for i in 0..=count {
            let frame = gpu.meta_anim(&kind, i as f32 * step).unwrap();
            assert!(frame.is2x && frame.decoded);
            assert_eq!(frame.w, width + i % count);
        }
    }
    assert_eq!(gpu.meta(&result).unwrap().w, 12);
}

#[test]
fn held_ln_body_tiles_anchor_to_true_top() {
    // 500ms LN held at the line; body texture 8×4 → tile_h = 45×0.5 = 22.5px.
    // head_y clamps at 603, tail_y = 351 → true_top = 351, clip window
    // [351, 581.5] (head_up = 45/2 − 1 since the missing head "covers").
    let body_png = png(8, 4, [200, 60, 60, 255]);
    let skin = build_skin(&map_probe(vec![("mania-note1l.png", body_png)]));
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");

    let mut hidden = HashSet::new();
    let mut held = HashSet::new();
    hidden.insert((0usize, 0usize));
    held.insert((0usize, 0usize));
    let p = params(3200.0, 0b0001);
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL);

    // static + 11 body tiles (230.5 / 22.5 → 11, last clipped) + head cap
    // + 4 receptors. No tail cap (tail texture missing → no cap at all).
    assert_eq!(list.len(), 1 + 11 + 1 + 4, "sprite count: {}", list.len());
    let tile_h = 22.5_f32;
    let true_top = 351.0_f32;
    for (i, sp) in list[1..12].iter().enumerate() {
        assert!(sp.tex != SLOT_WHITE, "body tiles are textured");
        // Tile tops advance by exactly one tile height, phase-locked to
        // the UNCLIPPED tail end.
        let top = 351.0 + tile_h * i as f32;
        assert!(feq(sp.dst[1], top), "tile {i} top: {} vs {top}", sp.dst[1]);
        assert!(feq((top - true_top) % tile_h, 0.0), "tile {i} phase off true_top");
        assert!(sp.dst[1] >= 351.0 - 0.001);
    }
    // Last tile is clipped at the body bottom: 581.5 − 576 = 5.5px tall.
    let last = &list[11];
    assert!(feq(last.dst[3], 5.5), "clipped last tile: {}", last.dst[3]);
    assert!(feq(last.uv[1], 0.0) && feq(last.uv[3], 5.5 / tile_h), "proportional src map");
    // Head cap (fallback pink) pinned at the line: bottom = 603.
    let head = &list[12];
    assert!(feq(head.dst[1] + head.dst[3], 603.0), "held head pinned at hit line");
}

#[test]
fn viewport_clip_never_reanchors_tile_phase() {
    // A 3s LN with the tail far above the screen (true_top < 0): the tile
    // pattern must stay anchored to the UNCLIPPED tail position.
    let body_png = png(8, 4, [200, 60, 60, 255]);
    let skin = build_skin(&map_probe(vec![("mania-note1l.png", body_png)]));
    let notes = chart_notes("64,192,3000,128,0,6000:0:0:0:");
    let tile_h = 22.5_f32;

    // now=5200 → tail_y = (402 − 800×0.56)×1.5 = −69 (off-screen top).
    // The head cap (free-fallen below the canvas, white slot) sits between
    // the body tiles and the receptors — phase-check only the textured
    // body sprites.
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(5200.0, 0), GPU_TIER_FULL);
    assert!(list.len() > 6, "body tiles exist: {}", list.len());
    for sp in &list[1..list.len() - 4] {
        if sp.tex == SLOT_WHITE {
            continue; // the head cap, not a body tile
        }
        let tile_top = sp.dst[1] - sp.uv[1] * tile_h; // unclipped tile top
        assert!(feq((tile_top - (-69.0)) % tile_h, 0.0),
            "tile phase must follow the off-screen tail, not the clip edge: {:?}", sp);
    }
    // ...and 100ms later (true_top = +15, tail back on screen) the phase
    // advanced by exactly the scroll delta — no re-rooting at the edge.
    let mut list2 = Vec::new();
    build_frame_draw_list(&mut list2, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(5300.0, 0), GPU_TIER_FULL);
    for sp in &list2[1..list2.len() - 4] {
        if sp.tex == SLOT_WHITE {
            continue;
        }
        let tile_top = sp.dst[1] - sp.uv[1] * tile_h;
        assert!(feq((tile_top - 15.0) % tile_h, 0.0), "phase follows tail: {:?}", sp);
    }
}

#[test]
fn completed_ln_vanishes_entirely() {
    // Head hit, tail past the line, no latching state → the whole LN is
    // gone (stable: "hit then GONE"); only the stage + receptors remain.
    let skin = build_skin(&empty_probe());
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize));
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &hidden, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3600.0, 0), GPU_TIER_FULL);
    assert_eq!(list.len(), 5, "static + 4 receptors only: {list:?}");
}

#[test]
fn dropped_ln_keeps_body_but_head_is_gone() {
    // Released hold: head sprite never returns; body + tail keep falling.
    // no texture → one purple solid body; head cap must be absent.
    let skin = build_skin(&empty_probe());
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut hidden = HashSet::new();
    let mut dropped = HashSet::new();
    hidden.insert((0usize, 0usize));
    dropped.insert((0usize, 0usize));
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &hidden, &HashSet::new(), &HashSet::new(), &dropped, &HashSet::new(), &params(3300.0, 0), GPU_TIER_FULL);
    // static + body solid + 4 receptors; NO head cap.
    assert_eq!(list.len(), 6, "sprite count: {list:?}");
    let body = &list[1];
    assert!(feq(body.dst[1], 435.0) && feq(body.dst[3], 285.0),
        "body spans tail_y 435 → canvas bottom (head at 855 clipped): {:?}", body.dst);
    // miss 灰化：断连（dropped）= stable hold break 变灰——DarkGray 乘。fallback
    // 块走 u8 量化路径（(c×169/255) as u8 → 79/255 等）。
    let k = 169.0 / 255.0;
    let q = |c: u8| -> f32 { ((c as f32 * k) as u8) as f32 / 255.0 };
    assert!(feq(body.tint[0], q(120)) && feq(body.tint[1], q(60))
        && feq(body.tint[2], q(200)),
        "灰化 purple body fallback: {:?}", body.tint);
}

#[test]
fn tail_cap_vflip_encoded_in_uv() {
    // Decodable tail texture → tail cap drawn with v0/v1 swapped (pure Y
    // mirror, X preserved — stable's flip semantics), bottom-anchored at
    // tail_y, and the seam reach-under shifts the body window up.
    let tail_png = png(4, 2, [90, 200, 220, 255]);
    let skin = build_skin(&map_probe(vec![("mania-note1t.png", tail_png)]));
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut hidden = HashSet::new();
    let mut held = HashSet::new();
    hidden.insert((0usize, 0usize));
    held.insert((0usize, 0usize));
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3200.0, 0b0001), GPU_TIER_FULL);

    let tail_cap_h = 45.0 * 0.5; // 4×2 texture at col_w 45 → 22.5px
    let tail_y = 351.0_f32;
    let tail = list.iter().find(|sp| sp.uv == [0.0, 1.0, 1.0, 0.0])
        .expect("exactly the tail cap carries the vflip uv");
    assert!(feq(tail.dst[0], 550.0) && feq(tail.dst[1], tail_y - tail_cap_h)
        && feq(tail.dst[3], tail_cap_h), "tail cap dst: {:?}", tail.dst);
    // Seam: body reaches half a cap + 1px into the covering tail cap.
    let body = &list[1];
    assert!(feq(body.dst[1], tail_y - (tail_cap_h / 2.0 + 1.0)),
        "body top reaches under the covering tail: {}", body.dst[1]);
}

#[test]
fn hold_caps_set_seams_without_rescaling_body_tiles() {
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let empty = HashSet::new();
    let missed = HashSet::from([(0, 0)]);
    let mut list = Vec::new();
    // At a 30 px height reference, the 24x1 tail falls below the 2 px
    // seam threshold even though the column itself is 60 px wide.
    for (width, alpha, tail_height, top) in [(4, 255, 7.5, 178.25), (24, 255, 1.25, 183.0), (4, 0, 0.0, 183.0)] {
        let mut skin = build_skin(&map_probe(vec![
            ("mania-note1h.png", png(4, 2, [255; 4])),
            ("mania-note1t.png", png(width, 1, [255, 255, 255, alpha])),
            ("mania-note1l.png", png(8, 4, [255; 4])),
        ]));
        skin.layout.column_width = vec![40.0, 20.0, 20.0, 40.0];
        build_frame_draw_list(
            &mut list, &skin, &notes, &empty, &empty, &empty, &empty, &missed, &params(3000.0, 0), GPU_TIER_FULL,
        );
        let head = &list[list.len() - 5];
        assert_eq!(head.dst, [550.0, 588.0, 60.0, 15.0]);
        let tail = list.iter().find(|s| s.uv == [0.0, 1.0, 1.0, 0.0]);
        assert_eq!(tail.is_some(), alpha != 0);
        if let Some(tail) = tail {
            assert_eq!(tail.dst, [550.0, 183.0 - tail_height, 60.0, tail_height]);
            assert_eq!(tail.tint, head.tint);
        }
        assert!(feq(head.tint[0], 169.0 / 255.0));
        let body = skin.meta(&skin::ElementKind::NoteBody { column: 0 }).unwrap();
        let mut tiles = list.iter().filter(|s| s.tex == body.slot);
        assert_eq!(tiles.next().unwrap().dst[1], top);
        assert_eq!(tiles.next().unwrap().dst[2..], [60.0, 30.0]);
        let last = tiles.next_back().unwrap();
        assert_eq!(last.dst[1] + last.dst[3], 596.5);
    }
}

#[test]
fn overflowing_height_skips_caps_and_keeps_the_body_at_its_anchors() {
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let empty = HashSet::new();
    let mut list = Vec::new();
    let mut skin = build_skin(&map_probe(vec![("mania-note1t.png", png(1, 2, [255; 4]))]));
    skin.layout.width_for_note_height_scale = Some(f32::MAX);
    let count = build_frame_draw_list(
        &mut list, &skin, &notes, &empty, &empty, &empty, &empty, &empty, &params(3000.0, 0), GPU_TIER_FULL,
    );
    assert_eq!(count, 1);
    assert_eq!(list[1].dst, [550.0, 183.0, 45.0, 420.0]);
    assert!(list.iter().all(|s| s.dst.iter().all(|v| v.is_finite())));
}

#[test]
fn transparent_body_texture_paints_nothing() {
    // 投皮 defence: a fully transparent body texture skips the whole body
    // (opaque_ratio 0), head/tail/receptors unaffected.
    let blank = png(8, 4, [0, 0, 0, 0]);
    let probe = map_probe(vec![("mania-note1l.png", blank)]);
    let skin = build_skin(&probe);
    let meta = skin.meta(&osr_reply_loader::skin::ElementKind::NoteBody { column: 0 }).unwrap();
    assert!(!meta.paints_any, "no pixel with alpha > 0 → the CPU predicate is false");
    assert!(meta.opaque_ratio <= 0.0, "and opaque_ratio 0 gates the body");
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut hidden = HashSet::new();
    let mut held = HashSet::new();
    hidden.insert((0usize, 0usize));
    held.insert((0usize, 0usize));
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3200.0, 0b0001), GPU_TIER_FULL);
    // static + head cap + 4 receptors; zero body sprites.
    assert_eq!(list.len(), 6, "transparent body skipped: {list:?}");
}

#[test]
fn tiff_body_uploads_with_legacy_and_tiff_filenames() {
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 4, image::Rgba([128, 64, 32, 128]))
        .write_to(&mut encoded, image::ImageFormat::Tiff)
        .unwrap();

    for (name, is2x) in [
        ("mania-note1l.png", false),
        ("mania-note1l.tif", false),
        ("mania-note1l@2x.tiff", true),
    ] {
        let skin = build_skin(&map_probe(vec![(name, encoded.get_ref().clone())]));
        let body = skin.meta(&skin::ElementKind::NoteBody { column: 0 }).unwrap();
        assert!(body.decoded, "{name}");
        assert_eq!(body.is2x, is2x, "{name}");
        let (_, pixels) = skin.uploads().iter()
            .find(|(slot, ..)| *slot == body.slot)
            .unwrap();
        assert_eq!((pixels.width(), pixels.height()), (8, 4));
        assert_eq!(&pixels.data()[..4], &[64, 32, 16, 128]);
    }
}

#[test]
fn undecodable_body_draws_the_fallback_without_using_its_texture_slot() {
    let skin = build_skin(&map_probe(vec![("mania-note1l.png", b"invalid image".to_vec())]));
    let body = skin.meta(&skin::ElementKind::NoteBody { column: 0 }).unwrap();
    assert!(!body.decoded);
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut sprites = Vec::new();
    let empty = HashSet::new();
    build_frame_draw_list(&mut sprites, &skin, &notes, &empty, &empty, &empty, &empty, &empty, &params(3200.0, 0), GPU_TIER_FULL);
    assert!(sprites.iter().all(|sprite| sprite.tex != body.slot));
    assert_eq!(sprites[1].tex, SLOT_WHITE);
    assert_eq!(sprites[1].tint, [120.0 / 255.0, 60.0 / 255.0, 200.0 / 255.0, 1.0]);
}

#[test]
fn tier0_draws_only_the_static_layer() {
    // Bisection tier 0 (surface/present/texture-chain probe): one
    // full-screen static sprite — taps and receptors suppressed.
    let notes = chart_notes("64,192,1000,1,0,0:0:0:0:");
    let skin = build_skin(&empty_probe());
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(500.0, 0), GPU_TIER_STATIC);
    assert_eq!(list.len(), 1, "static only: {list:?}");
    assert_eq!(list[0].tex, SLOT_STATIC);
    assert!(feq(list[0].dst[2], 1280.0) && feq(list[0].dst[3], 720.0));
}

#[test]
fn tier1_white_receptors_at_fixed_geometry() {
    // Bisection tier 1 (geometry/instancing/blend probe): static + one
    // OPAQUE WHITE sprite per receptor at the fixed receptor geometry —
    // no skin lookup, no notes.
    let notes = chart_notes("64,192,1000,1,0,0:0:0:0:");
    let skin = build_skin(&empty_probe());
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(500.0, 0), GPU_TIER_WHITE_RECEP);
    assert_eq!(list.len(), 5, "static + 4 white receptors: {list:?}");
    assert_eq!(list[0].tex, SLOT_STATIC);
    for (i, sp) in list[1..5].iter().enumerate() {
        assert_eq!(sp.tex, SLOT_WHITE, "receptor {i} on the white slot");
        let x = 550.0 + 45.0 * i as f32;
        assert!(feq(sp.dst[0], x) && feq(sp.dst[1], 675.0)
            && feq(sp.dst[2], 45.0) && feq(sp.dst[3], 45.0), "receptor {i}: {:?}", sp.dst);
        assert_eq!(sp.tint, [1.0, 1.0, 1.0, 1.0], "opaque white tint");
    }
}

#[test]
fn tier2_keeps_tap_path_but_drops_ln() {
    // Bisection tier 2 (texture upload/bind probe): a held LN must
    // contribute NOTHING (body/tail/head caps all stay out), so
    // "tier2 lit, tier3 black" pins the LN path; tier 3 restores it.
    let body_png = png(8, 4, [200, 60, 60, 255]);
    let skin = build_skin(&map_probe(vec![("mania-note1l.png", body_png)]));
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut hidden = HashSet::new();
    let mut held = HashSet::new();
    hidden.insert((0usize, 0usize));
    held.insert((0usize, 0usize));
    let p = params(3200.0, 0b0001);
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_TAPS);
    // static + 4 receptors; the held LN's 11 body tiles + head cap are out.
    assert_eq!(list.len(), 5, "no LN sprites at tier 2: {list:?}");
    let mut full = Vec::new();
    build_frame_draw_list(&mut full, &skin, &notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL);
    assert!(full.len() > list.len(), "tier 3 restores the LN path: {} vs {}", full.len(), list.len());
}

#[test]
fn keys_under_notes_draws_receptors_before_notes() {
    // wiki `KeysUnderNotes: 1` — "Should the keys be covered by notes when
    // passing them?" → receptors enter the list BEFORE the note walk
    // (painter's order), notes cover them while passing. Default 0 keeps
    // them last: every other test here (e.g.
    // fallback_tap_and_receptor_geometry) pins that side, with identical
    // geometry.
    let ini = b"[Mania]\nKeys: 4\nKeysUnderNotes: 1\n".to_vec();
    let skin = build_skin(&map_probe(vec![("skin.ini", ini)]));
    let notes = chart_notes("64,192,1000,1,0,0:0:0:0:");
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(500.0, 0), GPU_TIER_FULL);

    // static + 4 receptors + tap cap: receptors precede the note.
    assert_eq!(list.len(), 6, "sprite count: {list:?}");
    assert_eq!(list[0].tex, SLOT_STATIC);
    for sp in &list[1..5] {
        assert!(feq(sp.dst[1] + sp.dst[3], 720.0), "receptor bottom: {:?}", sp.dst);
    }
    // The tap cap comes last, bottom-anchored at 183 as in the default test.
    let cap = &list[5];
    assert!(feq(cap.dst[1] + cap.dst[3], 183.0), "tap cap after receptors: {:?}", cap.dst);
}

#[test]
fn sv_teleport_red_line_places_notes_correctly() {
    // Regression (GPU/CPU divergence): a 1E-61-style teleport red line
    // makes the ABSOLUTE cumulative distance ~1e61 — a drawlist that
    // subtracts absolute distances washes the delta to ~0 and pins every
    // note to the judgement line (the CPU path walks segments via
    // dist_between; this test pins the GPU path to the same semantics).
    // Chart: uniform 120 BPM, teleport red (beat 1E-61) at t=2000, view
    // at now=3000. A tap at t=3500 (past the teleport, Δt=+500ms) must
    // sit ABOVE the line: y_units = 402 − 500×0.56 = 122 → y = 183.
    let text = "osu file format v14

[General]
Mode: 3

[TimingPoints]
0,500,4,1,0,50,1,0
2000,1E-61,4,1,0,50,1,0
2010,500,4,1,0,50,1,0

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,3500,1,0,0:0:0:0:
";
    let chart = Beatmap::parse(text).unwrap();
    let notes = note_data(&chart).unwrap();
    let skin = build_skin(&empty_probe());
    let mut list = Vec::new();
    build_frame_draw_list(
        &mut list,
        &skin,
        &notes,
        &HashSet::new(),
        &HashSet::new(),
        &HashSet::new(),
        &HashSet::new(), &HashSet::new(),
        &params(3000.0, 0),
        GPU_TIER_FULL,
    );
    // static + teleport-era tap cap + 4 receptors (receptors last: no
    // KeysUnderNotes in the default layout).
    let cap = list
        .iter()
        .find(|sp| sp.tex == SLOT_WHITE && (sp.dst[1] + sp.dst[3] - 183.0).abs() < 1.0)
        .expect("tap cap at the linear-model position past the teleport");
    assert!(feq(cap.dst[0], 550.0), "column 0: {:?}", cap.dst);
}

/// CPU/GPU one-clock acceptance: the GPU note sprite must switch texture
/// slots on the SAME frame schedule the CPU pixel test asserts
/// (floor(now / frame_length)). Frames are identified by their distinct
/// pixel sizes in the upload list, so the expectation does not depend on
/// the anim lookup under test.
#[test]
fn animated_note_switches_slots_on_the_shared_clock() {
    let notes = chart_notes("64,192,1000,1,0,0:0:0:0:");
    let probe = map_probe(vec![
        ("skin.ini", b"[Mania]\nKeys: 4\n".to_vec()),
        ("mania-note1-0.png", png(8, 8, [255, 0, 0, 255])),
        ("mania-note1-1.png", png(8, 16, [0, 0, 255, 255])),
    ]);
    let skin = build_skin(&probe);
    let uploads = skin.uploads();
    let slot_of = |w: u32, h: u32| {
        uploads
            .iter()
            .find(|(_, pm)| pm.width() == w && pm.height() == h)
            .map(|(s, _)| *s)
            .unwrap()
    };
    let frame0 = slot_of(8, 8);
    let frame1 = slot_of(8, 16);
    assert_ne!(frame0, frame1);

    // The tap cap is the only sprite on a real texture slot (receptors are
    // undecoded → white slot, static layer → SLOT_STATIC).
    let cap_slot = |list: &Vec<osr_reply_loader::gpu::Sprite>| {
        list.iter()
            .find(|sp| sp.tex != SLOT_STATIC && sp.tex != SLOT_WHITE)
            .map(|sp| sp.tex)
            .unwrap()
    };
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(450.0, 0), GPU_TIER_FULL);
    assert_eq!(cap_slot(&list), frame0, "GPU shows frame 0 at t<500ms (CPU shows red)");

    list.clear();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(600.0, 0), GPU_TIER_FULL);
    assert_eq!(cap_slot(&list), frame1, "GPU switches to frame 1 on the shared clock");
}

/// Light sprites carry their blend modes: the stage light rides
/// Multiplicative while its key is down, the lightingN flash rides
/// Additive inside the 200ms window, and everything reverts to Normal
/// once the window closes. Same no-fallback rule: undecoded lights push
/// nothing.
#[test]
fn light_sprites_carry_their_blend_modes() {
    use osr_reply_loader::gpu::SpriteBlend;
    use osr_reply_loader::render::NO_HIT;

    let notes = chart_notes("192,192,3000,128,0,3500:0:0:0:");
    let probe = map_probe(vec![
        ("skin.ini", b"[Mania]\nKeys: 4\n".to_vec()),
        ("mania-stage-light-0.png", png(8, 8, [64, 64, 64, 255])),
        ("lightingn-0.png", png(8, 8, [0, 255, 0, 255])),
    ]);
    let skin = build_skin(&probe);

    let mut p = params(2000.0, 0b0001);
    p.hit_elapsed_ms = vec![NO_HIT, 40.0, NO_HIT, NO_HIT];
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL);
    // Stage light on the pressed column: full column height, multiplicative.
    assert!(
        list.iter()
            .any(|sp| sp.mode == SpriteBlend::Multiplicative && feq(sp.dst[3], 7.5)),
        "stage light sprite present (texture-native band on LightPosition): {list:?}"
    );
    // Hit flash on col1: additive.
    assert!(list.iter().any(|sp| sp.mode == SpriteBlend::Additive), "flash sprite present");

    // Window closed + key up: everything is normal-blend again.
    p.hit_elapsed_ms = vec![NO_HIT; 4];
    p.pressed = 0;
    list.clear();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL);
    assert!(list.iter().all(|sp| sp.mode == SpriteBlend::Normal), "no lights outside their triggers");
}

/// Light fades on the GPU side (pitfall §10: fades are a new behaviour
/// domain — both implementations get their own regression). Released
/// stage light (half alpha + half height, bottom on LightPosition), held
/// lightingL (fade-in done), fading-out lightingL on another column
/// (alpha 1/2): presence, mode, tint and geometry.
#[test]
fn light_fades_reach_the_gpu_draw_list() {
    use osr_reply_loader::gpu::SpriteBlend;
    use osr_reply_loader::render::{LightFx, NO_HIT};

    let notes = chart_notes("192,192,3000,128,0,3500:0:0:0:");
    let probe = map_probe(vec![
        ("skin.ini", b"[Mania]\nKeys: 4\n".to_vec()),
        ("mania-stage-light-0.png", png(8, 8, [64, 64, 64, 255])),
        ("lightingl-0.png", png(8, 8, [0, 255, 0, 255])),
    ]);
    let skin = build_skin(&probe);
    let mut p = params(3200.0, 0);
    p.hit_elapsed_ms = vec![NO_HIT; 4];
    p.light_fx = LightFx {
        since_hold_start_ms: vec![NO_HIT, 200.0, 100.0, NO_HIT],
        since_hold_release_ms: vec![NO_HIT, NO_HIT, 60.0, NO_HIT],
        since_key_release_ms: vec![125.0, NO_HIT, NO_HIT, NO_HIT],
    };
    let mut held = HashSet::new();
    held.insert((0usize, 1usize));
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &held, &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL);

    // Released stage light on col0: alpha .5, height 7.5×.5 = 3.75, bottom
    // on LightPosition 413u → 619.5px.
    let sl = list
        .iter()
        .find(|sp| sp.mode == SpriteBlend::Multiplicative)
        .unwrap();
    assert!(
        feq(sl.tint[0], 0.5) && feq(sl.dst[3], 3.75) && feq(sl.dst[1] + sl.dst[3], 619.5),
        "stage light fade sprite: {sl:?}"
    );
    // Two additive sprites: col1 held (α=1) and col2 fading out (α=.5),
    // both texture-sized (8px → 5 units → 7.5px).
    let adds: Vec<_> = list
        .iter()
        .filter(|sp| sp.mode == SpriteBlend::Additive)
        .collect();
    assert_eq!(adds.len(), 2, "held + fading-out lightingL: {list:?}");
    assert!(feq(adds[0].tint[0], 1.0) && feq(adds[0].dst[2], 7.5), "held glow: {:?}", adds[0]);
    assert!(feq(adds[1].tint[0], 0.5), "fade-out glow at half alpha: {:?}", adds[1]);
}

#[test]
fn held_tail_clips_at_the_head_centre_without_rescaling_or_losing_the_flip() {
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let empty = HashSet::new();
    let hit = HashSet::from([(0, 0)]);
    for flipped in [false, true] {
        let mut skin = build_skin(&map_probe(vec![
            ("mania-note1h.png", png(4, 4, [255; 4])),
            ("mania-note1t.png", png(4, 4, [255; 4])),
        ]));
        skin.layout.note_tail_flipped = flipped;
        let slot = skin.meta(&skin::ElementKind::NoteTail { column: 0 }).unwrap().slot;
        let tail = |now, held| {
            let mut list = Vec::new();
            build_frame_draw_list(
                &mut list, &skin, &notes, &hit, if held { &hit } else { &empty },
                &empty, &empty, &empty, &params(now, u16::from(held)), GPU_TIER_FULL,
            );
            list.into_iter().find(|s| s.tex == slot)
        };
        for (now, held) in [(3490.0, true), (3490.0, false), (3500.0, true), (3510.0, true)] {
            let sp = tail(now, held).unwrap();
            let top = 603.0 - (3500.0_f32 - now).max(0.0) * 0.84 - 45.0;
            assert!(feq(sp.dst[1], top));
            assert!(feq(sp.dst[1] + sp.dst[3], 603.0 - 22.5));
            assert_eq!(sp.uv[1], if flipped { 1.0 } else { 0.0 });
            assert!(feq((sp.uv[3] - sp.uv[1]).abs() * 45.0, sp.dst[3]));
        }
        assert!(tail(3500.0, false).is_none());
    }
}

/// overhold（按住拖过尾）时判定线吃掉 LN——尾 cap 底边钉在判定
/// 线（603px），而非继续下坠（无钳位时 = (402+56)×1.5 = 687px）。CPU 像素
/// 断言在此夹具下被 fallback receptor 覆盖不可分辨，几何断言是决定性手
/// 段；CPU/GPU 钳位代码逐字镜像（pitfall §10）。
#[test]
fn overhold_pins_the_tail_cap_at_the_line() {
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let skin = build_skin(&empty_probe());
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize));
    let mut held = HashSet::new();
    held.insert((0usize, 0usize));

    let mut p = params(3600.0, 0b0001);
    let mut list = Vec::new();
    build_frame_draw_list(&mut list, &skin, &notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL);
    // 钳位生效：存在底边 = 603（判定线）的 cap 精灵；不存在底边 = 687
    // （未钳位坠点）的精灵。
    let bottoms: Vec<_> = list.iter().map(|sp| sp.dst[1] + sp.dst[3]).collect();
    assert!(
        bottoms.iter().any(|b| feq(*b, 603.0)),
        "pinned cap at the line: {bottoms:?}"
    );
    assert!(
        !bottoms.iter().any(|b| feq(*b, 687.0)),
        "tail cap must not fall past the line while held: {bottoms:?}"
    );
}

/// hub HUD：分数 8 位右对齐、判定显示 220ms 生命周期、血条竖置
/// 旋转裁剪、acc 链与进度盘段数——精灵级几何/纹理断言。
#[test]
fn hub_hud_reaches_the_draw_list() {
    use osr_reply_loader::hub::HubSnapshot;
    use osr_reply_loader::gpu::{Sprite, SpriteBlend};
    use osr_reply_loader::render::NO_HIT;

    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut files: Vec<(&'static str, Vec<u8>)> = vec![(
        "skin.ini",
        b"[Mania]\nKeys: 4\nScorePosition: 300\nComboPosition: 111\n".to_vec(),
    )];
    for d in 0..10 {
        files.push((
            match d {
                0 => "score-0.png",
                1 => "score-1.png",
                2 => "score-2.png",
                3 => "score-3.png",
                4 => "score-4.png",
                5 => "score-5.png",
                6 => "score-6.png",
                7 => "score-7.png",
                8 => "score-8.png",
                _ => "score-9.png",
            },
            png(10, 20, [200, 200, 200, 255]),
        ));
    }
    // 夹具刻意非 35 高：防止 score_row_h 硬编码回退与贴图推导巧合同值
    //（score_row_h 的遮蔽回归正是靠这一高度差暴露的）。
    files.push(("score-percent.png", png(100, 8, [255, 0, 255, 255])));
    files.push(("mania-hit300g.png", png(20, 20, [255, 0, 0, 255])));
    files.push(("scorebar-bg.png", png(40, 8, [30, 30, 30, 255])));
    files.push(("scorebar-colour-0.png", png(40, 8, [0, 200, 0, 255])));
    let probe = map_probe(files);
    let skin = build_skin(&probe);

    let mut p = params(3600.0, 0);
    p.hit_elapsed_ms = vec![NO_HIT; 4];
    p.hub = Some(HubSnapshot {
        score: 12_345_678.0,
        combo: 12,
        max_combo: 12,
        acc: 0.9877,
        hp: 0.5,
        counts: [0; 6],
        judgement: Some((0, 30.0)),
        display: None,
        first_hit_ms: 0.0,
        last_hit_ms: 0.0,
        mod_icons: Vec::new(),
        gameplay_elapsed_ms: 0.0,
        progress_bar: Default::default(),
    });
    let mut list = Vec::new();
    build_frame_draw_list(
        &mut list, &skin, &notes, &HashSet::new(), &HashSet::new(), &HashSet::new(),
        &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL,
    );

    // 分数：8 位、盒顶 0（贴图自带顶空）、右缘 1268.5（=1280−11.5）、
    // 每位盒 9.0×18.0。公式：字体 = 1x 贴图 × k × (canvas_h/768)。
    let font_px = 720.0 / 768.0;
    let digit_h = 20.0 * 0.96 * font_px;
    let digit_w = 10.0 * 0.96 * font_px;
    let score_digits: Vec<_> = list
        .iter()
        .filter(|sp| sp.mode == SpriteBlend::Normal && feq(sp.dst[3], digit_h) && feq(sp.dst[1], 0.0))
        .collect();
    assert_eq!(score_digits.len(), 8, "8 位前导零: {list:?}");
    let rightmost = score_digits
        .iter()
        .map(|sp| sp.dst[0] + sp.dst[2])
        .fold(0.0f32, f32::max);
    assert!(
        feq(rightmost, 1268.5),
        "右对齐屏幕右缘-11.5: rightmost={rightmost}, digits={score_digits:?}"
    );

    // acc 行：行顶 = 0 + 分数行高(贴图 20×0.96×font_px) + 行距 4.5——钉住
    // score_row_h 走贴图真实高度（score_row_h 若硬编码会在此失配）；percent 垫片按 acc
    // 缩放、右缘贴分数锚，acc 链整体左移垫片宽。
    let acc_row_top = digit_h + 4.5;
    let acc_digit_h = 20.0 * 0.576 * font_px;
    let acc_digits: Vec<_> = list
        .iter()
        .filter(|sp| sp.mode == SpriteBlend::Normal && feq(sp.dst[3], acc_digit_h))
        .collect();
    assert!(
        !acc_digits.is_empty()
            && acc_digits.iter().all(|sp| feq(sp.dst[1], acc_row_top)),
        "acc 行顶 = 分数行高+行距: top={acc_row_top}, acc={acc_digits:?}"
    );
    let pct_w = 100.0 * 0.576 * font_px;
    let pct = list
        .iter()
        .find(|sp| feq(sp.dst[2], pct_w))
        .expect("percent 垫片精灵");
    assert!(
        feq(pct.dst[0] + pct.dst[2], 1268.5) && feq(pct.dst[1], acc_row_top),
        "垫片右缘贴分数锚、同行顶: {pct:?}"
    );
    let acc_right = acc_digits
        .iter()
        .map(|sp| sp.dst[0] + sp.dst[2])
        .fold(0.0f32, f32::max);
    assert!(feq(acc_right, 1268.5 - pct_w), "acc 链被垫片左移: {acc_right}");

    // combo：字号走 768 屏幕空间（盒高 20×1.0×font_px，≠ ×1.5 台面量），
    // Y 走 480 台面空间（中心 = ComboPosition 111×1.5）。
    let combo_h = 20.0 * font_px;
    let combo_sprites: Vec<_> = list
        .iter()
        .filter(|sp| feq(sp.dst[3], combo_h))
        .collect();
    assert_eq!(combo_sprites.len(), 2, "combo 两位数字: {list:?}");
    for sp in &combo_sprites {
        assert!(
            feq(sp.dst[1] + sp.dst[3] / 2.0, 166.5),
            "combo 中心 = ComboPosition×scale: {sp:?}"
        );
    }

    // 判定显示：MAX（jidx 0）在舞台中心 × ScorePosition，elapsed=30ms →
    // α=1（淡入完成）、缩放 = 0.8+0.2×(30/40) = 0.95、尺寸 = 20/1.6×1.5×0.95
    // = 17.8125（钉住第一段缩放斜率）。
    let judg: Vec<_> = list
        .iter()
        .filter(|sp| feq(sp.dst[2], 17.8125) && feq(sp.dst[3], 17.8125))
        .collect();
    assert_eq!(judg.len(), 1, "判定显示唯一精灵: {judg:?}");
    assert!(feq(judg[0].dst[0] + judg[0].dst[2] / 2.0, 640.0), "舞台水平中心");
    assert!(feq(judg[0].dst[1] + judg[0].dst[3] / 2.0, 450.0), "ScorePosition 300×1.5");

    // 血条：bg 竖条（等比 5.25 × 26.25（两轴 = 1x 像素 × 0.7 × k768——stageScale≡1，
    // stable 实机行为）在 stage 右缘外 1osupx；colour 半长裁剪（hp=0.5）
    // + uv 裁剪 [0.5, 0, 0, 1]。
    let bg = list
        .iter()
        .find(|sp| feq(sp.dst[2], 5.25) && feq(sp.dst[3], 26.25))
        .expect("scorebar-bg vertical sprite");
    assert!(feq(bg.dst[0], 730.0 + 1.5), "贴 stage 右缘外 1osupx（位置系数 k480）");
    let col = list
        .iter()
        .find(|sp| feq(sp.dst[2], 5.25) && feq(sp.dst[3], 13.125))
        .expect("colour fill half length");
    assert!(feq(col.uv[1], 0.5), "art 左边缘(=新底)裁剪 ×hp");

    // The vertical health bar belongs to the stage. Score digits and
    // combo remain readable outside the flashlight band.
    p.masks.mods = osr_reply_loader::mods::ReplayMods(osr_reply_loader::mods::bits::FLASHLIGHT);
    let mut fl = Vec::new();
    let empty = HashSet::new();
    build_frame_draw_list(&mut fl, &skin, &notes, &empty, &empty, &empty, &empty, &empty, &p, GPU_TIER_FULL);
    let index = |sprite: &Sprite| fl.iter().position(|sp| sp == sprite).unwrap();
    let cover = fl.iter().position(|sp| sp.dst == [0.0, 0.0, 1280.0, 720.0] && sp.uv[3] < 0.0).unwrap();
    assert!(index(bg) < cover && index(col) < cover);
    assert!(score_digits.iter().all(|digit| index(digit) > cover));
}

/// HUD 动画：弹跳/断连重影/追赶显示值经 HubDisplay 到达精灵层。
#[test]
fn hub_combo_animations_reach_the_draw_list() {
    use osr_reply_loader::hub::{HubDisplay, HubSnapshot};
    use osr_reply_loader::gpu::SpriteBlend;
    use osr_reply_loader::render::NO_HIT;

    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut files: Vec<(&'static str, Vec<u8>)> = vec![(
        "skin.ini",
        b"[Mania]\nKeys: 4\nComboPosition: 111\n".to_vec(),
    )];
    for d in 0..10 {
        files.push((
            format!("score-{d}.png").leak() as &'static str,
            png(10, 20, [200, 200, 200, 255]),
        ));
    }
    let probe = map_probe(files);
    let skin = build_skin(&probe);

    let mut p = params(3600.0, 0);
    p.hit_elapsed_ms = vec![NO_HIT; 4];
    // 弹跳中（+1 后 75ms：scaleY = 1+0.4×(1−easeOutQuad(0.25)) = 1.22），
    // 断连重影进行中（50ms：均匀 1.75×、α 0.6 红）。
    p.hub = Some(HubSnapshot {
        score: 50_000.0,
        combo: 8,
        max_combo: 8,
        acc: 1.0,
        hp: 1.0,
        counts: [8, 0, 0, 0, 0, 0],
        judgement: None,
        display: Some(HubDisplay {
            score: 30_000.0,
            acc: 1.0,
            combo: 8,
            combo_alpha: 1.0,
            pop_elapsed: Some(75.0),
            brk_ghost: Some((50.0, 40)),
        }),
        first_hit_ms: 0.0,
        last_hit_ms: 0.0,
        mod_icons: Vec::new(),
        gameplay_elapsed_ms: 0.0,
        progress_bar: Default::default(),
    });
    let mut list = Vec::new();
    build_frame_draw_list(
        &mut list, &skin, &notes, &HashSet::new(), &HashSet::new(),
        &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL,
    );

    let font_px = 720.0 / 768.0;
    // 主数字：弹跳只缩 Y（h = 20×1.22×0.9375 = 22.875），宽不缩（9.0）。
    let expect_h = 20.0 * (1.0 + 0.4 * (1.0 - 0.25) * (1.0 - 0.25)) * font_px;
    let mains: Vec<_> = list
        .iter()
        .filter(|sp| sp.mode == SpriteBlend::Normal && feq(sp.dst[3], expect_h))
        .collect();
    assert!(!mains.is_empty(), "弹跳中的主数字: {list:?}");
    for sp in &mains {
        assert!(feq(sp.dst[2], 10.0 * font_px), "弹跳不缩 X（combo k=1.0）: {sp:?}");
        assert!(feq(sp.tint[0], 1.0) && feq(sp.tint[3], 1.0), "全亮主数字: {sp:?}");
    }
    // 断连重影：additive、均匀缩放（w = 9×1.75 = 15.75）、红 tint ×α。
    let ghost_w = 10.0 * font_px * (1.0 + 3.0 * 0.25);
    let ghosts: Vec<_> = list
        .iter()
        .filter(|sp| sp.mode == SpriteBlend::Additive && feq(sp.dst[2], ghost_w))
        .collect();
    assert_eq!(ghosts.len(), 2, "重影 '40' 两位数字: {list:?}");
    for sp in &ghosts {
        let expect_a = 0.8 * (1.0 - 0.25);
        assert!(
            feq(sp.tint[0], expect_a) && feq(sp.tint[1], 0.0) && feq(sp.tint[3], expect_a),
            "ColourBreak 红 additive: {sp:?}"
        );
    }

    // 追赶显示值：分数画 display（30,000 → "00030000"），非目标值。
    let score_disp = 30_000.0f64;
    let expect_text = format!("{score_disp:0>8}");
    assert_eq!(expect_text, "00030000");
    let score_digits: Vec<_> = list
        .iter()
        .filter(|sp| {
            sp.mode == SpriteBlend::Normal
                && feq(sp.dst[3], 20.0 * 0.96 * font_px)
                && feq(sp.dst[1], 0.0)
        })
        .collect();
    assert_eq!(score_digits.len(), 8, "8 位追赶分数: {list:?}");
    // ColourHold：无 held 时主数字为白（tint=α），上面已断言。
}

/// 血条解耦：全透明 1×1 占位 bg（皮肤藏底图惯用手法）
/// 不得连带杀掉填充条——colour 独立绘制、几何由自身尺寸兜底。
#[test]
fn scorebar_colour_survives_transparent_bg() {
    use osr_reply_loader::hub::HubSnapshot;
    use osr_reply_loader::render::NO_HIT;

    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let files: Vec<(&'static str, Vec<u8>)> = vec![
        ("skin.ini", b"[Mania]\nKeys: 4\n".to_vec()),
        ("scorebar-bg.png", png(1, 1, [0, 0, 0, 0])), // 全透明占位
        ("scorebar-colour-0.png", png(40, 8, [0, 200, 0, 255])),
    ];
    let probe = map_probe(files);
    let skin = build_skin(&probe);

    let mut p = params(3600.0, 0);
    p.hit_elapsed_ms = vec![NO_HIT; 4];
    p.hub = Some(HubSnapshot {
        hp: 0.5,
        ..Default::default()
    });
    let mut list = Vec::new();
    build_frame_draw_list(
        &mut list, &skin, &notes, &HashSet::new(), &HashSet::new(),
        &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL,
    );

    // 几何兜底 = colour 自身（40×8 → 等比 26.25 × 5.25），半长裁剪 ×hp=0.5。
    let fill = list
        .iter()
        .find(|sp| feq(sp.dst[2], 5.25) && feq(sp.dst[3], 13.125))
        .expect("填充条必须在透明 bg 下存活");
    assert!(feq(fill.uv[1], 0.5), "v 轴半长裁剪: {fill:?}");
    assert!(
        !list.iter().any(|sp| feq(sp.dst[3], 26.25) && feq(sp.tint[0], 1.0) && feq(sp.tint[3], 1.0) && sp.dst[0] > 700.0 && feq(sp.dst[2], 5.25) && sp.dst[1] + sp.dst[3] == 720.0),
        "不可见 bg 不得绘制"
    );
}

/// 进度盘三件套（stable 实机行为）：楔（r=10 ×屏高/480，α0.6 预乘，12 点顺时针）
/// → 描边环（circularmetre 近似，×屏高/768）→ 中心圆点（⌀2.75 ×屏高/768），
/// 各为一个着色器抗锯齿圆盘精灵（uv[3] = DISC_MARK），同心于 acc 行中线。
fn dial_discs(list: &[osr_reply_loader::gpu::Sprite]) -> Vec<&osr_reply_loader::gpu::Sprite> {
    list.iter().filter(|sp| sp.uv[3] == DISC_MARK).collect()
}

/// 盘心：空皮肤无 acc 字形 → acc_left 恒 1268.5 → cx = 1268.5 − 24×k480；
/// cy = acc 行中线 = acc_row_top（35×0.96×k768 + 4.5 = 36）+ 回退字高
/// 14×0.576×k768 的一半（均已是像素，不再乘缩放）。
fn dial_centre() -> (f32, f32) {
    let font_px = 720.0 / 768.0;
    (1268.5 - 24.0 * 1.5, 36.0 + 14.0 * 0.576 * font_px * 0.5)
}

fn centre_and_radius(sp: &osr_reply_loader::gpu::Sprite) -> (f32, f32, f32) {
    let half = sp.dst[2] / 2.0;
    (sp.dst[0] + half, sp.dst[1] + half, half - 1.0)
}

#[test]
fn song_progress_dial_matches_legacy_spec() {
    use osr_reply_loader::hub::HubSnapshot;
    use osr_reply_loader::render::NO_HIT;

    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let probe = map_probe(vec![("skin.ini", b"[Mania]\nKeys: 4\n".to_vec())]);
    let skin = build_skin(&probe);
    let mut p = params(3600.0, 0);
    p.hit_elapsed_ms = vec![NO_HIT; 4];
    p.hub = Some(HubSnapshot {
        first_hit_ms: 1000.0,
        last_hit_ms: 5000.0,
        mod_icons: Vec::new(),
        gameplay_elapsed_ms: 0.0,
        ..Default::default()
    });
    let frame = |p: &FrameParams| {
        let mut list = Vec::new();
        build_frame_draw_list(
            &mut list, &skin, &notes, &HashSet::new(), &HashSet::new(),
            &HashSet::new(), &HashSet::new(), &HashSet::new(), p, GPU_TIER_FULL,
        );
        list
    };
    let font_px = 720.0 / 768.0;
    let (cx, cy) = dial_centre();
    let play = [0.6, 0.6, 0.6, 0.6];
    let intro = [199.0 / 255.0 * 0.6, 0.6, 47.0 / 255.0 * 0.6, 0.6];

    // 播放中 50%：(3000−1000)/4000。
    p.now_ms = 3000.0;
    let list = frame(&p);
    let discs = dial_discs(&list);
    assert_eq!(discs.len(), 3, "楔 + 环 + 圆点: {discs:?}");
    for sp in &discs {
        let (x, y, _) = centre_and_radius(sp);
        assert!(feq(x, cx) && feq(y, cy), "同心于 ({cx}, {cy})，got ({x}, {y})");
        assert_eq!(sp.tex, SLOT_WHITE);
    }
    let (pie, ring, dot) = (discs[0], discs[1], discs[2]);
    assert_eq!(pie.tint, play, "楔：白 α0.6 预乘");
    assert!(feq(centre_and_radius(pie).2, 10.0 * 1.5), "楔 r = 10 ×屏高/480");
    assert_eq!(pie.uv[..3], [0.0, 0.5, 0.0], "12 点起顺时针半圈、实心");
    let r_ring = (15.25 + 1.1) * font_px;
    assert_eq!(ring.tint, [1.0; 4], "环不透明白");
    assert!(feq(centre_and_radius(ring).2, r_ring), "环外径 ×屏高/768");
    assert!(feq(ring.uv[2], (15.25 - 1.1) / (15.25 + 1.1)), "环内外径比");
    assert_eq!(ring.uv[..2], [0.0, 1.0]);
    assert_eq!(dot.tint, [1.0; 4], "圆点不透明白");
    assert!(feq(centre_and_radius(dot).2, 2.75 * 0.5 * font_px), "圆点 ⌀2.75 ×屏高/768");
    assert_eq!(dot.uv[..3], [0.0, 1.0, 0.0]);

    // lead-in：v = −1 + (250+3000)/(3000+1000) = −0.1875 → 绿 = [0.8125, 1]。
    p.now_ms = 250.0;
    let list = frame(&p);
    let pie = dial_discs(&list)[0].clone();
    assert_eq!(pie.tint, intro, "lead-in 黄绿 α0.6 预乘");
    assert!(feq(pie.uv[0], 0.8125) && feq(pie.uv[1], 0.1875), "空缺自 12 点顺时针啃开: {:?}", pie.uv);

    // v = 0（恰在首物件）：不画楔，环与圆点照画。
    p.now_ms = 1000.0;
    let list = frame(&p);
    let discs = dial_discs(&list);
    assert_eq!(discs.len(), 2, "无楔: {discs:?}");
    assert_eq!(discs[0].tint, [1.0; 4]);

    // 满盘。
    p.now_ms = 5000.0;
    let list = frame(&p);
    let pie = dial_discs(&list)[0].clone();
    assert_eq!(pie.uv[..2], [0.0, 1.0], "满盘");
}

/// 进度盘位置不随 acc 文本变化：100.00%（三位整数）与 99.98%（两位）两帧
/// 的进度盘精灵必须同位（锚点不得取实际字形最左缘——否则 acc 掉出 100%
/// 时整盘右移一个字宽）。"1" 刻意比其它数字窄，覆盖字形宽度差带来的抖动；
/// 盘心垂直落在 acc 数字行中线上。
#[test]
fn song_progress_dial_does_not_follow_acc_width() {
    use osr_reply_loader::hub::HubSnapshot;
    use osr_reply_loader::render::NO_HIT;

    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut files: Vec<(&'static str, Vec<u8>)> =
        vec![("skin.ini", b"[Mania]\nKeys: 4\n".to_vec())];
    for (name, w) in [
        ("score-0.png", 10),
        ("score-1.png", 4),
        ("score-2.png", 10),
        ("score-3.png", 10),
        ("score-4.png", 10),
        ("score-5.png", 10),
        ("score-6.png", 10),
        ("score-7.png", 10),
        ("score-8.png", 10),
        ("score-9.png", 10),
    ] {
        files.push((name, png(w, 20, [200, 200, 200, 255])));
    }
    files.push(("score-dot.png", png(4, 20, [200, 200, 200, 255])));
    files.push(("score-percent.png", png(12, 20, [200, 200, 200, 255])));
    let probe = map_probe(files);
    let skin = build_skin(&probe);

    let dial = |acc: f64| -> (Vec<[f32; 4]>, Vec<osr_reply_loader::gpu::Sprite>) {
        let mut p = params(3000.0, 0);
        p.hit_elapsed_ms = vec![NO_HIT; 4];
        p.hub = Some(HubSnapshot {
            acc,
            first_hit_ms: 1000.0,
            last_hit_ms: 5000.0,
            mod_icons: Vec::new(),
            gameplay_elapsed_ms: 0.0,
            ..Default::default()
        });
        let mut list = Vec::new();
        build_frame_draw_list(
            &mut list, &skin, &notes, &HashSet::new(), &HashSet::new(),
            &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL,
        );
        (dial_discs(&list).iter().map(|sp| sp.dst).collect(), list)
    };
    let (full, list) = dial(1.0);
    let (dropped, _) = dial(0.9998);
    assert_eq!(full.len(), 3, "进度盘精灵存在");
    assert_eq!(full, dropped, "acc 100.00% → 99.98% 进度盘不得移动");

    // acc 数字（20px 高 ×0.576×k768）与盘心同一中线。
    let font_px = 720.0 / 768.0;
    let glyph_h = 20.0 * 0.576 * font_px;
    let acc_digit = list
        .iter()
        .find(|sp| sp.tex != SLOT_WHITE && feq(sp.dst[3], glyph_h) && feq(sp.dst[2], 10.0 * 0.576 * font_px))
        .expect("acc 数字精灵");
    let (_, cy, _) = centre_and_radius(dial_discs(&list)[0]);
    assert!(feq(cy, acc_digit.dst[1] + glyph_h / 2.0), "盘心 {cy} 与 acc 行中线齐平 {:?}", acc_digit.dst);
}

/// 不透明 1×1 占位 bg（paints_any=true）时填充条不得负偏移
/// 压进轨道；bg 存在 + colour 缺失只画 bg；两者皆缺零血条精灵。
#[test]
fn scorebar_opaque_placeholder_clamps_fill_to_bar_edge() {
    use osr_reply_loader::hub::HubSnapshot;
    use osr_reply_loader::render::NO_HIT;

    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    // 场景 A：不透明 1×1 bg + 正常 colour → fill 左缘钳在 bar_x。
    let files: Vec<(&'static str, Vec<u8>)> = vec![
        ("skin.ini", b"[Mania]\nKeys: 4\n".to_vec()),
        ("scorebar-bg.png", png(1, 1, [255, 255, 255, 255])),
        ("scorebar-colour-0.png", png(40, 8, [0, 200, 0, 255])),
    ];
    let probe = map_probe(files);
    let skin = build_skin(&probe);
    let mut p = params(3600.0, 0);
    p.hit_elapsed_ms = vec![NO_HIT; 4];
    p.hub = Some(HubSnapshot {
        hp: 0.5,
        ..Default::default()
    });
    let mut list = Vec::new();
    build_frame_draw_list(
        &mut list, &skin, &notes, &HashSet::new(), &HashSet::new(),
        &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL,
    );
    let col_x = 739.9; // stage 右缘 730 + 6.6osupx×k480（新式布局：自定义 colour 走 6.6/474.8）
    let fill = list
        .iter()
        .find(|sp| feq(sp.dst[2], 5.25) && feq(sp.dst[3], 13.125))
        .expect("填充条存在");
    assert!(feq(fill.dst[0], col_x), "填充独立定位: {}", fill.dst[0]);

    // 场景 B：bg 存在 + colour 缺失 → 只画 bg（长 42 条）。
    let files_b: Vec<(&'static str, Vec<u8>)> = vec![
        ("skin.ini", b"[Mania]\nKeys: 4\n".to_vec()),
        ("scorebar-bg.png", png(40, 8, [30, 30, 30, 255])),
    ];
    let skin_b = build_skin(&map_probe(files_b));
    let mut list_b = Vec::new();
    build_frame_draw_list(
        &mut list_b, &skin_b, &notes, &HashSet::new(), &HashSet::new(),
        &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL,
    );
    assert!(
        list_b.iter().any(|sp| feq(sp.dst[2], 5.25) && feq(sp.dst[3], 26.25)),
        "bg 独立绘制"
    );
    assert!(
        !list_b.iter().any(|sp| feq(sp.dst[3], 13.125)),
        "colour 缺席不得画填充"
    );

    // 场景 C：两者皆缺 → 零血条精灵。
    let files_c: Vec<(&'static str, Vec<u8>)> =
        vec![("skin.ini", b"[Mania]\nKeys: 4\n".to_vec())];
    let skin_c = build_skin(&map_probe(files_c));
    let mut list_c = Vec::new();
    build_frame_draw_list(
        &mut list_c, &skin_c, &notes, &HashSet::new(), &HashSet::new(),
        &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL,
    );
    assert!(
        !list_c.iter().any(|sp| feq(sp.dst[2], 5.25)),
        "皆缺时零血条"
    );
}

/// miss 灰化：视觉 miss 集合中的 tap = DarkGray tint；命中 =
/// 不存在；head miss 的 LN = body/tail 同灰（保贴图继续下坠）。
#[test]
fn missed_notes_carry_dark_gray_tint() {
    use osr_reply_loader::render::NO_HIT;

    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:"); // tap @64ms
    let note_png = png(10, 20, [255, 255, 255, 255]);
    let files: Vec<(&'static str, Vec<u8>)> = vec![
        ("skin.ini", b"[Mania]\nKeys: 4\n".to_vec()),
        ("mania-note1.png", note_png),
        ("mania-note1H.png", png(10, 20, [255, 255, 255, 255])),
        ("mania-note1T.png", png(10, 20, [255, 255, 255, 255])),
        ("mania-note1L.png", png(4, 4, [255, 255, 255, 255])),
    ];
    let probe = map_probe(files);
    let skin = build_skin(&probe);

    let mut p = params(3600.0, 0);
    p.hit_elapsed_ms = vec![NO_HIT; 4];

    // A. tap miss：tint = DarkGray。
    let mut missed = HashSet::new();
    missed.insert((0usize, 0usize));
    let mut list = Vec::new();
    build_frame_draw_list(
        &mut list, &skin, &notes, &HashSet::new(), &HashSet::new(),
        &HashSet::new(), &HashSet::new(), &missed, &p, GPU_TIER_FULL,
    );
    let k = 169.0 / 255.0;
    let tap = list
        .iter()
        .find(|sp| feq(sp.tint[0], k) && feq(sp.tint[3], 1.0))
        .expect("miss tap 灰 tint 精灵");
    assert!(feq(tap.tint[1], k) && feq(tap.tint[2], k), "{tap:?}");

    // B. 命中：不可见（对照组）。
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize));
    let mut list_b = Vec::new();
    build_frame_draw_list(
        &mut list_b, &skin, &notes, &hidden, &HashSet::new(),
        &HashSet::new(), &HashSet::new(), &HashSet::new(), &p, GPU_TIER_FULL,
    );
    assert!(
        !list_b.iter().any(|sp| feq(sp.tint[0], k)),
        "命中的 tap 不得出现"
    );

    // C. head miss 的 LN（hold 3000→3500，now=3400：尾件未过线、整根在屏）：
    //    body/tail 与 head 全部灰化（整根 DarkGray——灰化传导到整根 LN 的断言）。
    let notes_ln = chart_notes("64,192,3000,128,0,3500:0:0:0:");
    let mut missed_ln = HashSet::new();
    missed_ln.insert((0usize, 0usize)); // head
    let p_c = params(3400.0, 0);
    let mut list_c = Vec::new();
    build_frame_draw_list(
        &mut list_c, &skin, &notes_ln, &HashSet::new(), &HashSet::new(),
        &HashSet::new(), &HashSet::new(), &missed_ln, &p_c, GPU_TIER_FULL,
    );
    // caps（head+tail）= DarkGray tint；body = 无贴图 fallback 紫块的
    // u8 量化灰（head-miss 传导 body_gray 的真 LN 断言）。
    let gray_caps = list_c
        .iter()
        .filter(|sp| feq(sp.tint[0], k) && feq(sp.tint[3], 1.0))
        .count();
    assert!(gray_caps >= 2, "head+tail caps 灰，got {gray_caps}");
    let q = |c: u8| -> f32 { ((c as f32 * k) as u8) as f32 / 255.0 };
    assert!(
        list_c
            .iter()
            .any(|sp| feq(sp.tint[0], q(120)) && feq(sp.tint[1], q(60)) && feq(sp.tint[2], q(200))),
        "head-miss LN body 灰化（fallback 紫×DarkGray）: {list_c:?}"
    );
}

/// 血条装载期旋转：2×3 art、唯一不透明像素在左上 (0,0)。
/// CCW 90°（art 左缘→新底）后应为 3×2、该像素落到左下 (0,1)。
#[test]
fn scorebar_texture_is_pre_rotated_ccw() {
    use osr_reply_loader::skin::ElementKind;

    // 2 宽 × 3 高：仅 (0,0) 不透明红（png 辅助是纯色版，这里直接构造）。
    let mut img = image::RgbaImage::new(2, 3);
    for px in img.pixels_mut() {
        *px = image::Rgba([0, 0, 0, 0]);
    }
    img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    let skin = build_skin(&map_probe(vec![("scorebar-colour.png", bytes)]));
    let m = skin
        .meta_anim(&ElementKind::ScorebarColour, 0.0)
        .expect("colour meta");
    assert_eq!((m.w, m.h), (3, 2), "meta 尺寸转置");
    let up = skin
        .uploads()
        .iter()
        .find(|(slot, ..)| *slot == m.slot)
        .expect("colour upload");
    let (_slot, pm) = up;
    assert_eq!((pm.width(), pm.height()), (3, 2), "upload 尺寸转置");
    // new(nx, ny) = old(W−1−ny, nx)：old(0,0) → new(0, W−1=1) = 左下。
    let idx = pm.width() as usize * 4;
    assert_eq!(
        &pm.data()[idx..idx + 4],
        &[255, 0, 0, 255],
        "art 左上像素应旋转到左下（premultiplied 红不透明）"
    );
}

#[test]
fn upside_down_notes_mirror_geometry_and_clip_the_other_end_of_the_tail() {
    let notes = chart_notes("64,192,3000,128,0,3500:0:0:0:\n192,192,3400,1,0,0:0:0:0:");
    let hit = HashSet::from([(0, 0)]);
    let empty = HashSet::new();
    for style in 0..=2 {
        let mut skin = build_skin(&map_probe(vec![
            ("mania-note1h.png", png(4, 4, [255; 4])),
            ("mania-note1t.png", png(4, 4, [255; 4])),
            ("mania-note1l.png", png(4, 2, [255; 4])),
            ("mania-note2.png", png(8, 3, [255; 4])),
        ]));
        skin.layout.note_body_style = style;
        let mut sprites = |time, up| {
            skin.layout.upside_down = up;
            let mut list = Vec::new();
            build_frame_draw_list(&mut list, &skin, &notes, &hit, &hit, &empty, &empty, &empty,
                &params(time, 1), GPU_TIER_FULL);
            list.into_iter().filter(|s| s.tex > SLOT_STATIC).collect::<Vec<_>>()
        };
        for time in [3000.0, 3200.0, 3490.0, 3510.0] {
            let down = sprites(time, false);
            let up = sprites(time, true);
            assert_eq!(down.len(), up.len());
            assert!(up.len() >= 4);
            for (d, u) in down.iter().zip(&up) {
                assert_eq!(d.tex, u.tex);
                assert_eq!(d.dst[0], u.dst[0]);
                assert!(feq(d.dst[3], u.dst[3]));
                assert!(feq(d.dst[1] + d.dst[3] + u.dst[1], 720.0), "down={d:?}, up={u:?}");
                assert!(feq(d.uv[1], u.uv[3]) && feq(d.uv[3], u.uv[1]), "down={d:?}, up={u:?}");
            }
        }
    }
}

#[test]
fn upside_down_stage_mirrors_lights_barlines_and_keys_but_respects_key_art() {
    let mut notes = chart_notes("64,192,3000,1,0,0:0:0:0:");
    notes.barlines = vec![1000.0];
    let empty = HashSet::new();
    let render = |up: bool| {
        let ini = format!("[General]\nVersion:2.5\n[Mania]\nKeys:4\nUpsideDown:{}\nKeysUnderNotes:1\n\
            KeyImage0D:down\nKeyImage1:idle\nKeyFlipWhenUpsideDown1:0\n\
            ColumnWidth:30,31,32,33\nLightPosition:400\nBarlineHeight:8", u8::from(up));
        let probe = map_probe(vec![
            ("skin.ini", ini.into_bytes()), ("down.png", png(4, 32, [255; 4])),
            ("idle.png", png(4, 64, [255; 4])), ("mania-stage-light.png", png(4, 80, [90; 4])),
            ("lightingN.png", png(20, 14, [255; 4])),
        ]);
        let skin = build_skin(&probe);
        let mut p = params(1000.0, 1);
        p.hit_elapsed_ms = vec![80.0];
        let mut list = Vec::new();
        build_frame_draw_list(&mut list, &skin, &notes, &empty, &empty, &empty, &empty, &empty, &p, GPU_TIER_FULL);
        list
    };
    let (down, up) = (render(false), render(true));
    assert_eq!((down.len(), up.len()), (8, 8));
    for (i, (a, b)) in down.iter().zip(&up).enumerate().skip(1) {
        assert_eq!(a.mode, b.mode);
        assert_eq!(a.tint, b.tint);
        assert_eq!((a.dst[0], a.dst[2], a.dst[3]), (b.dst[0], b.dst[2], b.dst[3]));
        assert!(feq(a.dst[1] + a.dst[3] + b.dst[1], 720.0), "{i} {a:?} {b:?}");
        assert_eq!(b.uv[1] > b.uv[3], matches!(i, 1 | 3));
    }
    assert_eq!(up[2].tex, SLOT_WHITE);
    assert_eq!(up[3].dst[1], 0.0);
    assert_eq!(up[4].dst[1], 0.0);
}

#[test]
fn upside_down_hint_and_line_mirror_around_the_stage_centre() {
    let notes = chart_notes("64,192,3000,1,0,0:0:0:0:");
    let empty = HashSet::new();
    let render = |up: bool| {
        let ini = format!("[Mania]\nKeys:4\nUpsideDown:{}\nHitPosition:400\nStageHint:hint\n\
            JudgementLine:1\nColourJudgementLine:255,0,0", u8::from(up));
        let mut hint = image::RgbaImage::new(8, 20);
        for (_, y, pixel) in hint.enumerate_pixels_mut() {
            *pixel = image::Rgba(if y < 10 { [0, 200, 0, 255] } else { [0, 0, 255, 255] });
        }
        let mut bytes = std::io::Cursor::new(Vec::new());
        hint.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let probe = map_probe(vec![("skin.ini", ini.into_bytes()), ("hint.png", bytes.into_inner())]);
        let loaded = skin::load_with(&probe, 4);
        let mut cpu = osr_reply_loader::render::StageRenderer::with_probe(&loaded, &probe);
        let mut p = params(1000.0, 0);
        p.canvas_h = 768;
        cpu.render(&notes, &empty, &empty, &empty, &empty, &empty, &p)
    };
    let (down, up) = (render(false), render(true));
    assert_eq!(down.pixel(630, 632).unwrap().green(), 200);
    assert!(down.pixel(630, 640).unwrap().red() > 200);
    assert_eq!(down.pixel(630, 648).unwrap().blue(), 255);
    for y in 620..660 {
        assert_eq!(down.pixel(630, y), up.pixel(630, 767 - y), "{y}");
    }
}
