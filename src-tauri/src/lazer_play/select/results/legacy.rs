//! lazer source (2026.1223.1-lazer, MIT): osu.Game/Skinning/{LegacySkin,
//! IAnimatableSkinnable,Components/LegacyButton}.cs, osu.Game/Screens/Play/
//! {ReplayPlayer,HUD/SkinnableModDisplay}.cs and osu.Game/Screens/RankingV2/
//! Legacy/{LegacyRankingPanel,LegacyRankingBackgroundOverlay,LegacyRankingGrade,
//! LegacyRankingHealthGraph,LegacyRankingPerfectIndicator,LegacyRankingButton,
//! LegacyOnlineRankingButton}.cs.

use super::{
    Final, Pen, ResultsSpec, SelectSpec, accuracy::rotation, format_accuracy, place, progress,
    style,
};
use crate::{
    framework::easing::Easing,
    gpu::{
        SpriteBlend,
        quad::{Affine, Container, Quad},
    },
    lazer_play::{
        assets::FontUsage,
        hud::legacy::Digits,
        replay_overlay::{ReplaySpec, unscaled_icon_width},
        select::colours::{BLACK, Colour, WHITE, hex, opacity},
        select::details::truncate,
    },
};
use serde::{Deserialize, Serialize};

const SCALE: f32 = 1.6;
const INTER: FontUsage = FontUsage {
    family: "Inter",
    weight: "Regular",
};
const NORMAL: SpriteBlend = SpriteBlend::Normal;
const ADD: SpriteBlend = SpriteBlend::Additive;
const ELEMENT_DURATION: f64 = 300.0;
const GRADE_START: f64 = 8.0 * ELEMENT_DURATION;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LegacyAssets {
    pub modern: bool,
    pub score: Digits,
    pub online: String,
    pub button: [Option<usize>; 3],
    pub overlay: Option<usize>,
    pub title: Option<usize>,
    pub panel: Option<usize>,
    pub graph: Option<usize>,
    pub perfect: Option<usize>,
    pub replay: Option<usize>,
    pub elements: [Option<usize>; 8],
    pub health: Vec<[f32; 2]>,
}

fn played_by(name: &str, date: &str) -> String {
    let mut played = format!("Played by {name}");
    if !date.is_empty() {
        played.push_str(" on ");
        played.push_str(date);
    }
    played
}

fn header(spec: &ResultsSpec, name: &str) -> [String; 3] {
    [
        format!("{} - {} [{}]", spec.artist, spec.title, spec.difficulty),
        format!("Beatmap by {}", spec.creator),
        played_by(name, &spec.played_on),
    ]
}

fn header_name<'a>(
    pen: &Pen<'_, '_>,
    spec: &'a ResultsSpec,
    legacy: &LegacyAssets,
    width: f32,
) -> std::borrow::Cow<'a, str> {
    // Keep the date intact and clear both the right-aligned title texture
    // and its centred text fallback, leaving an 8-unit gap.
    let title = match legacy.title.and_then(|id| pen.assets.get(id)) {
        Some(tex) => 20.0 * SCALE + tex.width,
        None => 88.0 * SCALE + pen.measure(INTER, &spec.buttons[0], style(42.0))[0] * 0.5,
    };
    let font = style(16.0 * SCALE);
    let fixed = pen.measure(INTER, &played_by("", &spec.played_on), font)[0];
    let available = (width - title - (1.0 + 8.0) * SCALE - fixed).max(0.0);
    truncate(pen, INTER, &spec.username, font, available)
}

pub(super) fn texts(spec: &ResultsSpec) -> Vec<(FontUsage, String)> {
    let mut out: Vec<_> = header(spec, &spec.username).map(|s| (INTER, s)).into();
    out.push((INTER, "0123456789x.%MAXMISSXSABCDHPERFECT…".into()));
    out.extend(
        spec.titles
            .iter()
            .chain(&spec.buttons)
            .map(|s| (INTER, s.clone())),
    );
    if let Some(legacy) = &spec.legacy {
        out.push((INTER, legacy.online.clone()));
    }
    out.extend(
        spec.mods
            .iter()
            .map(|m| (FontUsage::torus("Bold"), m.extended.clone())),
    );
    out
}

fn centred(pen: &mut Pen<'_, '_>, at: Affine, text: &str, size: f32, alpha: f32) {
    let [w, h] = pen.measure(INTER, text, style(size));
    pen.text(
        place(at, -w * 0.5, -h * 0.5),
        INTER,
        text,
        style(size),
        opacity(WHITE, alpha),
        true,
        None,
    );
}

fn sprite(
    pen: &mut Pen<'_, '_>,
    at: Affine,
    index: Option<usize>,
    origin: [f32; 2],
    scale: f32,
    colour: Colour,
    blend: SpriteBlend,
) -> bool {
    let Some(tex) = index.and_then(|i| pen.assets.get(i)) else {
        return false;
    };
    let (w, h) = (tex.width * scale, tex.height * scale);
    pen.canvas.sprite(
        at,
        [-origin[0] * w, -origin[1] * h, w, h],
        tex,
        colour,
        blend,
    );
    true
}

fn number(
    pen: &mut Pen<'_, '_>,
    at: Affine,
    legacy: &LegacyAssets,
    text: &str,
    total: bool,
    alpha: f32,
) {
    let mut digits = legacy.score.clone();
    if legacy.modern && total {
        digits.overlap = -2.0;
    }
    let scale = if !total {
        1.12
    } else if legacy.modern {
        1.3
    } else {
        1.05
    };
    let at = at.compose(&Affine::rect(0.0, 0.0, scale, scale));
    let line = digits.layout(text, total, pen.assets);
    let colour = opacity(WHITE, alpha);
    if line.glyphs.len() != text.len() {
        if total {
            centred(pen, at, text, 52.0, alpha);
        } else {
            pen.text(at, INTER, text, style(43.0), colour, true, None);
        }
        return;
    }
    let at = if total {
        place(at, -line.size[0] * 0.5, -line.size[1] * 0.5)
    } else {
        at
    };
    line.draw(pen.canvas, at, colour, NORMAL);
}

// LegacyRankingPanel.updateTotalScoreText rolls unrevealed digits using
// RNG.Next. Derive them from real time so seeking and export agree.
fn score_text(score: i64, classic: bool, r: f64) -> String {
    let digits = if classic { 8 } else { 7 };
    let total = format!("{score:0digits$}");
    let mut state = (r * 0.06) as u32;
    total
        .chars()
        .enumerate()
        .map(|(i, digit)| {
            if (i as f64) < r / 500.0 {
                return digit;
            }
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            char::from(b'0' + ((state >> 16) % 10) as u8)
        })
        .collect()
}

fn panel(
    pen: &mut Pen<'_, '_>,
    ui: Affine,
    legacy: &LegacyAssets,
    spec: &ResultsSpec,
    fin: &Final,
    classic: bool,
    r: f64,
) {
    let pos = |x, y| place(ui, x * SCALE, y * SCALE);
    let panel = pos(0.0, if legacy.modern { 64.0 } else { 46.0 });
    if !sprite(pen, panel, legacy.panel, [0.0; 2], 1.0, WHITE, NORMAL) {
        pen.canvas.rect(
            panel,
            [0.0, 0.0, 440.0 * SCALE, 305.0 * SCALE],
            opacity(BLACK, 0.55),
            NORMAL,
        );
    }
    number(
        pen,
        pos(220.0, 94.0),
        legacy,
        &score_text(fin.score, classic, r),
        true,
        1.0,
    );
    let labels = [
        "300",
        "200",
        "50",
        "MAX",
        "100",
        "MISS",
        &spec.titles[0],
        &spec.titles[1],
    ];
    for (i, &index) in legacy.elements.iter().enumerate() {
        let elapsed = r - i as f64 * ELEMENT_DURATION;
        if elapsed <= 0.0 {
            break;
        }
        let fade = progress(elapsed, ELEMENT_DURATION, Easing::In);
        let slide = progress(elapsed - 200.0, ELEMENT_DURATION, Easing::Out);
        let (x, y, tx, ty, value) = if i < 6 {
            let x = if i < 3 { 40.0 } else { 240.0 };
            let y = 160.0 + 60.0 * (i % 3) as f32;
            let count = fin.counts[[1, 2, 4, 0, 3, 5][i]];
            (
                x,
                y,
                x + 40.0,
                y - if legacy.modern { 16.0 } else { 25.0 },
                format!("{count}x"),
            )
        } else {
            let y = if legacy.modern { 300.0 } else { 312.0 };
            if i == 6 {
                (5.0, y, 15.0, 330.0, format!("{}x", fin.max_combo))
            } else {
                (182.0, y, 194.0, 330.0, format_accuracy(fin.accuracy))
            }
        };
        let tint = if i == 2 { hex(0xadd8e6) } else { WHITE };
        let (origin, scale) = if i < 6 {
            ([0.5; 2], 1.0 - fade * 0.5)
        } else {
            ([0.0; 2], 1.0)
        };
        if !sprite(
            pen,
            pos(x, y),
            index,
            origin,
            scale,
            opacity(tint, fade),
            NORMAL,
        ) {
            if i < 6 {
                centred(pen, pos(x, y), labels[i], scale * 62.0, fade);
            } else {
                pen.text(
                    pos(x, y),
                    INTER,
                    labels[i],
                    style(27.0),
                    opacity(WHITE, fade),
                    true,
                    None,
                );
            }
        }
        if slide > 0.0 {
            number(
                pen,
                pos(tx - (1.0 - slide) * 40.0, ty),
                legacy,
                &value,
                false,
                slide,
            );
        }
    }
}

fn graph(pen: &mut Pen<'_, '_>, at: Affine, legacy: &LegacyAssets, r: f64) {
    let w = 186.0 * SCALE;
    let h = 86.0 * SCALE;
    let offset = if legacy.modern { 5.0 } else { 10.0 } * SCALE;
    let inner = place(at, offset, offset);
    if !sprite(pen, at, legacy.graph, [0.0; 2], 1.0, WHITE, NORMAL) && !legacy.health.is_empty() {
        pen.canvas
            .rect(inner, [0.0, 0.0, w, h], opacity(BLACK, 0.5), NORMAL);
    }
    let shown = (w + 6.0) * progress(r, 4000.0, Easing::None);
    if shown <= 0.0 {
        return;
    }
    let point = |[x, y]: [f32; 2]| [3.0 + x * (w - 6.0), 3.0 + y * (h - 6.0)];
    for pair in legacy.health.windows(2) {
        let [x, y] = point(pair[0]);
        let [x1, y1] = point(pair[1]);
        let (dx, dy) = (x1 - x, y1 - y);
        let length = dx.hypot(dy);
        if length < 0.001 || x.min(x1) > shown + 3.0 {
            continue;
        }
        let edge = place(inner, x, y).compose(&rotation(dy.atan2(dx).to_degrees()));
        let line = Quad::new(
            pen.white,
            edge.compose(&Affine::rect(-1.0, -3.0, length + 2.0, 6.0)),
        );
        for (top, colour) in [(0.0, hex(0x9acd32)), (h * 0.5, hex(0xff0000))] {
            if y.min(y1) > top + h * 0.5 + 3.0 || y.max(y1) < top - 3.0 {
                continue;
            }
            let mask = Container::new([0.0, top, shown, h * 0.5], inner);
            pen.canvas.push(line.colour(colour).masked(mask.mask()));
        }
    }
}

fn online_button(pen: &mut Pen<'_, '_>, at: Affine, legacy: &LegacyAssets) {
    let (w, h) = (200.0 * SCALE, 30.0 * SCALE);
    let colour = hex(0x7616ce);
    let [left, centre, right] = legacy.button.map(|i| i.and_then(|j| pen.assets.get(j)));
    if let Some(tex) = centre {
        let l = left.map_or(0.0, |t| t.width.min(tex.width * 0.5).min(w * 0.5));
        let r = right.map_or(0.0, |t| t.width.min(tex.width * 0.5).min(w * 0.5));
        let x = [0.0, l, w - r, w];
        let u = [0.0, l / tex.width, 1.0 - r / tex.width, 1.0];
        for i in 0..3 {
            if x[i + 1] > x[i] {
                pen.canvas.sprite_uv(
                    at,
                    [x[i], 0.0, x[i + 1] - x[i], h],
                    tex,
                    [u[i], 0.0, u[i + 1], 1.0],
                    colour,
                    NORMAL,
                );
            }
        }
    } else {
        pen.canvas.rect(at, [0.0, 0.0, w, h], colour, NORMAL);
    }
    centred(
        pen,
        place(at, w * 0.5, h * 0.5),
        &legacy.online,
        h * 14.0 / 18.0,
        1.0,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    pen: &mut Pen<'_, '_>,
    ui: Affine,
    [w, h]: [f32; 2],
    top: f32,
    select: &SelectSpec,
    spec: &ResultsSpec,
    fin: &Final,
    r: f64,
) {
    let Some(legacy) = &spec.legacy else { return };
    let ui = place(ui, 0.0, top);
    let pos = |x, y| place(ui, x * SCALE, y * SCALE);
    let right = |x, y| place(ui, w - x * SCALE, y * SCALE);
    let rank_y = if legacy.modern { 200.0 } else { 170.0 };
    let overlay = right(180.0, rank_y).compose(&rotation((r % 20000.0 * 0.018) as f32));
    sprite(pen, overlay, legacy.overlay, [0.5; 2], 1.0, WHITE, ADD);
    panel(pen, ui, legacy, spec, fin, select.classic_score_display, r);
    graph(
        pen,
        pos(160.0, if legacy.modern { 380.0 } else { 360.0 }),
        legacy,
        r,
    );
    let elapsed = r - GRADE_START;
    let rank = spec.ranks[fin.rank.min(7)];
    if elapsed > 0.0 {
        let at = right(120.0, rank_y);
        let fade = progress(elapsed, 1000.0, Easing::In);
        if !sprite(
            pen,
            at,
            rank,
            [0.5; 2],
            2.0 - fade,
            opacity(WHITE, fade),
            NORMAL,
        ) {
            centred(pen, at, fin.rank_name(), 150.0 * (2.0 - fade), fade);
        }
        if fin.rank > 1 && (1000.0..3400.0).contains(&elapsed) {
            let flash = progress(elapsed - 1000.0, 2400.0, Easing::Out);
            sprite(
                pen,
                at,
                rank,
                [0.5; 2],
                1.0 + flash * 0.05,
                opacity(WHITE, 1.0 - flash),
                ADD,
            );
        }
    }
    let replay = ReplaySpec {
        mod_background: select.mod_background,
        mod_extender: select.mod_extender,
        ..Default::default()
    };
    let mut x = w - 20.0 * SCALE;
    for m in spec.mods.iter().rev() {
        x -= unscaled_icon_width(m) * 0.9;
        replay.draw_icon(
            pen.canvas,
            pen.assets,
            ui.compose(&Affine::rect(x, 260.0 * SCALE - 36.0, 0.9, 0.9)),
            m,
        );
        x -= 7.5;
    }
    if !sprite(
        pen,
        right(0.0, 420.0),
        legacy.replay,
        [1.0, 0.5],
        1.0,
        opacity(WHITE, 0.7),
        NORMAL,
    ) {
        centred(pen, right(105.0, 420.0), &spec.buttons[3], 35.0, 0.7);
    }
    online_button(
        pen,
        place(ui, w * 0.5 - 100.0 * SCALE, h - top - 26.0 * SCALE),
        legacy,
    );
    pen.canvas.rect(
        ui,
        [-5.0, -5.0, w + 10.0, 60.0 * SCALE + 5.0],
        opacity(BLACK, 0.8),
        NORMAL,
    );
    if fin.max_combo == fin.maximum_combo() && elapsed > 0.0 {
        let at = pos(if legacy.modern { 260.0 } else { 200.0 }, 430.0);
        let fade = progress(elapsed, 300.0, Easing::Out);
        if !sprite(
            pen,
            at,
            legacy.perfect,
            [0.5; 2],
            1.1 - fade * 0.1,
            opacity(WHITE, fade),
            NORMAL,
        ) {
            centred(pen, at, "PERFECT", 50.0, fade);
        }
    }
    let name = header_name(pen, spec, legacy, w);
    for (text, (x, y, size)) in
        header(spec, &name)
            .iter()
            .zip([(0.0, 0.0, 22.0), (1.0, 20.0, 16.0), (1.0, 34.0, 16.0)])
    {
        pen.text(
            pos(x, y),
            INTER,
            text,
            style(size * SCALE),
            WHITE,
            true,
            None,
        );
    }
    if !sprite(
        pen,
        right(20.0, 0.0),
        legacy.title,
        [1.0, 0.0],
        1.0,
        WHITE,
        NORMAL,
    ) {
        centred(pen, right(88.0, 30.0), &spec.buttons[0], 42.0, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn played_by_shortens_only_the_name_and_reserves_the_ranking_title() {
        use crate::{
            framework::bmfont::BmFont,
            lazer_play::{
                assets::{Assets, Font, Tex},
                stage::Canvas,
            },
        };
        // One full-width fallback glyph for the name, date and title.
        let mut bytes = b"BMF\x03\x04\x14\0\0\0".to_vec();
        let mut glyph = [0u8; 20];
        glyph[0] = b'?';
        glyph[16] = 100;
        bytes.extend(glyph);
        let mut assets = Assets::default();
        assets.text.push((
            "Inter-Regular".into(),
            Font {
                font: BmFont::parse(&bytes).unwrap(),
                pages: vec![],
            },
        ));
        assets.textures.push(Some(Tex {
            slot: 1,
            width: 350.0,
            height: 60.0,
        }));
        let mut quads = Vec::new();
        let mut canvas = Canvas::new(&mut quads, 0);
        let pen = Pen {
            assets: &assets,
            canvas: &mut canvas,
            white: 0,
        };
        let mut spec = ResultsSpec {
            username: "玩家".into(),
            played_on: "DATE".into(),
            ..Default::default()
        };
        spec.buttons[0] = "Ranking".into();
        let mut legacy = LegacyAssets::default();
        assert_eq!(header_name(&pen, &spec, &legacy, 1000.0), "玩家");
        spec.username = "玩家".repeat(20);
        let fallback = header_name(&pen, &spec, &legacy, 1000.0);
        assert!(fallback.ends_with('…'));
        legacy.title = Some(0);
        let name = header_name(&pen, &spec, &legacy, 1000.0);
        assert!(name.ends_with('…') && name.chars().count() < fallback.chars().count());
        let line = &header(&spec, &name)[2];
        assert!(line.starts_with("Played by 玩家") && line.ends_with("… on DATE"));
        assert!(pen.measure(INTER, line, style(16.0 * SCALE))[0] < 1000.0 - 20.0 * SCALE - 350.0);
        assert_eq!(played_by("玩家", ""), "Played by 玩家");
        assert!(
            texts(&spec)
                .iter()
                .any(|(font, s)| *font == INTER && s.contains('…'))
        );
    }

    #[test]
    fn score_reveal_keeps_display_width_and_is_seekable() {
        assert_eq!(score_text(1234, false, 4000.0), "0001234");
        assert_eq!(score_text(1234, true, 4000.0), "00001234");
        assert_eq!(score_text(123456789, true, 4500.0), "123456789");
        let partial = score_text(1234567, false, 1001.0);
        assert!(partial.starts_with("123"));
        assert_eq!(score_text(1234567, false, 1001.0), partial);
    }
}
