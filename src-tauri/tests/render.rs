//! Scroll-speed recovery + single-frame rendering acceptance.
//!
//! Scroll recovery is asserted against the two real fixture replays (both
//! must land on exact integer settings). Rendering is asserted at the
//! pixel level with the mini-4k fixture skin, whose placeholder 0-byte
//! images force the fallback-colour path (fallback layer 2), making every
//! layer's colour deterministic.

use std::collections::HashSet;

use osr_reply_loader::judge::note_data;
use osr_reply_loader::osr::Replay;
use osr_reply_loader::osu::Beatmap;
use osr_reply_loader::render::{scroll, FrameParams, LaneColourMode, LaneColours, LightFx, StageRenderer};
use osr_reply_loader::skin;

const HEHEHE_OSR: &str =
    "tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr";
const DONUT_OSR: &str =
    "tests/fixtures/Percyqaz - Hachi - DONUT HOLE [Filling] (2024-09-30) OsuMania.osr";
const HEHEHE_OSU: &str = "tests/fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu";
const MINI_4K: &str = "tests/fixtures/skins/mini-4k";

fn load_replay(path: &str) -> Replay {
    Replay::parse(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn scroll_recovery_lands_on_exact_integers() {
    // He He He: no mods, bpm 253 → marker × bpm / 100 = 28.00.
    let hehehe = load_replay(HEHEHE_OSR);
    let marker = scroll::y_marker(&hehehe).unwrap();
    let s = scroll::scroll_setting(marker, 253.0, 1.0).unwrap();
    assert!((s - 28.0).abs() < 0.01, "He He He scroll = {s}");

    // DONUT HOLE: DT (rate 1.5), bpm 252 → 29.00 (the rate term matters).
    let donut = load_replay(DONUT_OSR);
    let marker = scroll::y_marker(&donut).unwrap();
    let s = scroll::scroll_setting(marker, 252.0, 1.5).unwrap();
    assert!((s - 29.0).abs() < 0.01, "DONUT scroll = {s}");

    // Out-of-range results are rejected (the 1-40 rule).
    assert!(scroll::scroll_setting(500.0, 253.0, 1.0).is_none());
}

#[test]
fn frame_renders_stage_notes_and_receptors() {
    let text = std::fs::read_to_string(HEHEHE_OSU).unwrap();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let chart = Beatmap::parse(text).unwrap();
    let notes = note_data(&chart).unwrap();

    let skin = skin::load(std::path::Path::new(MINI_4K), 4);
    let mut renderer = StageRenderer::new(&skin);
    let params = FrameParams {
        now_ms: 6000.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);

    // Colour census over the raw premultiplied buffer.
    let data = frame.data();
    let mut counts = std::collections::HashMap::new();
    for px in data.chunks_exact(4) {
        *counts.entry([px[0], px[1], px[2]]).or_insert(0usize) += 1;
    }
    let n = |c: [u8; 3]| counts.get(&c).copied().unwrap_or(0);

    // Background and column floor (default black `Colour{n}` per column).
    assert!(n([10, 10, 12]) > 100_000, "background present");
    assert!(n([0, 0, 0]) > 10_000, "column floor present");
    // Column separator lines (default white).
    assert!(n([255, 255, 255]) > 500, "column lines present");
    // Notes: every missing element renders as the pink fallback cap.
    assert!(n([220, 90, 160]) > 1_000, "note caps present");
    // Receptors: default grey block.
    assert!(n([40, 40, 48]) > 500, "receptors present");
}

#[test]
fn hit_notes_vanish_and_held_lns_pin() {
    // 4K chart with one tap (t=1000) and one 500ms LN (head 3000, tail 3500).
    let chart_text = "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,1000,1,0,0:0:0:0:
64,192,3000,128,0,3500:0:0:0:
";
    let chart = Beatmap::parse(chart_text).unwrap();
    let notes = note_data(&chart).unwrap();

    let skin = skin::load(std::path::Path::new(MINI_4K), 4);
    let mut renderer = StageRenderer::new(&skin);

    // Receptor geometry: 4K centred stage → column 0 x = (640-120)/2 = 260
    // units → px 390; hit_y = 402 × 1.5 = 603.
    let params = |now: f32, pressed: u16| FrameParams {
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
    };

    // 1) Future tap note (t=1000, now=500) is 500ms early →
    //    BOTTOM edge y_units = 447 − 500×0.56 = 167 → px 250. Cap is
    //    bottom-anchored (90px tall, aspect 1.0) → spans y 160..250,
    //    centre 205. Column 0 spans x 460..550 (playfield centred +160,
    //    stage centred, 60-unit columns × 1.5 scale).
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(500.0, 0));
    let data = frame.data();
    let pink_at = |x: usize, y: usize| -> bool {
        let p = &data[(y * 1280 + x) * 4..];
        p[0] == 220 && p[1] == 90 && p[2] == 160
    };
    assert!(pink_at(500, 205), "future tap visible above the line");
    assert!(pink_at(500, 170) && !pink_at(500, 255), "cap is BOTTOM-anchored at the note time");

    // 2) After the tap is hit (hidden set) that exact spot is clear.
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize)); // row 0 = the tap
    let frame = renderer.render(&notes, &hidden, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(1000.0, 0b0001));
    let data = frame.data();
    let pink_at = |x: usize, y: usize| -> bool {
        let p = &data[(y * 1280 + x) * 4..];
        p[0] == 220 && p[1] == 90 && p[2] == 160
    };
    assert!(!pink_at(500, 650), "hit tap note vanished");

    // 3) Held LN: head pinned at the line, body drawn toward the tail.
    let mut held = HashSet::new();
    held.insert((1usize, 0usize)); // row 1 = LN head on column 0
    let mut hidden2 = HashSet::new();
    hidden2.insert((1usize, 0usize)); // head hidden while held
    let frame = renderer.render(&notes, &hidden2, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3200.0, 0b0001));
    let data = frame.data();
    // Body fallback colour (120,60,200) must exist on column 0.
    let body_col0 = (0..720).any(|y| {
        let p = &data[(y * 1280 + 500) * 4..];
        p[0] == 120 && p[1] == 60 && p[2] == 200
    });
    assert!(body_col0, "held LN body pinned to the line");
}

/// Troll skins ("投皮"): a hugely tall body texture with the tail visual at
/// its top, tiled at the texture's own aspect (stable `NoteBodyStyle`
/// default 1), so only the top slice of tile 1 is visible and the visual
/// tail is short. Fixture body.png is 10×1000 with the top 10px red:
/// tile height = col_w·1000/10 = 9000px ≫ the body, so the red slice must
/// appear exactly once at the tail end and never repeat.
#[test]
fn troll_skin_body_tiles_from_tail_without_repeating() {
    let chart_text = "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,3000,128,0,3500:0:0:0:
";
    let chart = Beatmap::parse(chart_text).unwrap();
    let notes = note_data(&chart).unwrap();

    let skin = skin::load(std::path::Path::new(
        "tests/fixtures/skins/troll-4k",
    ), 4);
    assert_eq!(skin.layout.note_body_style, 1, "default NoteBodyStyle");
    let mut renderer = StageRenderer::new(&skin);

    // Held LN: head pinned at hit_y = 447×1.5 = 670.5, tail at
    // (447 − 300×0.56)×1.5 = 418.5. Body spans y 418.5..670.5; the red
    // slice is 10 texture px × 9 = 90px tall → y ≈ 419..508.
    let mut held = HashSet::new();
    held.insert((0usize, 0usize));
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize));
    let params = FrameParams {
        now_ms: 3200.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0b0001,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    let data = frame.data();
    let px = |x: usize, y: usize| {
        let p = &data[(y * 1280 + x) * 4..];
        (p[0], p[1], p[2])
    };
    let is_red = |(r, g, b): (u8, u8, u8)| r == 255 && g == 0 && b == 0;
    let is_blue = |(r, g, b): (u8, u8, u8)| r == 0 && g == 0 && b == 255;
    let is_receptor = |(r, g, b): (u8, u8, u8)| r == 80 && g == 160 && b == 255;
    let is_floor = |(r, g, b): (u8, u8, u8)| r == 255 && g == 140 && b == 0;

    // Top slice of the tile (the troll tail visual) is red; the lower part
    // of the column is covered by the pressed receptor (stable draws keys
    // over notes unless KeysUnderNotes).
    assert!(is_red(px(500, 440)), "tile top slice at the tail end");
    // The red slice is one contiguous ~90px band (the receptor square now
    // starts at 480u−col_w, below the tile slice)…
    let red_ys: Vec<usize> = (419..670)
        .filter(|y| is_red(px(500, *y)))
        .collect();
    assert!(!red_ys.is_empty(), "red slice present");
    let (lo, hi) = (*red_ys.first().unwrap(), *red_ys.last().unwrap());
    assert!(lo <= 421 && hi >= 505 && hi <= 512, "red band y {lo}..{hi}");
    assert_eq!(red_ys.len(), hi - lo + 1, "red band is contiguous");
    // …the receptor square (col_w tall, bottom at the playfield bottom
    // 480u = 720px) covers the area below the line…
    assert!(is_receptor(px(500, 668)), "receptor above the line");
    assert!(is_receptor(px(500, 674)), "receptor bottom == playfield bottom");
    assert!(is_receptor(px(500, 715)), "receptor reaches canvas bottom");
}

/// Stage side images live in stable's 768px screen space: width = texture
/// width × 480/768 (osu units), height stretched to the playfield height.
/// The fixture side.png is 40×10 → drawn 40×1.5×0.625 = 37.5px wide, full
/// height, left edge at the stage's right edge x=460+4×90=820.
#[test]
fn stage_side_image_keeps_own_width_and_fills_height() {
    let chart_text = "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,100000,1,0,0:0:0:0:
";
    let chart = Beatmap::parse(chart_text).unwrap();
    let notes = note_data(&chart).unwrap();
    let skin = skin::load(std::path::Path::new(
        "tests/fixtures/skins/troll-4k",
    ), 4);
    let mut renderer = StageRenderer::new(&skin);
    let params = FrameParams {
        now_ms: 0.0,
        scroll_px_per_ms: 0.5,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    let data = frame.data();
    let px = |x: usize, y: usize| {
        let p = &data[(y * 1280 + x) * 4..];
        (p[0], p[1], p[2])
    };
    let is_white = |(r, g, b): (u8, u8, u8)| r == 255 && g == 255 && b == 255;
    // Width 37.5 → white at x=845 (inside [820, 857]) but not at 870.
    assert!(is_white(px(845, 100)) && is_white(px(845, 700)), "side panel full height");
    assert!(!is_white(px(870, 100)), "side panel width = texture px × 480/768");
    // Left panel: right edge flush with the stage's left edge x=460 →
    // white at 440 (inside [422.5, 460]), no gap before the columns.
    assert!(is_white(px(440, 100)), "left panel flush with the stage");
    assert!(!is_white(px(410, 100)), "no gap left of the left panel");
}

/// `NoteBodyStyle: 0` stretches the whole texture over the body instead of
/// tiling: the 10px red slice compresses to 10/1000 of the body height
/// (~2.2px here), nothing like the 90px tiled band. The body now spans
/// [tail_y − tail_cap/2 − 1, head_y − head_cap/2 + 1] = [408.5, 626.5]
/// (cap-midline seam), so the slice sits at rows ≈409-410.
#[test]
fn note_body_style_zero_stretches_instead_of_tiling() {
    let chart_text = "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,3000,128,0,3500:0:0:0:
";
    let chart = Beatmap::parse(chart_text).unwrap();
    let notes = note_data(&chart).unwrap();

    let skin = skin::load(std::path::Path::new(
        "tests/fixtures/skins/troll-stretch",
    ), 4);
    assert_eq!(skin.layout.note_body_style, 0);
    let mut renderer = StageRenderer::new(&skin);

    let mut held = HashSet::new();
    held.insert((0usize, 0usize));
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize));
    let params = FrameParams {
        now_ms: 3200.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0b0001,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    let data = frame.data();
    let px = |x: usize, y: usize| {
        let p = &data[(y * 1280 + x) * 4..];
        (p[0], p[1], p[2])
    };
    let is_red = |(r, g, b): (u8, u8, u8)| r == 255 && g == 0 && b == 0;
    let red_ys: Vec<usize> = (400..670).filter(|y| is_red(px(500, *y))).collect();
    assert!(!red_ys.is_empty(), "stretched red slice present");
    let hi = *red_ys.last().unwrap();
    assert!(hi - red_ys[0] < 8, "stretch squeezes the slice, got {}px", hi - red_ys[0] + 1);
}

// --- LN render semantics ------------------
//
// The seam, tail rotation and tile-phase behaviour is asserted
// on an IN-MEMORY fixture skin built from generated PNGs, so every colour is
// deterministic: note.png = solid green cap, tail.png = cyan top / magenta
// bottom halves (orientation-visible once rotated 180°), body.png = ten 1px
// stripes so the tile phase reads as colours. Geometry for all frames:
// scale 1.5, column 0 spans x [460, 550) (sampled at x=500), col_w = 90px,
// hit_y = 447 × 1.5 = 670.5, cap heights = 90px, body spans
// [tail_y − 46, head_y − 44].

const STRIPES: [[u8; 3]; 10] = [
    [180, 40, 40],  // C0
    [40, 180, 40],  // C1
    [40, 40, 180],  // C2
    [180, 180, 40], // C3
    [240, 130, 40], // C4
    [40, 240, 130], // C5
    [130, 40, 240], // C6
    [150, 150, 60], // C7
    [60, 150, 150], // C8
    [150, 60, 150], // C9
];
const GREEN: (u8, u8, u8) = (0, 200, 0);
const CYAN: (u8, u8, u8) = (0, 180, 180);
const MAGENTA: (u8, u8, u8) = (200, 0, 200);

fn stripe(k: usize) -> (u8, u8, u8) {
    (STRIPES[k][0], STRIPES[k][1], STRIPES[k][2])
}

fn png_bytes(w: u32, h: u32, px: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut img = image::RgbaImage::new(w, h);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = image::Rgba(px(x, y));
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    buf.into_inner()
}

/// In-memory LN fixture skin; `extra` appends raw `[Mania]` lines.
fn ln_fixture(extra: &[(&str, &str)]) -> impl Fn(&str) -> Option<Vec<u8>> {
    // X-marker column at texel x=0 (distinct grey, not the white column
    // line): lets tests pin the flip's X orientation (stable flips the tail
    // VERTICALLY only — X must stay put).
    let tail = png_bytes(10, 10, |x, y| {
        if x == 0 {
            [240, 240, 240, 255]
        } else if y < 5 {
            [0, 180, 180, 255]
        } else {
            [200, 0, 200, 255]
        }
    });
    ln_fixture_with_tail(tail, extra)
}

/// Same fixture with the tail texture replaced (transparent-tail 投皮 case).
fn ln_fixture_with_tail(tail: Vec<u8>, extra: &[(&str, &str)]) -> impl Fn(&str) -> Option<Vec<u8>> {
    let mut ini = String::from(
        "\
osu file format v3

[General]
Name: ln-4k
Author: mania-replay-renderer test fixture

[Mania]
Keys: 4
ColumnStart: 200
ColumnWidth: 60
HitPosition: 447
NoteImage0: note
NoteImage0L: body
NoteImage0T: tail
",
    );
    for (k, v) in extra {
        ini.push_str(&format!("{k}: {v}\n"));
    }
    let mut files = std::collections::HashMap::new();
    files.insert("skin.ini".to_string(), ini.into_bytes());
    files.insert("note.png".to_string(), png_bytes(10, 10, |_, _| [0, 200, 0, 255]));
    files.insert("tail.png".to_string(), tail);
    files.insert(
        "body.png".to_string(),
        png_bytes(10, 10, |_, y| {
            let c = STRIPES[(y % 10) as usize];
            [c[0], c[1], c[2], 255]
        }),
    );
    move |name: &str| files.get(name).cloned()
}

fn ln_renderer(extra: &[(&str, &str)]) -> StageRenderer {
    let probe = ln_fixture(extra);
    let loaded = skin::load_with(&probe, 4);
    StageRenderer::with_probe(&loaded, &probe)
}

/// One 500ms LN on column 0 (head t=3000, tail t=3500).
fn ln_chart() -> osr_reply_loader::judge::NoteData {
    let chart_text = "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,3000,128,0,3500:0:0:0:
";
    let chart = Beatmap::parse(chart_text).unwrap();
    osr_reply_loader::judge::note_data(&chart).unwrap()
}

fn px_at(frame: &tiny_skia::Pixmap, x: usize, y: usize) -> (u8, u8, u8) {
    let p = &frame.data()[(y * frame.width() as usize + x) * 4..];
    (p[0], p[1], p[2])
}

/// tail vertical flip, falling with the tail on screen (now=2900 →
/// tail_y = 166.5, head_y = 586.5): the tail cap [76.5, 166.5] shows the
/// texture's BOTTOM half on top (Y mirror, X preserved), body stripes tile
/// downward from the tail end, and the body reaches under both caps to
/// their vertical midlines (no gap row between cap bottom edge and body
/// pattern; body's lower reach hides under the head cap).
#[test]
fn ln_tail_flips_vertically_and_body_tiles_from_tail_end() {
    let mut renderer = ln_renderer(&[]);
    let notes = ln_chart();
    let params = FrameParams {
        now_ms: 2900.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);

    // Vertically flipped tail cap: top half = texture's bottom half
    // (magenta), bottom half = cyan. Unflipped drawing would show exactly
    // the reverse.
    assert_eq!(px_at(&frame, 500, 99), MAGENTA, "tail cap flipped vertically (top half)");
    assert_eq!(px_at(&frame, 500, 144), CYAN, "tail cap flipped vertically (bottom half)");
    // X preserved: the marker column (texel x=0) stays on the LEFT edge of
    // the column — a 180° rotation would mirror it to the right edge.
    assert_eq!(px_at(&frame, 464, 99), (240, 240, 240), "X not mirrored (left marker)");
    assert_eq!(px_at(&frame, 545, 99), MAGENTA, "X not mirrored (right edge plain)");
    // Seam: body stripes continue right below the cap's bottom edge, and
    // the pattern is anchored at the tail (tile 0 top = tail_y = 166.5 →
    // stripe C0 at 166.5, C3 at 193.5, C4 at 292.5, C5 at 391.5, C7 at 499.5).
    assert_eq!(px_at(&frame, 500, 163), CYAN, "cap still above the seam");
    assert_eq!(px_at(&frame, 500, 168), stripe(0), "no gap row under the tail cap");
    assert_eq!(px_at(&frame, 500, 200), stripe(3));
    assert_eq!(px_at(&frame, 500, 299), stripe(4));
    assert_eq!(px_at(&frame, 500, 398), stripe(5));
    // C6 band slips out just above the head cap's top edge (496.5).
    assert_eq!(px_at(&frame, 500, 494), stripe(6));
    // Head cap covers the body's lower reach (body bottom = head_y − 44).
    assert_eq!(px_at(&frame, 500, 540), GREEN);
    assert_eq!(px_at(&frame, 500, 600), (0, 0, 0), "nothing below the head cap");
}

/// the core regression: with the tail far ABOVE the screen top the tile
/// phase must keep scrolling from the OFF-SCREEN tail position
/// (true_top = −253.5 at now=2400), not re-root at the clip edge. Rows 2/59
/// show tile-2/3 stripes (C8/C4); a max(0,·) clamp would re-anchor tile 0
/// at the screen top and show C0 there instead. The rotated tail cap stays
/// fully off-screen (its colours appear nowhere on the visible top).
#[test]
fn ln_body_phase_survives_tail_above_screen() {
    let mut renderer = ln_renderer(&[]);
    let notes = ln_chart();
    let params = FrameParams {
        now_ms: 2400.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    // Tiles from the unclamped tail at −253.5: origins … −73.5, 16.5, 106.5.
    assert_eq!(px_at(&frame, 500, 2), stripe(8), "phase continues from the off-screen tail");
    assert_eq!(px_at(&frame, 500, 59), stripe(4));
    // Falling head cap bottom-anchored at head_y = 166.5.
    assert_eq!(px_at(&frame, 500, 110), GREEN);
    // No early tail entry: rows near the top are body stripes, not the
    // tail cap's cyan/magenta (implied by the exact C8/C4 asserts above).
}

/// held, style 1: the pattern keeps flowing DOWN at scroll speed (the
/// "卷纸滚落") and is clipped at the body end at the line instead of
/// piling up. t1=3200 → tail_y = 418.5; t2=3300, Δt=100ms × 0.84px/ms =
/// 84.0px. Held tail cap still renders rotated 180°.
#[test]
fn held_ln_pattern_flows_down_and_clips_at_the_line() {
    let mut renderer = ln_renderer(&[]);
    let notes = ln_chart();
    let mut held = HashSet::new();
    held.insert((0usize, 0usize));
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize));
    let params = |now: f32| FrameParams {
        now_ms: now,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0b0001,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let f1 = renderer.render(&notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3200.0));
    let f2 = renderer.render(&notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3300.0));

    // The C4 band sits at row 457 at t1 and exactly 84px lower at t2.
    assert_eq!(px_at(&f1, 500, 457), stripe(4), "C4 band at t1");
    assert_eq!(px_at(&f1, 500, 541), stripe(3), "not C4 yet at t1");
    assert_eq!(px_at(&f2, 500, 541), stripe(4), "band scrolled down v·Δ = 84px");
    // Held tail cap rotated 180° (t1 cap [328.5, 418.5]).
    assert_eq!(px_at(&f1, 500, 350), MAGENTA);
    assert_eq!(px_at(&f1, 500, 395), CYAN);
    assert_eq!(px_at(&f2, 500, 440), MAGENTA);
    assert_eq!(px_at(&f2, 500, 480), CYAN);
    // Held head cap is VISIBLE, pinned at the line: it covers the body's
    // reach-under band (bottom 626.5) and sits under the pressed receptor
    // square (top at 480u − col_w = 630) — stable z-order.
    assert_eq!(px_at(&f1, 500, 628), GREEN, "held head cap pinned at the line");
    assert_eq!(px_at(&f2, 500, 628), GREEN);
    assert_eq!(px_at(&f1, 500, 640), (80, 160, 255), "pressed receptor");
}

/// guard: a fully transparent tail (投皮 convention — some skins ship
/// 1×1 or 128×1 tails) cannot cover the seam overlap, so the body must stop
/// exactly at tail_y: the tiler must NOT walk a tile up past the anchor
/// (that exposed the previous body tile's bottom slice as a stray band/line
/// above the tail anchor — the "default asset" rectangle / 1px white line).
#[test]
fn transparent_tail_leaves_no_band_above_the_tail_anchor() {
    let transparent = png_bytes(10, 10, |_, _| [0, 0, 0, 0]);
    let probe = ln_fixture_with_tail(transparent, &[]);
    let loaded = skin::load_with(&probe, 4);
    let mut renderer = StageRenderer::with_probe(&loaded, &probe);
    let notes = ln_chart();
    let params = FrameParams {
        now_ms: 2900.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    // Body starts exactly at tail_y = 166.5: stripe C0 right below it…
    assert_eq!(px_at(&frame, 500, 169), stripe(0), "body anchored at tail_y");
    // …and NOTHING above the anchor: no walk-back band, no cap ink.
    assert_eq!(px_at(&frame, 500, 160), (0, 0, 0));
    assert_eq!(px_at(&frame, 500, 120), (0, 0, 0));
    assert_eq!(px_at(&frame, 500, 90), (0, 0, 0));
    // The opaque head cap keeps its seam reach on the head side.
    assert_eq!(px_at(&frame, 500, 540), GREEN);
}

/// stable draws the tail sprite whenever it is on screen — the tail cap
/// must render even while the falling head is far below the canvas bottom
/// (a both-ends-on-screen gate would hide the cap of a long falling LN).
/// Head t=1000, tail t=6000, now=5900 → tail_y = 586.5px on
/// screen, head_y ≈ 4786px off-screen; cap spans [496.5, 586.5].
#[test]
fn falling_tail_cap_renders_while_head_is_below_the_screen() {
    let chart_text = "osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,1000,128,0,6000:0:0:0:
";
    let chart = Beatmap::parse(chart_text).unwrap();
    let notes = osr_reply_loader::judge::note_data(&chart).unwrap();
    let mut renderer = ln_renderer(&[]);
    let params = FrameParams {
        now_ms: 5900.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    // Vertically flipped cap: texture's bottom half (magenta) on top…
    assert_eq!(px_at(&frame, 500, 520), MAGENTA, "falling tail cap visible");
    assert_eq!(px_at(&frame, 500, 570), CYAN);
    // …X preserved (marker column stays on the column's left edge).
    assert_eq!(px_at(&frame, 464, 520), (240, 240, 240));
    assert_eq!(px_at(&frame, 545, 520), MAGENTA);
    // Body stripes continue right below the cap (C0 at 586.5, C1 at 595.5,
    // C3 at 613.5 — receptors only start at 630).
    assert_eq!(px_at(&frame, 500, 600), stripe(1));
    assert_eq!(px_at(&frame, 500, 620), stripe(3));
}

/// Style 2 anchors the pattern at the HEAD end: held, it freezes at the
/// line (钉线) instead of scrolling — the same rows show the same stripes
/// across Δt (tile bottoms stay at the pinned head_y = 670.5).
#[test]
fn note_body_style_two_pins_the_pattern_at_the_line_when_held() {
    let mut renderer = ln_renderer(&[("NoteBodyStyle", "2")]);
    let notes = ln_chart();
    let mut held = HashSet::new();
    held.insert((0usize, 0usize));
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize));
    let params = |now: f32| FrameParams {
        now_ms: now,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0b0001,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let f1 = renderer.render(&notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3200.0));
    let f2 = renderer.render(&notes, &hidden, &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3300.0));

    // Visible band [502.5, 580.5] (below the falling tail cap, above the
    // pinned head cap) shows the identical head-anchored grid at t1/t2.
    assert_eq!(px_at(&f1, 500, 510), stripe(2), "C2 near the line at t1");
    assert_eq!(px_at(&f2, 500, 510), stripe(2), "pinned: unchanged across Δt");
    assert_eq!(px_at(&f1, 500, 546), stripe(6));
    assert_eq!(px_at(&f2, 500, 546), stripe(6));
    assert_eq!(px_at(&f1, 500, 628), GREEN, "held head cap pinned at the line");
}

/// a long LN must keep rendering after its head ROW has scrolled far
/// past: first_visible_row's lookback must cover the chart's longest hold.
/// Head t=1000, tail t=6000, now=5000 — a fixed 2s cushion would bound
/// the window at 2202 > 1000 and the whole LN would vanish mid-air with its
/// tail still above the screen. The unclamped tail sits at y = −169.5, so
/// the stripes continue from there (C9 at row 95, C3 at row 400).
#[test]
fn long_ln_survives_its_head_row_leaving_the_lookback() {
    let chart_text = "osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,1000,128,0,6000:0:0:0:
";
    let chart = Beatmap::parse(chart_text).unwrap();
    let notes = osr_reply_loader::judge::note_data(&chart).unwrap();
    assert_eq!(notes.max_hold_ms, 5000.0);
    let mut renderer = ln_renderer(&[]);
    let params = FrameParams {
        now_ms: 5000.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    assert_eq!(px_at(&frame, 500, 95), stripe(9), "LN kept rendering past the old cushion");
    assert_eq!(px_at(&frame, 500, 400), stripe(3), "phase still anchored at the off-screen tail");
}

/// a stray opaque texel on an otherwise transparent canvas (投皮 tails:
/// 1000² with ONE opaque pixel) must NOT fool the seam
/// guard — coverage, not existence, decides. The body stops at tail_y and
/// nothing is drawn above the anchor.
#[test]
fn stray_opaque_texel_tail_leaves_no_band_above_the_tail_anchor() {
    let sneaky = png_bytes(100, 100, |x, y| if x == 0 && y == 99 { [0, 0, 0, 255] } else { [0, 0, 0, 0] });
    let probe = ln_fixture_with_tail(sneaky, &[]);
    let loaded = skin::load_with(&probe, 4);
    let mut renderer = StageRenderer::with_probe(&loaded, &probe);
    let notes = ln_chart();
    let params = FrameParams {
        now_ms: 2900.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    assert_eq!(px_at(&frame, 500, 169), stripe(0), "body anchored at tail_y");
    assert_eq!(px_at(&frame, 500, 160), (0, 0, 0), "no walk-back band");
    assert_eq!(px_at(&frame, 500, 120), (0, 0, 0));
}

/// held head: VISIBLE and pinned at the line. An early press (2900, head
/// still above the line) keeps falling and must NOT pin; a late press
/// (3060, head already past the line) snaps back up to the line; a clean
/// hold (3200) sits pinned — min(free_fall, line) does all three.
#[test]
fn held_head_freezes_at_the_line_only_on_arrival() {
    let mut renderer = ln_renderer(&[]);
    let notes = ln_chart();
    let mut held = HashSet::new();
    held.insert((0usize, 0usize));
    let params = |now: f32| FrameParams {
        now_ms: now,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0b0001,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    // Early press: head cap still falling (green at [496.5, 586.5]), and
    // nothing is pinned at the line yet.
    let early = renderer.render(&notes, &HashSet::new(), &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(2900.0));
    assert_eq!(px_at(&early, 500, 540), GREEN, "early press: head still falling");
    assert_eq!(px_at(&early, 500, 620), (0, 0, 0), "no early pin at the line");
    // Late press: head free position would be y=712.5 (below the line) —
    // it snaps back: cap [580.5, 670.5] over the body.
    let late = renderer.render(&notes, &HashSet::new(), &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3060.0));
    assert_eq!(px_at(&late, 500, 600), GREEN, "late press snaps the head to the line");
    // Clean hold: pinned at [580.5, 670.5], over the body, under the
    // receptors.
    let pin = renderer.render(&notes, &HashSet::new(), &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3200.0));
    assert_eq!(px_at(&pin, 500, 600), GREEN);
}

/// Troll-sized body tile (投皮 128×40000 dialect) × back-to-back
/// long→short holds on one column: the long body grows the pooled scratch
/// FIRST, then the next hold reuses it. Regression geometry:
/// the troll tail is FULLY TRANSPARENT (tail_covers=false → no seam
/// reach-under → body_top = tail_y → tile phase = 0), so the FIRST giant
/// tile covers [0, +∞) of the pool — a pool reused across holds without
/// resetting paints art past the head cap. Asserts the
/// smear band below the pinned head stays column-floor black.
#[test]
fn giant_tile_pool_reuse_never_smears_past_a_short_hold() {
    // Body: 10×4000, fully striped (one tile = 90px·400 = 36000px tall on
    // screen — no transparent padding: the pool-painting phase needs the
    // art to start at tile row 0, as on real troll skins).
    let giant_body = png_bytes(10, 4000, |_, y| {
        let c = STRIPES[(y % 10) as usize];
        [c[0], c[1], c[2], 255]
    });
    // Troll tail: fully transparent (投皮 dialect) — hides the
    // tail cap AND kills the seam reach-under, pinning the tile phase
    // at 0. The fallback receptor would cover the smear band, so it is
    // hidden too (KeyImage{i}/KeyImage{i}D → 1×1 clear).
    let tail = png_bytes(1, 1, |_, _| [0, 0, 0, 0]);
    let clear = png_bytes(1, 1, |_, _| [0, 0, 0, 0]);
    let probe = ln_fixture_with_tail(
        tail,
        &[("KeyImage0", "keyclear"), ("KeyImage0D", "keyclear")],
    );
    let probe = move |name: &str| {
        if name == "body.png" {
            Some(giant_body.clone())
        } else if name == "keyclear.png" {
            Some(clear.clone())
        } else {
            probe(name)
        }
    };
    let loaded = skin::load_with(&probe, 4);
    let mut renderer = StageRenderer::with_probe(&loaded, &probe);
    // LN1: head 3000 tail 8000 (long — grows the pool to ~627 rows);
    // LN2: head 10000 tail 10500 (500ms hold, body window ~208px — tall
    // enough to clear the cap reach-under, short enough to reuse the
    // oversized pool).
    let chart_text = "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,3000,128,0,8000:0:0:0:
64,192,10000,128,0,10500:0:0:0:
";
    let notes = note_data(&Beatmap::parse(chart_text).unwrap()).unwrap();
    let params = |now: f32| FrameParams {
        now_ms: now,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0b0001,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let mut held1 = HashSet::new();
    held1.insert((0usize, 0usize)); // LN1 (row 0)
    // Frame A: hold LN1 — the body window is ~626px tall, the pool grows.
    let _a = renderer.render(&notes, &HashSet::new(), &held1, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(3200.0));
    // Frame B: LN2 (row 2 — tails occupy rows too) held at the line.
    // Head cap [580.5, 670.5]; body stripes visible above it; whatever
    // the pool holds must NOT leak below the head cap.
    let mut held2 = HashSet::new();
    held2.insert((2usize, 0usize));
    let b = renderer.render(&notes, &HashSet::new(), &held2, &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(10200.0));
    assert_eq!(px_at(&b, 500, 600), GREEN, "short hold's head pinned at the line");
    // Tile phase 0 at body_top=tail_y: y=450 → source row (450−418.5)/9 = 3.
    assert_eq!(px_at(&b, 500, 450), stripe(3), "body stripes above the head cap");
    // The regression: pool rows past this hold's span smearing art below
    // the head cap. Must stay column-floor black.
    assert_eq!(px_at(&b, 500, 680), (0, 0, 0), "no pooled smear right under the head");
    assert_eq!(px_at(&b, 500, 715), (0, 0, 0), "no pooled smear near the playfield bottom");
}

/// COMPLETED hold (head hit, tail reached the line): the whole LN —
/// head cap, body, tail cap — vanishes the instant the tail finishes.
/// A full-combo vibro roll must read as "hit then gone", not a stream of
/// finished holds scrolling out like misses. Control: the SAME instant
/// with the head never hit (plain miss) keeps the tail cap + body
/// falling visibly.
#[test]
fn completed_hold_vanishes_but_a_missed_one_keeps_falling() {
    // Transparent receptors (投皮 dialect) so the judgement-line area is
    // not covered by the fallback receptor block.
    let clear = png_bytes(1, 1, |_, _| [0, 0, 0, 0]);
    let base = ln_fixture(&[("KeyImage0", "keyclear"), ("KeyImage0D", "keyclear")]);
    let probe = move |name: &str| {
        if name == "keyclear.png" {
            Some(clear.clone())
        } else {
            base(name)
        }
    };
    let loaded = skin::load_with(&probe, 4);
    let mut renderer = StageRenderer::with_probe(&loaded, &probe);
    let notes = ln_chart();
    // At now=3520 the tail (3500) is 20ms past the line: tail_y =
    // (447+11.2)·1.5 ≈ 687.3, vflipped cap spans [597.3, 687.3] (MAGENTA
    // upper half / CYAN lower half). With the head hit (hidden) the
    // finished hold must be GONE; with the head never hit (plain miss)
    // it keeps falling at the same instant.
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize));
    let params = FrameParams {
        now_ms: 3520.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let done = renderer.render(&notes, &hidden, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    assert_eq!(px_at(&done, 500, 620), (0, 0, 0), "finished hold: no tail cap");
    assert_eq!(px_at(&done, 500, 660), (0, 0, 0), "finished hold: no tail cap lower half");
    // Control — plain miss at the same instant: the tail cap still falls.
    let missed = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    assert_eq!(px_at(&missed, 500, 620), MAGENTA, "missed hold keeps falling");
    assert_eq!(px_at(&missed, 500, 660), CYAN, "missed tail cap lower half");
}

/// re-grabbed hold: the head does NOT come back and the body is NOT
/// truncated back above the line — it keeps its free-fall position and
/// covers the judgement line (receptor square still paints over it) until
/// the LN scrolls off. The tail cap keeps rendering.
#[test]
fn regrabbed_head_stays_gone_and_body_crosses_the_line() {
    let mut renderer = ln_renderer(&[]);
    let notes = ln_chart();
    let mut reheld = HashSet::new();
    reheld.insert((0usize, 0usize));
    let params = FrameParams {
        now_ms: 3200.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0b0001,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &reheld, &HashSet::new(), &HashSet::new(), &params);
    // Tail cap still renders (rotated), band positions unchanged.
    assert_eq!(px_at(&frame, 500, 350), MAGENTA);
    assert_eq!(px_at(&frame, 500, 395), CYAN);
    // Head cap zone [580.5, 670.5] shows BODY stripes, not a head cap…
    assert_eq!(px_at(&frame, 500, 590), stripe(9), "no head cap on a regrab");
    assert_eq!(px_at(&frame, 500, 600), stripe(0));
    // …and the body crosses the held-state clip line (626.5) all the way down:
    // row 628 is a body stripe (a held body would have ended at 626.5).
    assert_eq!(px_at(&frame, 500, 628), stripe(3), "body covers the line on a regrab");
}

/// released hold (caught once, then dropped): same never-return rule as
/// the re-grab — the head cap is GONE (a released short LN reads as "hit
/// then vanished", not a falling head circle) while body and tail keep
/// free-falling across the line. A PLAIN missed head (never caught) stays
/// visible — that fall IS stable's miss look.
#[test]
fn released_head_stays_gone_but_a_missed_head_still_falls() {
    let mut renderer = ln_renderer(&[]);
    let notes = ln_chart();
    let mut dropped = HashSet::new();
    dropped.insert((0usize, 0usize));
    let params = FrameParams {
        now_ms: 3200.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let frame = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &dropped, &HashSet::new(), &params);
    // hold break（断连）= stable 的 hold break 变灰：tail/body 灰化
    // 继续下落，head cap 消失。
    let g = |c: (u8, u8, u8)| -> (u8, u8, u8) {
        (
            (c.0 as f32 * 169.0 / 255.0) as u8,
            (c.1 as f32 * 169.0 / 255.0) as u8,
            (c.2 as f32 * 169.0 / 255.0) as u8,
        )
    };
    assert_eq!(px_at(&frame, 500, 350), g(MAGENTA), "灰化 tail cap 仍渲染");
    assert_eq!(px_at(&frame, 500, 590), g(stripe(9)), "灰化 body（无 head cap）");
    assert_eq!(px_at(&frame, 500, 628), g(stripe(3)), "灰化 body 继续自由下坠");
    // Control: a frame with NO state but the VISUAL-miss set (plain miss)
    // shows the head cap free-falling — GRAYED (miss 即 DarkGray 乘)。
    let mut missed_set = HashSet::new();
    missed_set.insert((0usize, 0usize));
    let missed = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &missed_set, &FrameParams {
        now_ms: 2900.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    });
    assert_eq!(px_at(&missed, 500, 540), g(GREEN), "plain miss head 灰化可见");
}

#[test]
fn column_rgba_blends_over_the_dimmed_background() {
    let skin = ln_fixture(&[("Colour1", "0,0,0,0"), ("Colour2", "255,140,0"), ("Colour3", "200,100,60,128")]);
    let bg = png_bytes(2, 2, |_, _| [80, 60, 40, 255]);
    let probe = |name: &str| if name == "__bg__.png" { Some(bg.clone()) } else { skin(name) };
    let mut renderer = StageRenderer::with_probe(&skin::load_with(&probe, 4), &probe);
    let mut params = stage_params(true, 0.0);
    for brightness in [1.0, 0.5, 0.0] {
        params.bg_brightness = brightness;
        let pixels = renderer.static_layer_rgba(&params);
        let pixel = |x: usize| &pixels[(100 * 1280 + x) * 4..][..4];
        let background = pixel(300);
        assert_eq!(background[0], (80.0 * brightness) as u8);
        assert_eq!(pixel(500), background, "transparent lane");
        assert_eq!(pixel(600), [255, 140, 0, 255], "RGB is opaque");
        // LegacyColourCompatibility.ApplyWithDoubledAlpha: 128 becomes 64.
        for (channel, value) in [200, 100, 60].into_iter().enumerate() {
            let expected = (value * 64 + u32::from(background[channel]) * 191) / 255;
            assert!(u32::from(pixel(680)[channel]).abs_diff(expected) <= 1);
        }
        assert_eq!(pixel(770), [0, 0, 0, 255], "missing Colour4");
    }
}

#[test]
fn uniform_lane_fill_has_no_seams_at_fractional_boundaries() {
    let ini = b"[Mania]\nKeys: 4\nColumnWidth: 59\nColumnSpacing: 0\nColumnLineWidth: 0\n";
    let probe = |name: &str| (name == "skin.ini").then(|| ini.to_vec());
    let mut renderer = StageRenderer::with_probe(&skin::load_with(&probe, 4), &probe);
    let params = stage_params(true, 0.0);
    // At 720p the inner boundaries are 551.5, 640 and 728.5.
    for alpha in [128, 255] {
        renderer.set_lane_colours(&LaneColours {
            mode: LaneColourMode::Uniform,
            uniform: [220, 90, 30, alpha],
            individual: Default::default(),
        });
        let pixels = renderer.static_layer_rgba(&params);
        let row = &pixels[(1280 * 100 + 480) * 4..(1280 * 100 + 800) * 4];
        for (x, pixel) in row.chunks_exact(4).enumerate() {
            assert_eq!(pixel, &row[..4], "x = {}, alpha = {alpha}", 480 + x);
        }
    }
}

#[test]
fn manual_lane_colours_are_linear_scoped_and_cached() {
    let mut renderer = ln_renderer(&[("Colour1", "0,0,0,0"), ("Colour2", "12,34,56")]);
    let params = stage_params(true, 0.0);
    let mut colours = LaneColours {
        mode: LaneColourMode::Uniform,
        uniform: [210, 110, 62, 128],
        individual: [
            (4, vec![Some([80, 90, 100, 255]), None, Some([0; 4]), None]),
            (7, vec![Some([255; 4]); 7]),
        ]
        .into(),
    };
    let mut sample = |palette: &LaneColours| {
        renderer.set_lane_colours(palette);
        let pixels = renderer.static_layer_rgba(&params);
        let samples = [500, 600, 680, 770].map(|x| {
            let i = (100 * 1280 + x) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        });
        (samples, renderer.cached_static_layer().unwrap().3)
    };
    let (all, version) = sample(&colours);
    assert_eq!(all, [[110, 60, 37]; 4]);
    assert_eq!(sample(&colours).1, version);
    colours.mode = LaneColourMode::Individual;
    let (lanes, per_lane) = sample(&colours);
    assert_eq!(lanes, [[80, 90, 100], [12, 34, 56], [10, 10, 12], [0; 3]]);
    assert_eq!(per_lane, version + 1);
    colours.individual.remove(&7);
    assert_eq!(sample(&colours).1, per_lane);
    colours.mode = LaneColourMode::Skin;
    let (skin, restored) = sample(&colours);
    assert_eq!(skin, [[10, 10, 12], [12, 34, 56], [0; 3], [0; 3]]);
    assert_eq!(restored, per_lane + 1);
    colours.mode = LaneColourMode::Individual;
    colours.individual.remove(&4);
    assert_eq!(sample(&colours), (skin, restored));
}

#[test]
fn a_tail_cannot_peek_through_the_lower_corners_of_a_held_head() {
    let notes = ln_chart();
    let empty = HashSet::new();
    let hit = HashSet::from([(0, 0)]);
    for flip in ["0", "1"] {
        let extra = [
            ("NoteFlipWhenUpsideDownT", flip),
            ("NoteImage0H", "note"),
            ("KeyImage0", "blank"),
            ("KeyImage0D", "blank"),
        ];
        let files = ln_fixture(&extra);
        // The exposed side strips model the transparent corners of a round head.
        let probe = |name: &str| match name {
            "note.png" => Some(png_bytes(10, 10, |x, _| {
                if (2..8).contains(&x) { [0, 200, 0, 255] } else { [0; 4] }
            })),
            "blank.png" => Some(png_bytes(1, 1, |_, _| [0; 4])),
            _ => files(name),
        };
        let mut renderer = StageRenderer::with_probe(&skin::load_with(&probe, 4), &probe);
        let mut p = stage_params(true, 0.0);
        for (now, held) in [(3490.0, true), (3490.0, false), (3500.0, true), (3510.0, true)] {
            p.now_ms = now;
            p.pressed = u16::from(held);
            let frame = renderer.render(
                &notes, &hit, if held { &hit } else { &empty }, &empty, &empty, &empty, &p,
            );
            assert_eq!(px_at(&frame, 500, 650), GREEN);
            assert_eq!(px_at(&frame, 473, 605), if flip == "1" { MAGENTA } else { CYAN });
            assert_eq!(px_at(&frame, 473, 650), (0, 0, 0), "tail leaked at {now}");
        }
    }
}

/// ReleaseAccepted (release within the tail window): the LN keeps its
/// held LOOK — head pinned at the line, body shrinking — until the tail
/// reaches the line, where it vanishes (stable on-screen behaviour:
/// releasing ~100ms early reads identical to holding; the release itself
/// is invisible). Dropping the head into free fall the moment the key
/// lifts is the miss look, not this. Control: a plain miss at the same
/// instant has the head in free fall (off-screen) with body stripes
/// through the cap zone.
#[test]
fn release_within_window_keeps_the_held_look_until_the_tail_lands() {
    let mut renderer = ln_renderer(&[]);
    let notes = ln_chart();
    // now=3300: head (3000) past the line, tail (3500) still above it.
    // Head hit (hidden), NO held latch.
    let mut hidden = HashSet::new();
    hidden.insert((0usize, 0usize));
    let params = FrameParams {
        now_ms: 3300.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let settled = renderer.render(&notes, &hidden, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    // Head pinned: cap spans [580.5, 670.5]. Body stripe at y=550
    // (between the tail cap at [412.5, 502.5] and the head cap).
    assert_eq!(px_at(&settled, 500, 600), GREEN, "release keeps the head pinned");
    // Tile phase = tail_up (46px) while tail_covers: y=550 sits in the
    // second tile at source row 5.
    assert_eq!(px_at(&settled, 500, 550), stripe(5), "body still shrinking to the line");
    // Control — plain miss at the same instant: the head free-falls
    // (y=922.5, off-screen) and body stripes run through the cap zone.
    let missed = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    assert_eq!(px_at(&missed, 500, 610), stripe(2), "missed head free-falls past the line");
}

/// Animation acceptance (stable `-N` frame naming): a two-frame note
/// animates on the chart clock at the config-framerate default (2 frames →
/// 500ms each); an animated kind must not leak to its static siblings, and
/// the frame bytes must arrive through the SAME probe as statics (the wasm
/// manifest rule).
#[test]
fn animated_note_cycles_frames_by_chart_time() {
    let chart = Beatmap::parse(
        "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,1000,1,0,0:0:0:0:
192,192,1000,1,0,0:0:0:0:
",
    )
    .unwrap();
    let notes = note_data(&chart).unwrap();

    let frame_png = |rgb: [u8; 3]| {
        let mut pm = tiny_skia::Pixmap::new(8, 8).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255));
        pm.encode_png().unwrap()
    };
    let mut files: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
    files.insert("skin.ini".into(), "[Mania]\nKeys: 4\n".as_bytes().to_vec());
    files.insert("mania-note1-0.png".into(), frame_png([255, 0, 0]));
    files.insert("mania-note1-1.png".into(), frame_png([0, 0, 255]));
    let probe = |name: &str| files.get(name).cloned();
    let skin = skin::load_with(&probe, 4);
    let mut renderer = StageRenderer::with_probe(&skin, &probe);

    // Default layout: hit 402u, col0 spans 260..290u → px 390..435
    // (centre 412), scale 1.5. Bottom edge = 402 − (1000−now)×0.56 units.
    let params = |now: f32| FrameParams {
        now_ms: now,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    // Colour census over the premultiplied buffer (solid colours survive
    // premultiplication unchanged) — robust to stage-centering arithmetic.
    let census = |f: &tiny_skia::Pixmap, rgb: [u8; 3]| {
        f.data()
            .chunks_exact(4)
            .filter(|p| [p[0], p[1], p[2]] == rgb)
            .count()
    };

    // now=450 → floor(450/500)=0 → frame 0 (red) on the cap square.
    let f0 = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(450.0));
    assert!(census(&f0, [255, 0, 0]) > 400, "frame 0 (red) on screen at t<500ms");
    assert_eq!(census(&f0, [0, 0, 255]), 0, "frame 1 hidden at t<500ms");
    // now=600 → floor(600/500)=1 → frame 1 (blue).
    let f1 = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(600.0));
    assert!(census(&f1, [0, 0, 255]) > 400, "frame 1 (blue) on screen at 500ms ≤ t < 1s");
    assert_eq!(census(&f1, [255, 0, 0]), 0, "frame 0 hidden at t≥500ms");

    // Column 1's note (mania-note2, no frames) stays the static fallback —
    // animation resolves per element, never across kinds.
    assert!(census(&f0, [220, 90, 160]) > 400, "static sibling keeps fallback");
}

/// Light elements (geometry + fades): stage light = column-wide ×
/// texture-native height, bottom on LightPosition, multiplicative, 250ms
/// fade + squash on the key-release edge; lightingN = texture-sized
/// additive flash (80/120ms); lightingL = texture-sized additive glow,
/// 80ms fade-in on the hold-start edge, 120ms fade-out on the release
/// edge, frame frozen at release.
#[test]
fn lights_draw_with_their_blend_modes() {
    let frame_png = |rgb: [u8; 3]| {
        let mut pm = tiny_skia::Pixmap::new(8, 8).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255));
        pm.encode_png().unwrap()
    };
    let mut files: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
    // Column 0 tinted white (the multiplicative light visibly darkens it);
    // the others stay default black. Lighting widths 90 → scale 3 → the
    // 8px textures draw at 15 units (22.5px).
    files.insert(
        "skin.ini".into(),
        "[Mania]\nKeys: 4\nColour1: 255,255,255\nLightingNWidth: 90\nLightingLWidth: 90\n"
            .as_bytes()
            .to_vec(),
    );
    files.insert("mania-stage-light-0.png".into(), frame_png([64, 64, 64]));
    files.insert("lightingn-0.png".into(), frame_png([0, 255, 0]));
    files.insert("lightingl-0.png".into(), frame_png([0, 255, 0]));
    // Second frame at half green: the fade-out must FREEZE the frame clock
    // at the release instant — a continuing clock would land on frame 1 and
    // read (220, 133, 160) instead of (220, 175, 160) below.
    files.insert("lightingl-1.png".into(), frame_png([0, 128, 0]));
    let probe = |name: &str| files.get(name).cloned();
    let skin = skin::load_with(&probe, 4);
    let mut renderer = StageRenderer::with_probe(&skin, &probe);

    // One LN in column 1 (head 3000, tail 3500).
    let chart = Beatmap::parse(
        "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
192,192,3000,128,0,3500:0:0:0:
",
    )
    .unwrap();
    let notes = note_data(&chart).unwrap();

    // Default geometry: hit 402u → 603px; LightPosition 413u → 619.5px;
    // col0 x 550..595 (centre 572), col1 595..640 (centre 617); the 8px
    // light textures draw 15u wide/tall (22.5px) at scale 3 width factor.
    let params = |now: f32, pressed: u16, flash: [f32; 4]| FrameParams {
        now_ms: now,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed,
        hit_elapsed_ms: flash.to_vec(),
        masks: Default::default(),
        light_fx: LightFx {
            since_hold_start_ms: vec![f32::MAX; 4],
            since_hold_release_ms: vec![f32::MAX; 4],
            since_key_release_ms: vec![f32::MAX; 4],
        },
        hub: None,
        bg_brightness: 1.0,
    };
    const NOHIT: f32 = f32::MAX;

    // 1) Stage light: pressed col0 darkens its white column to 64 inside
    //    the texture-native band (7.5px tall, bottom on 619.5); outside it
    //    and when unpressed the column stays 255.
    let off = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(2000.0, 0, [NOHIT; 4]));
    assert_eq!(px_at(&off, 572, 616), (255, 255, 255), "unpressed column keeps its tint");
    let on = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(2000.0, 0b0001, [NOHIT; 4]));
    assert_eq!(px_at(&on, 572, 616), (64, 64, 64), "stage light multiplies its band");
    assert_eq!(px_at(&on, 572, 200), (255, 255, 255), "no full-canvas stretch");

    // 2) Release fade at 125ms: alpha & squash both 0.5 → f = 255 − 191×0.5
    //    ≈ 160, band half as tall (615.75..619.5).
    let mut fading = params(2000.0, 0, [NOHIT; 4]);
    fading.light_fx.since_key_release_ms = vec![NOHIT, NOHIT, NOHIT, NOHIT];
    fading.light_fx.since_key_release_ms[0] = 125.0;
    let fade = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &fading);
    assert_eq!(px_at(&fade, 572, 617), (160, 160, 160), "release fades + squashes");
    assert_eq!(px_at(&fade, 572, 613), (255, 255, 255), "squash pulls the band's top edge down");
    // Past the 250ms window: back to the clean column.
    let mut gone = params(2000.0, 0, [NOHIT; 4]);
    gone.light_fx.since_key_release_ms = vec![300.0, NOHIT, NOHIT, NOHIT];
    let gone = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &gone);
    assert_eq!(px_at(&gone, 572, 616), (255, 255, 255), "fade window closed");

    // 3) lightingN on col1 at elapsed 40ms: α = 0.5 → black + green×0.5,
    //    sampled inside the 22.5px glow (x 606..628) above the cap-free
    //    head (head not held, still above the canvas top at now=2000).
    let flash = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(2000.0, 0, [NOHIT, 40.0, NOHIT, NOHIT]));
    assert_eq!(px_at(&flash, 617, 603), (0, 128, 0), "hit flash adds at half fade");
    assert_eq!(px_at(&flash, 650, 603), (0, 0, 0), "glow keeps the texture's own width");
    let late = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params(2000.0, 0, [NOHIT, 300.0, NOHIT, NOHIT]));
    assert_eq!(px_at(&late, 617, 603), (0, 0, 0), "flash is gone past the window");

    // 4) lightingL while the col1 hold is down (start edge 200ms ago →
    //    full alpha): the glow sits INSIDE the pinned pink cap now —
    //    additive sums over it.
    let mut held = HashSet::new();
    held.insert((0usize, 1usize));
    let mut holding = params(3200.0, 0b0010, [NOHIT; 4]);
    holding.light_fx.since_hold_start_ms = vec![f32::MAX, 200.0, f32::MAX, f32::MAX];
    let hold = renderer.render(&notes, &HashSet::new(), &held, &HashSet::new(), &HashSet::new(), &HashSet::new(), &holding);
    assert_eq!(px_at(&hold, 617, 600), (220, 255, 160), "hold glow sums over the pinned cap");
    assert_eq!(px_at(&hold, 617, 610), (0, 255, 0), "glow below the line over the black column");

    // 5) Release fade-out at 80ms (α = 1/3), no longer held: half glow
    //    over the falling body (purple fallback), frame FROZEN at the
    //    release instant (frame_elapsed = 100 − 80 = 20ms → frame 0 red;
    //    a continuing clock would read 100ms → frame 1 half-green →
    //    (120, 133, 200) and fail this assert).
    let mut released = params(3200.0, 0, [NOHIT; 4]);
    released.light_fx.since_hold_start_ms = vec![f32::MAX, 100.0, f32::MAX, f32::MAX];
    released.light_fx.since_hold_release_ms = vec![f32::MAX, 80.0, f32::MAX, f32::MAX];
    let rel = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &released);
    assert_eq!(px_at(&rel, 617, 600), (120, 145, 200), "release fades the glow out, frame clock frozen");
}

/// stage-hint 纹理中心锚——内容偏下的合成贴图应当
/// 骑在判定线上（下半露出），而非被“内容底边锚”整体抬到线上方。
#[test]
fn stage_hint_anchors_on_its_texture_centre() {
    // hint 贴图：上半透明、下半纯白（内容底边=纹理底边≠纹理中心）。
    let hint_png = png_bytes(8, 8, |_, y| {
        if y >= 4 {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 0]
        }
    });
    let mut files: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
    files.insert("skin.ini".into(), "[Mania]\nKeys: 4\n".as_bytes().to_vec());
    files.insert("mania-stage-hint.png".into(), hint_png);
    let probe = |name: &str| files.get(name).cloned();
    let skin = skin::load_with(&probe, 4);
    let mut renderer = StageRenderer::with_probe(&skin, &probe);

    let params = FrameParams {
        now_ms: 0.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: true,
        stage_pan_x: 0.0,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: Default::default(),
    hub: None,
    bg_brightness: 1.0,
    };
    let chart = Beatmap::parse(
        "osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
448,192,10000,1,0,0:0:0:0:
",
    )
    .unwrap();
    let notes = note_data(&chart).unwrap();
    let f = renderer.render(&notes, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(), &params);
    let px = |x: usize, y: usize| {
        let d = f.data();
        let i = (y * f.width() as usize + x) * 4;
        (d[i], d[i + 1], d[i + 2])
    };
    // hit_y = 402×1.5 = 603；纹理高 8×1.5 = 12 → 中心锚铺展 597..609，
    // 白色内容（下半）= 603..609。内容底边锚会整体上移 6px（591..603）。
    // 取样 x=600：舞台内 1 号列中部（列区 550..730，避开 595/640 白列线）。
    assert_eq!(px(600, 600), (0, 0, 0), "content-bottom anchor is refuted: nothing above the line");
    assert_eq!(px(600, 606), (255, 255, 255), "texture centre anchors the white band below the line");
}

/// 卷速公式去 HitPosition 耦合的常数封死。
#[test]
fn scroll_speed_is_hitposition_independent() {
    use osr_reply_loader::render::scroll_speed_px_per_ms;
    let want = 480.0 * 28.0 / 13720.0;
    assert!(
        (scroll_speed_px_per_ms(28.0) - want).abs() < 1e-4,
        "480×S/13720 — a hit-scaled formula (402×S/13720=0.820) must fail this"
    );
}

#[test]
fn scroll_speed_preserves_distance_per_real_millisecond_at_each_rate() {
    use osr_reply_loader::render::{chart_scroll_speed_px_per_ms, scroll_speed_px_per_ms};

    let setting = 28.0;
    let real_ms = 40.0;
    let expected = scroll_speed_px_per_ms(setting) * real_ms;
    for rate in [0.75, 1.0, 1.5] {
        let chart_ms = real_ms * rate;
        let distance = chart_scroll_speed_px_per_ms(setting, rate) * chart_ms;
        assert!((distance - expected).abs() < 1e-4, "{rate}×: {distance} vs {expected}");
    }
}

// --- 轨道平移（播放页开关/滑块）--------------------------------------

fn stage_params(centered: bool, pan_x: f32) -> FrameParams {
    FrameParams {
        now_ms: 500.0,
        scroll_px_per_ms: 0.56,
        canvas_w: 1280,
        canvas_h: 720,
        stage_centered: centered,
        stage_pan_x: pan_x,
        pressed: 0,
        hit_elapsed_ms: Vec::new(),
        masks: Default::default(),
        light_fx: LightFx::default(),
        hub: None,
        bg_brightness: 1.0,
    }
}

/// 行 `y` 上首个等于 `rgb` 的像素 x（premultiplied 精确匹配；用于无 AA
/// 的整块填充色）。
fn first_px(data: &[u8], w: usize, y: usize, rgb: [u8; 3]) -> Option<usize> {
    (0..w).find(|&x| {
        let i = (y * w + x) * 4;
        data[i] == rgb[0] && data[i + 1] == rgb[1] && data[i + 2] == rgb[2]
    })
}

/// 行 `y` 上首个非 BG（静态层纯色填充 10,10,12）像素的 x——stage 左缘
/// 附近的第一个覆盖点（列线/小节线都从 stage 坐标起）。
fn first_non_bg(data: &[u8], w: usize, y: usize) -> Option<usize> {
    (0..w).find(|&x| {
        let i = (y * w + x) * 4;
        !(data[i] == 10 && data[i + 1] == 10 && data[i + 2] == 12)
    })
}

/// 手动平移以 osu 单位整体扳动 stage 坐标系（静态列线/动态受体
/// 同位移），并驱动静态层键失效重建；皮肤模式下平移被忽略。
#[test]
fn stage_pan_shifts_stage_and_rebuilds_static_layer() {
    let text = std::fs::read_to_string(HEHEHE_OSU).unwrap();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let chart = Beatmap::parse(text).unwrap();
    let notes = note_data(&chart).unwrap();
    let skin = skin::load(std::path::Path::new(MINI_4K), 4);
    let mut renderer = StageRenderer::new(&skin);

    // fixture @720p：scale 1.5、origin_x = (1280−960)/2 = 160px，舞台宽
    // 240u → 居中 stage_x = 200u（左缘 460px）；pan +64u ⇒ 全部 +96px。
    let p0 = stage_params(true, 0.0);
    let p64 = stage_params(true, 64.0);

    let l0 = renderer.static_layer_rgba(&p0).to_vec();
    let edge0 = first_non_bg(&l0, 1280, 100).expect("stage edge at y=100");
    let l64 = renderer.static_layer_rgba(&p64).to_vec();
    let edge64 = first_non_bg(&l64, 1280, 100).expect("stage edge at y=100");
    assert!(
        (edge64 as isize - edge0 as isize - 96).abs() <= 2,
        "static stage edge must shift +96px (got {edge0} → {edge64})"
    );

    // 动态层：受体 fallback 块（[40,40,48]，底边贴 playfield 底 720）同
    // 位移。三行取 min：小节线若覆盖某行不会同时盖三行。
    let empty = HashSet::new();
    let f0 = renderer.render(&notes, &empty, &empty, &empty, &empty, &empty, &p0);
    let f64 = renderer.render(&notes, &empty, &empty, &empty, &empty, &empty, &p64);
    let block_left = |pm: &tiny_skia::Pixmap| {
        [680usize, 700, 715]
            .iter()
            .filter_map(|&y| first_px(pm.data(), pm.width() as usize, y, [40, 40, 48]))
            .min()
            .expect("receptor fallback block (rows 680/700/715)")
    };
    let rec0 = block_left(&f0);
    let rec64 = block_left(&f64);
    assert!(
        (rec64 as isize - rec0 as isize - 96).abs() <= 2,
        "receptor block must shift with the stage (got {rec0} → {rec64})"
    );

    // 静态层键：同参复用（版本号不动）；pan 变即重建（版本号递增）。
    renderer.static_layer_rgba(&p0);
    let v0 = renderer.cached_static_layer().unwrap().3;
    renderer.static_layer_rgba(&p0);
    let v1 = renderer.cached_static_layer().unwrap().3;
    assert_eq!(v0, v1, "same key must reuse the cached layer");
    renderer.static_layer_rgba(&p64);
    let v2 = renderer.cached_static_layer().unwrap().3;
    assert_ne!(v1, v2, "pan change must rebuild the static layer");

    // 皮肤模式：ColumnStart 是 stable 屏幕空间坐标——折回 playfield 后
    // 列线左缘像素 = column_start×scale（mini-4k 200 → 300px，线左缘
    // 298.5）；pan 不影响静态层（字节完全相同）。
    let s0 = renderer.static_layer_rgba(&stage_params(false, 0.0)).to_vec();
    let edge_skin = first_non_bg(&s0, 1280, 100).expect("stage edge at y=100");
    assert!(
        (edge_skin as isize - 298).abs() <= 2,
        "skin mode walks the screen space (200×1.5=300px): got {edge_skin}"
    );
    let s64 = renderer.static_layer_rgba(&stage_params(false, 64.0)).to_vec();
    assert!(s0 == s64, "skin mode must ignore the manual pan");
}

#[test]
fn brightness_rebuilds_the_static_layer_only_when_the_effective_value_changes() {
    let skin = skin::load(std::path::Path::new(MINI_4K), 4);
    let mut renderer = StageRenderer::new(&skin);
    let mut params = stage_params(true, 0.0);
    let mut update = |brightness| {
        params.bg_brightness = brightness;
        renderer.static_layer_rgba(&params);
        renderer.cached_static_layer().unwrap().3
    };

    let full = update(1.0);
    assert_eq!(update(2.0), full);
    let half = update(0.5);
    assert_eq!(half, full + 1);
    assert_eq!(update(0.5), half);
    let dark = update(-0.5);
    assert_eq!(dark, half + 1);
    assert_eq!(update(0.0), dark);
    // Non-finite input falls back to the default brightness (0 = fully dimmed).
    for brightness in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(update(brightness), dark);
    }
}
