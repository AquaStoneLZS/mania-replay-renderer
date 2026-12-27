//! lazer 源码 (2026.1223.1-lazer, MIT): osu.Game/Skinning/{ArgonSkin,
//! TrianglesSkin,IAnimatableSkinnable}.cs, osu.Game/Screens/RankingV2/Argon/
//! {ArgonBeatmapInfoPanel,ArgonPlayerInfoPanel,ArgonTotalScorePanel,
//! ArgonScoreStatisticsGrid,ArgonResultsFooter}.cs, osu.Game/Screens/
//! RankingV2/SoloResultsScreenV2.cs and Footer/{ScreenFooter,
//! ScreenFooterButton,ScreenBackButton}.cs.

use super::{
    AWESOME, Final, Pen, ResultsSpec, SEMIBOLD, TOOLBAR_HEIGHT, format_accuracy, n0, place,
    progress, style, toolbar_state,
    v2_rank::{ROLLING_DURATION, SCORE_START},
};
use crate::{
    framework::{easing::Easing, transforms::mix},
    gpu::{
        SpriteBlend,
        quad::{Affine, Container, EdgeEffect, EdgeEffectKind, Quad},
    },
    lazer_play::{
        assets::FontUsage,
        judgement,
        replay_overlay::{ReplaySpec, unscaled_icon_width},
        select::{
            chrome,
            colours::{self, BLACK, BLUE_SCHEME, Colour, WHITE, hex, opacity},
            details::truncate,
            marquee,
            spec::{SelectSpec, status},
            wedges::{self, SHEAR, sheared},
        },
    },
};

const REGULAR: FontUsage = FontUsage::torus("Regular");
const BOLD: FontUsage = FontUsage::torus("Bold");
const LIGHT: FontUsage = FontUsage::torus("Light");
const TITLE: FontUsage = FontUsage {
    family: "Torus-Alternate",
    weight: "Regular",
};
const SCORE_WIDTH: f32 = 728.0;
const SCORE_TOP: f32 = 233.0;
const SCORE_HALF_HEIGHT: f32 = 57.5;
pub(super) const SCORE_RIGHT: f32 = SCORE_WIDTH - 7.0 - (SCORE_TOP - SCORE_HALF_HEIGHT) * SHEAR;

const NORMAL: SpriteBlend = SpriteBlend::Normal;
const TEXT_BOTTOM: Colour = hex(0xb2e5fe);
const PERFECT: [Colour; 4] = [hex(0x00ffaa), hex(0x7cf6ff), hex(0x7cf6ff), hex(0xff9ad7)];
const ICONS: [char; 4] = ['\u{f091}', '\u{f05a}', '\u{f07b}', '\u{f008}'];
const BACK: char = '\u{f053}';

pub(super) fn texts(spec: &ResultsSpec) -> Vec<(FontUsage, String)> {
    let mut out = vec![
        (TITLE, spec.title.clone()),
        (TITLE, "…".into()),
        (SEMIBOLD, spec.artist.clone()),
        (SEMIBOLD, spec.difficulty.clone()),
        (SEMIBOLD, spec.creator.clone()),
        (SEMIBOLD, spec.username.clone()),
        (SEMIBOLD, "…PERFECT".into()),
        (REGULAR, spec.played_on.clone()),
        (REGULAR, " mapped by …0123456789,.%x/- pp".into()),
        (LIGHT, "0123456789,m".into()),
        (BOLD, "0123456789,m.-…".into()),
        (BOLD, spec.mods_label.clone()),
        (
            AWESOME,
            ICONS.into_iter().chain([BACK, '\u{f005}']).collect(),
        ),
    ];
    out.extend(spec.buttons[..4].iter().map(|s| (TITLE, s.clone())));
    out.extend(
        spec.headers
            .iter()
            .chain(&spec.results_upper)
            .map(|s| (BOLD, s.clone())),
    );
    out.extend(spec.mods.iter().map(|m| (BOLD, m.extended.clone())));
    out
}

fn fade(pen: &mut Pen<'_, '_>, alpha: f32, draw: impl FnOnce(&mut Pen<'_, '_>)) {
    if alpha <= 0.0 {
        return;
    }
    let (assets, white) = (pen.assets, pen.white);
    pen.canvas.tinted(opacity(WHITE, alpha), |canvas| {
        draw(&mut Pen {
            canvas,
            assets,
            white,
        })
    });
}

fn rounded(at: Affine, w: f32, h: f32, radius: f32) -> Container {
    let mut mask = Container::new([0.0, 0.0, w, h], at);
    mask.corner_radius = radius;
    mask
}

fn fill(pen: &mut Pen<'_, '_>, mask: &Container, colours: [Colour; 4]) {
    let [x, y, w, h] = mask.rect;
    let q = Quad::new(pen.white, mask.to_screen.compose(&Affine::rect(x, y, w, h)));
    pen.canvas.push(Quad { colours, ..q }.masked(mask.mask()));
}

fn panel(pen: &mut Pen<'_, '_>, at: Affine, w: f32, h: f32, colours: [Colour; 4]) {
    let mask = rounded(sheared(at), w, h, 7.0);
    pen.canvas.edge(
        &mask,
        &EdgeEffect {
            kind: EdgeEffectKind::Shadow,
            colour: opacity(BLACK, 0.2),
            radius: 4.0,
            roundness: 0.0,
            offset: [0.0; 2],
            hollow: true,
        },
        1.0,
    );
    fill(pen, &mask, colours);
}

// Layout stays upright inside the sheared wedges. The mapper credit and
// difficulty share a single scrolling region, so their offsets cannot drift.
fn line(
    pen: &mut Pen<'_, '_>,
    at: Affine,
    available: f32,
    r: f64,
    runs: &[(FontUsage, f32, &str, Colour)],
) {
    let width = runs
        .iter()
        .map(|&(f, s, t, _)| pen.measure(f, t, style(s))[0])
        .sum();
    let height = runs[0].1;
    let row = marquee::Content {
        time: 0.0,
        width,
        available,
        spacing: 50.0,
    };
    let (dx, copy) = marquee::offset(&[row], r);
    let mask = Container::new([0.0, -3.0, available, height + 6.0], at);
    for i in 0..=usize::from(copy) {
        let mut x = dx + i as f32 * (width + row.spacing);
        if x >= available || x + width <= 0.0 {
            continue;
        }
        for &(font, size, text, colour) in runs {
            x += pen.text(
                place(at, x, height - size),
                font,
                text,
                style(size),
                colour,
                true,
                Some(&mask),
            )[0];
        }
    }
}

fn beatmap(pen: &mut Pen<'_, '_>, at: Affine, spec: &SelectSpec, res: &ResultsSpec, r: f64) {
    panel(
        pen,
        at,
        560.0,
        150.0,
        [opacity(BLUE_SCHEME.background3(), 0.9); 4],
    );
    if let Some(d) = spec
        .details
        .iter()
        .find(|d| d.item == spec.carousel.selected)
        && !matches!(d.status, status::NONE | status::LOCALLY_MODIFIED)
        && !d.status_text.is_empty()
    {
        let w = pen.measure(BOLD, &d.status_text, style(14.0))[0] + 12.0;
        let pill = rounded(place(at, 15.0, 26.0), w, 16.0, 8.0);
        fill(
            pen,
            &pill,
            [colours::for_status(d.status).unwrap_or(BLUE_SCHEME.light1()); 4],
        );
        let fg = if d.status == status::GRAVEYARD {
            WHITE
        } else {
            BLUE_SCHEME.background3()
        };
        pen.text(
            place(at, 21.0, 27.0),
            BOLD,
            &d.status_text,
            style(14.0),
            fg,
            true,
            Some(&pill),
        );
    }
    line(
        pen,
        place(at, 15.0, 42.0),
        485.0,
        r,
        &[(TITLE, 36.0, &res.title, WHITE)],
    );
    line(
        pen,
        place(at, 15.0, 78.0),
        485.0,
        r,
        &[(SEMIBOLD, 24.0, &res.artist, WHITE)],
    );
    let sub = rounded(place(sheared(at), 0.0, 110.0), 560.0, 40.0, 7.0);
    fill(pen, &sub, [BLUE_SCHEME.background5(); 4]);
    let fg = if res.stars >= colours::STAR_DEFINED_COLOUR_CUTOFF {
        colours::for_star_difficulty_text(res.stars)
    } else {
        colours::for_star_difficulty(res.stars)
    };
    pen.icon(spec.ruleset_icon, place(at, 15.0, 118.0), 24.0, fg);
    let pill = at.compose(&Affine::rect(
        44.0,
        130.0 - 0.6 * wedges::STAR_PILL_HEIGHT,
        1.2,
        1.2,
    ));
    fade(pen, progress(r, 300.0, Easing::InQuint), |pen| {
        wedges::star_pill(pen, pill, res.stars);
    });
    let x = 49.0 + 1.2 * wedges::star_pill_width(pen, res.stars);
    line(
        pen,
        place(at, x, 118.0),
        515.0 - x,
        r,
        &[
            (SEMIBOLD, 22.0, &res.difficulty, fg),
            (REGULAR, 18.0, " mapped by ", WHITE),
            (SEMIBOLD, 18.0, &res.creator, WHITE),
        ],
    );
}

fn player(pen: &mut Pen<'_, '_>, at: Affine, spec: &SelectSpec, res: &ResultsSpec) {
    // The local replay has no online position. Reserve the minimum column.
    panel(pen, at, 560.0, 60.0, [BLUE_SCHEME.background4(); 4]);
    if let Some(tex) = spec.guest_avatar.and_then(|i| pen.assets.get(i)) {
        let mask = rounded(place(sheared(at), 150.0, 0.0), 60.0, 60.0, 7.0);
        let q = Quad::new(tex.slot, at.compose(&Affine::rect(139.5, -4.5, 69.0, 69.0)));
        pen.canvas.push(q.masked(mask.mask()));
    }
    let top = if res.played_on.is_empty() { 18.0 } else { 8.0 };
    for (text, font, y, size, fg) in [
        (&res.username, SEMIBOLD, top, 24.0, WHITE),
        (
            &res.played_on,
            REGULAR,
            top + 24.0,
            20.0,
            BLUE_SCHEME.content2(),
        ),
    ] {
        let label = truncate(pen, font, text, style(size), 320.0);
        pen.text(
            place(at, 216.0, y),
            font,
            &label,
            style(size),
            fg,
            true,
            None,
        );
    }
}

// Apply the gradient to glyphs, not their transparent layout bounds.
fn gradient_text(
    pen: &mut Pen<'_, '_>,
    at: Affine,
    usage: FontUsage,
    text: &str,
    size: f32,
    gradient: [Colour; 2],
    blend: SpriteBlend,
) {
    let start = pen.canvas.out.len();
    pen.assets
        .draw_lazer_text(pen.canvas, usage, at, text, style(size), WHITE, blend);
    for q in &mut pen.canvas.out[start..] {
        *q = q.gradient_vertical(gradient[0], gradient[1]);
    }
}

fn perfect(pen: &mut Pen<'_, '_>, centre: Affine, res: &ResultsSpec, r: f64) {
    let t = r - (SCORE_START + ROLLING_DURATION - 650.0);
    fade(pen, progress(t, 150.0, Easing::OutQuint), |pen| {
        let scale = 0.7 + 0.3 * progress(t, 750.0, Easing::OutElasticHalf);
        let at = centre.compose(&Affine::rect(0.0, 0.0, scale, scale));
        let colours = PERFECT.map(|c| mix(WHITE, c, progress(t, 1000.0, Easing::OutSine)));
        let star = 4.0 * (r * std::f64::consts::PI / 2000.0).cos() as f32;
        let spin = (r / 100.0) as f32;
        let flash = r % 6150.0;
        let alpha = progress(flash, 150.0, Easing::OutQuint)
            * (1.0 - progress(flash - 150.0, 3000.0, Easing::OutQuint));
        for (id, angle, blend) in [
            (res.perfect_star, star, NORMAL),
            (res.perfect_sparkle, spin, NORMAL),
            (res.perfect_text, 0.0, NORMAL),
            (res.perfect_text, 0.0, SpriteBlend::Additive),
        ] {
            let Some(tex) = id.and_then(|i| pen.assets.get(i)) else {
                continue;
            };
            let (w, h) = (tex.width, tex.height);
            let rotated = at.compose(&super::accuracy::rotation(angle));
            let q = Quad::new(
                tex.slot,
                rotated.compose(&Affine::rect(-w / 2.0, -h / 2.0, w, h)),
            );
            let colours = if blend == NORMAL {
                colours
            } else {
                colours.map(|c| opacity(c, alpha))
            };
            pen.canvas.push(Quad {
                colours,
                blend,
                ..q
            });
        }
        if res.perfect_text.and_then(|i| pen.assets.get(i)).is_none() {
            let [w, h] = pen.measure(SEMIBOLD, "PERFECT", style(17.0));
            gradient_text(
                pen,
                place(at, -w / 2.0, -h / 2.0),
                SEMIBOLD,
                "PERFECT",
                17.0,
                [colours[0], colours[3]],
                NORMAL,
            );
        }
    });
}

pub(in crate::lazer_play::select) fn rolling(score: i64, r: f64) -> i64 {
    let time = ((r - SCORE_START) / ROLLING_DURATION).clamp(0.0, 1.0);
    let fraction = Easing::OutPow10.apply(time);
    // Keep the original integer when the roll reaches its target.
    if fraction == 1.0 {
        score
    } else {
        (score as f64 * fraction).round_ties_even() as i64
    }
}

// Reconstruct the last JumpingSpriteText.NewBeat on the track's clock.
// Comparing the rounded count at each beat also handles early convergence.
fn jump_age(spec: &SelectSpec, score: i64, r: f64, beat: f64) -> Option<f64> {
    if score <= 800_000 || rolling(score, r) != score {
        return None;
    }
    let push = beat - r;
    let mut last = push;
    for (trigger, _) in spec.beat_steps(push, beat, 1400.0, |_| 50.0) {
        if trigger - last > 1350.0 && rolling(score, trigger - push) == score {
            last = trigger;
        }
    }
    (last > push).then_some(beat - last)
}

fn advance(c: char) -> f32 {
    if c.is_ascii_digit() { 60.0 } else { 16.0 }
}

fn score_placement(total: i64, label: &str) -> (f32, f32) {
    // Match the source's log10 rounding, including exact powers of ten.
    let scale = 7.0 / (total.max(1) as f64).log10().ceil().max(7.0) as f32;
    let left = 698.0 - scale * label.chars().map(advance).sum::<f32>();
    (left, scale)
}

fn score(
    pen: &mut Pen<'_, '_>,
    at: Affine,
    res: &ResultsSpec,
    fin: &Final,
    r: f64,
    jump_age: Option<f64>,
) {
    panel(
        pen,
        place(at, SHEAR * SCORE_HALF_HEIGHT, 0.0),
        SCORE_WIDTH,
        SCORE_HALF_HEIGHT * 2.0,
        [opacity(BLUE_SCHEME.background5(), 0.98); 4],
    );
    let value = rolling(fin.score, r);
    let label = n0(value);
    let (left, scale) = score_placement(fin.score, &label);
    let origin = at.compose(&Affine::rect(left, 57.5 - 67.5 * scale, scale, scale));
    let mut x = 0.0;
    for (i, ch) in label.chars().enumerate() {
        let jump = jump_age.unwrap_or(-1.0) - i as f64 * 40.0;
        let y = if (0.0..400.0).contains(&jump) {
            -20.0 * progress(200.0 - (jump - 200.0).abs(), 200.0, Easing::OutSine)
        } else {
            0.0
        };
        let mut buf = [0; 4];
        let glyph = ch.encode_utf8(&mut buf);
        let width = pen.measure(LIGHT, glyph, style(120.0))[0];
        gradient_text(
            pen,
            place(origin, x + (advance(ch) - width) / 2.0, y),
            LIGHT,
            glyph,
            120.0,
            [WHITE, TEXT_BOTTOM],
            NORMAL,
        );
        x += advance(ch);
    }
    if fin.max_combo > 0 && fin.max_combo == fin.maximum_combo() {
        perfect(pen, place(at, left - 52.5, 57.5), res, r);
    }
}

fn statistic(fin: &Final, index: usize) -> (String, Option<String>, Option<[Colour; 4]>) {
    match index {
        0 => (
            format_accuracy(fin.accuracy),
            None,
            (fin.accuracy == 1.0).then_some(PERFECT),
        ),
        1 => {
            let maximum = fin.maximum_combo();
            (
                n0(fin.max_combo.into()),
                Some(format!("/ {}x", n0(maximum.into()))),
                (maximum > 0 && fin.max_combo == maximum).then_some(PERFECT),
            )
        }
        2 => (
            fin.pp
                .map_or_else(|| "-".into(), |pp| format!("{}pp", n0(pp.round() as i64))),
            None,
            None,
        ),
        i => (
            n0(fin.counts[i - 3].into()),
            None,
            Some([judgement::colour(8 - i); 4]),
        ),
    }
}

// Keep translated captions whole when a small reduction suffices; cap the
// reduction for legibility and ellipsise only unusually long translations.
fn caption<'a>(
    pen: &Pen<'_, '_>,
    font: FontUsage,
    label: &'a str,
    size: f32,
    available: f32,
) -> (std::borrow::Cow<'a, str>, f32) {
    let width = pen.measure(font, label, style(size))[0];
    if width <= available {
        return (label.into(), size);
    }
    // Leave a pixel for kerning, which TextBuilder does not scale.
    let fitted = size * ((available - 1.0) / width).max(0.75);
    (truncate(pen, font, label, style(fitted), available), fitted)
}

fn cell(pen: &mut Pen<'_, '_>, at: Affine, w: f32, index: usize, res: &ResultsSpec, fin: &Final) {
    let size = if index < 3 { 36.0 } else { 32.0 };
    let height = size * 2.0 - 2.0;
    let header = if index < 3 {
        &res.headers[index]
    } else {
        &res.results_upper[index - 3]
    };
    let (value, maximum, accent) = statistic(fin, index);
    let bg = BLUE_SCHEME.background5();
    panel(pen, at, w, height, accent.unwrap_or([bg; 4]));
    if let Some(border) = accent {
        let inner = rounded(place(sheared(at), 2.0, 2.0), w - 4.0, height - 4.0, 5.0);
        fill(pen, &inner, border.map(|c| mix(bg, c, 0.01)));
    }
    let gradient = accent.map(|c| [c[0], c[3]]);
    let available = w - 14.0 - SHEAR * height;
    let (header, font_size) = caption(pen, BOLD, header, size - 12.0, available);
    let blend = SpriteBlend::Additive;
    let header_y = 5.0 + (size - 12.0 - font_size) / 2.0;
    gradient_text(
        pen,
        place(at, 7.0, header_y),
        BOLD,
        &header,
        font_size,
        gradient.unwrap_or([WHITE; 2]),
        blend,
    );
    let ink = gradient.unwrap_or([WHITE, TEXT_BOTTOM]);
    let width = pen.measure(REGULAR, &value, style(size))[0];
    let maxw = maximum
        .as_ref()
        .map_or(0.0, |m| pen.measure(REGULAR, m, style(20.0))[0] + 3.0);
    let scale = (available / (width + maxw).max(1.0)).min(1.0);
    let row = at.compose(&Affine::rect(
        7.0,
        size - 10.0 + size * (1.0 - scale),
        scale,
        scale,
    ));
    gradient_text(pen, row, REGULAR, &value, size, ink, blend);
    if let Some(m) = maximum {
        gradient_text(
            pen,
            place(row, width + 3.0, size - 22.0),
            REGULAR,
            &m,
            20.0,
            ink,
            blend,
        );
    }
}

fn mods(pen: &mut Pen<'_, '_>, at: Affine, max_width: f32, spec: &SelectSpec, res: &ResultsSpec) {
    let width = res
        .mods
        .iter()
        .map(|m| unscaled_icon_width(m) * 0.48 + 4.0)
        .sum::<f32>()
        - 4.0;
    let scale = ((max_width - 28.0) / width.max(1.0)).min(1.0);
    let label = truncate(pen, BOLD, &res.mods_label, style(16.0), max_width - 28.0);
    let label_width = pen.measure(BOLD, &label, style(16.0))[0];
    panel(
        pen,
        at,
        (width * scale).max(label_width) + 28.0,
        70.0,
        [BLUE_SCHEME.background5(); 4],
    );
    pen.text(
        place(at, 7.0, 5.0),
        BOLD,
        &label,
        style(16.0),
        WHITE,
        true,
        None,
    );
    let replay = ReplaySpec {
        mod_background: spec.mod_background,
        mod_extender: spec.mod_extender,
        ..Default::default()
    };
    let mut x = 7.0;
    for m in &res.mods {
        let icon = at.compose(&Affine::rect(x, 21.0, scale * 0.48, scale * 0.48));
        replay.draw_icon(pen.canvas, pen.assets, icon, m);
        x += (unscaled_icon_width(m) * 0.48 + 4.0) * scale;
    }
}

fn grid(
    pen: &mut Pen<'_, '_>,
    ui: Affine,
    spec: &SelectSpec,
    res: &ResultsSpec,
    fin: &Final,
    r: f64,
) {
    let has_mods = !res.mods.is_empty();
    let height = 75.0 + 2.0 * 67.0 + if has_mods { 80.0 } else { 0.0 };
    let width = 610.0 - SHEAR * height;
    for i in 0..9 + usize::from(has_mods) {
        let t = r - SCORE_START - 400.0 - i as f64 * 80.0;
        let dimmed = i == 2 && (res.pp_dimmed || fin.pp.is_none());
        let alpha = progress(t, 600.0, Easing::OutQuint) * if dimmed { 0.5 } else { 1.0 };
        fade(pen, alpha, |pen| {
            let y = [0.0, 75.0, 142.0, 219.0][i / 3];
            let drift = -20.0 * (1.0 - progress(t, 600.0, Easing::OutElasticQuarter));
            let x = 20.0 + (height - y) * SHEAR + (i % 3) as f32 * width / 3.0 + drift;
            let at = place(ui, x, 354.0 + y);
            if i == 9 {
                mods(pen, at, width - 5.0, spec, res);
            } else {
                cell(pen, at, width / 3.0 - 5.0, i, res, fin);
            }
        });
    }
}

pub(super) fn footer(
    pen: &mut Pen<'_, '_>,
    ui: Affine,
    [width, height]: [f32; 2],
    spec: &SelectSpec,
    res: &ResultsSpec,
    r: f64,
) {
    let drift = 75.0 * (1.0 - progress(r, 500.0, Easing::OutQuint));
    let bottom = place(ui, 0.0, height + drift);
    pen.canvas.rect(
        bottom,
        [0.0, -50.0, width, 50.0],
        BLUE_SCHEME.background5(),
        NORMAL,
    );
    // ReplayPlayer.CreateResults allows watching a replay, but not retrying.
    let back = spec.chrome.as_ref().map_or("", |c| c.footer.back.as_str());
    for (text, symbol, x, w, dark, light) in [
        (back, BACK, 12.0, 240.0, hex(0xde31ae), hex(0xff86dd)),
        (
            res.buttons[3].as_str(),
            ICONS[3],
            width - 162.0,
            150.0,
            hex(0x88b300),
            hex(0xb3d944),
        ),
    ] {
        let alpha = progress(r, 240.0, Easing::OutCubic);
        fade(pen, alpha, |pen| {
            let at = place(bottom, x, -62.0 + 100.0 * (1.0 - alpha));
            let border = rounded(sheared(place(at, 5.0, 0.0)), w, 50.0, 7.0);
            fill(pen, &border, [dark, light, dark, light]);
            let inner = rounded(place(border.to_screen, 2.0, 2.0), w - 4.0, 46.0, 5.0);
            fill(pen, &inner, [dark; 4]);
            let is_back = symbol == BACK;
            let icon = if is_back { 17.0 } else { 20.0 };
            let gap = if is_back { 20.0 } else { 7.0 };
            let shift = if is_back { 10.0 } else { 0.0 };
            let (label, size) =
                caption(pen, TITLE, text, 17.0, w - icon - gap - 14.0 - shift * 2.0);
            let [tw, th] = pen.measure(TITLE, &label, style(size));
            let left = (w - icon - gap - tw) / 2.0 - shift;
            chrome::icon(
                pen,
                place(at, left, (50.0 - icon) / 2.0),
                symbol,
                icon,
                WHITE,
            );
            pen.text(
                place(at, left + icon + gap, (50.0 - th) / 2.0),
                TITLE,
                &label,
                style(size),
                WHITE,
                false,
                None,
            );
        });
    }
    for (i, &symbol) in ICONS[..3].iter().enumerate() {
        let alpha = progress(r - i as f64 * 30.0, 240.0, Easing::OutCubic);
        fade(pen, alpha * progress(r, 125.0, Easing::OutQuint), |pen| {
            let at = place(
                bottom,
                312.0 + i as f32 * 123.0,
                -65.0 + 100.0 * (1.0 - alpha),
            );
            let accent = if i == 0 { hex(0x66ff73) } else { hex(0x66ccff) };
            let frame = rounded(sheared(at), 116.0, 75.0, 10.0);
            fill(pen, &frame, [BLUE_SCHEME.background3(); 4]);
            let glow = [opacity(accent, 0.0), opacity(accent, 0.2)];
            fill(pen, &frame, [glow[0], glow[1], glow[0], glow[1]]);
            chrome::icon(pen, place(at, 42.5, 10.0), symbol, 16.0, accent);
            let (label, size) = caption(pen, TITLE, &res.buttons[i], 16.0, 108.0);
            let [tw, th] = pen.measure(TITLE, &label, style(size));
            pen.text(
                place(at, 50.5 - tw / 2.0, 43.0 - th / 2.0),
                TITLE,
                &label,
                style(size),
                WHITE,
                true,
                None,
            );
            fill(
                pen,
                &rounded(place(at, -5.0, 62.5), 100.0, 5.0, 3.0),
                [accent; 4],
            );
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    pen: &mut Pen<'_, '_>,
    ui: Affine,
    spec: &SelectSpec,
    res: &ResultsSpec,
    fin: &Final,
    r: f64,
    beat: f64,
) {
    let top = place(ui, 0.0, toolbar_state(r).0 + TOOLBAR_HEIGHT);
    for (i, y) in [0.0, 161.0, SCORE_TOP].into_iter().enumerate() {
        let alpha = progress(r - i as f64 * SCORE_START / 2.0, 500.0, Easing::OutQuint);
        let at = place(top, -7.0 - y * SHEAR - 50.0 * (1.0 - alpha), y - 7.0);
        fade(pen, alpha, |pen| match i {
            0 => beatmap(pen, at, spec, res, r),
            1 => player(pen, at, spec, res),
            _ => score(pen, at, res, fin, r, jump_age(spec, fin.score, r, beat)),
        });
    }
    grid(pen, top, spec, res, fin, r);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer_play::{assets::Assets, stage::Canvas};

    #[test]
    fn score_roll_uses_group_two_and_out_pow_ten() {
        assert_eq!(rolling(1_000_000, 240.0), 0);
        assert_eq!(rolling(1_000_000, 1740.0), 999_512);
        assert_eq!(rolling(1_000_000, 3240.0), 1_000_000);
        assert_eq!(rolling(123_456_789, 5000.0), 123_456_789);
        assert_eq!(rolling((1_i64 << 53) + 1, 3240.0), (1_i64 << 53) + 1);
    }

    #[test]
    fn long_scores_keep_room_for_the_full_combo_indicator() {
        assert_eq!(score_placement(10_000_000, "10,000,000"), (186.0, 1.0));
        for power in 0..=18 {
            let base = 10_i64.pow(power);
            for score in [base - 1, base, base + 1] {
                let (left, scale) = score_placement(score, &n0(score));
                // The panel starts 7 + 233 * SHEAR pixels off-screen.
                assert!(left - 52.5 - 37.5 > 7.0 + 233.0 * SHEAR);
                assert!(scale > 0.0 && scale <= 1.0);
            }
        }
    }

    #[test]
    fn localised_captions_shrink_before_ellipsising() {
        use crate::{framework::bmfont::BmFont, lazer_play::assets::Font};
        // A 1-em fallback glyph exercises full-width text without local assets.
        let mut bytes = b"BMF\x03\x04\x14\0\0\0".to_vec();
        let mut glyph = [0u8; 20];
        glyph[0] = b'?';
        glyph[16] = 100;
        bytes.extend(glyph);
        let mut assets = Assets::default();
        assets.text.push((
            "Torus-Bold".into(),
            Font {
                font: BmFont::parse(&bytes).unwrap(),
                pages: vec![],
            },
        ));
        let mut quads = Vec::new();
        let mut canvas = Canvas::new(&mut quads, 0);
        let pen = Pen {
            canvas: &mut canvas,
            assets: &assets,
            white: 0,
        };
        let label = "最大连击数";
        let (full, size) = caption(&pen, BOLD, label, 24.0, 108.0);
        assert_eq!(full, label);
        assert!((18.0..24.0).contains(&size));
        assert!(pen.measure(BOLD, &full, style(size))[0] <= 108.0);
        let (short, size) = caption(&pen, BOLD, "特别长的统计标题", 24.0, 108.0);
        assert_eq!(size, 18.0);
        assert!(short.ends_with('…'));
        assert!(pen.measure(BOLD, &short, style(size))[0] <= 108.0);
    }

    #[test]
    fn high_score_jumps_only_on_eligible_beats_with_fifty_ms_lead() {
        let spec = SelectSpec {
            rate: 1.0,
            timing: vec![(0.0, 500.0, 4)],
            ..Default::default()
        };
        assert_eq!(jump_age(&spec, 1_000_000, 1950.0, 1950.0), None);
        assert_eq!(jump_age(&spec, 1_000_000, 3949.0, 3949.0), None);
        assert_eq!(jump_age(&spec, 1_000_000, 4010.0, 4010.0), Some(60.0));
        assert_eq!(jump_age(&spec, 800_000, 4010.0, 4010.0), None);
    }

    #[test]
    fn mania_statistics_keep_all_six_results_and_distinguish_full_combo_from_accuracy() {
        let mut fin = Final {
            accuracy: 0.99999,
            max_combo: 1015,
            counts: [1001, 5, 4, 3, 2, 0],
            pp: Some(1234.5),
            ..Default::default()
        };
        assert_eq!(statistic(&fin, 0), ("99.99%".into(), None, None));
        assert_eq!(
            statistic(&fin, 1),
            ("1,015".into(), Some("/ 1,015x".into()), Some(PERFECT))
        );
        assert_eq!(statistic(&fin, 2).0, "1,235pp");
        for (i, label) in ["1,001", "5", "4", "3", "2", "0"].iter().enumerate() {
            assert_eq!(
                statistic(&fin, i + 3),
                (label.to_string(), None, Some([judgement::colour(5 - i); 4]))
            );
        }
        fin.pp = None;
        fin.counts[5] = 1;
        assert_eq!(statistic(&fin, 2).0, "-");
        assert_eq!(statistic(&fin, 1).2, None);
    }

    #[test]
    fn grid_staggers_without_assets_and_rewinds_deterministically() {
        let render = |r| {
            let mut quads = Vec::new();
            let mut canvas = Canvas::new(&mut quads, 0);
            let mut pen = Pen {
                canvas: &mut canvas,
                assets: &Assets::default(),
                white: 0,
            };
            grid(
                &mut pen,
                Affine::IDENTITY,
                &SelectSpec::default(),
                &ResultsSpec::default(),
                &Final::default(),
                r,
            );
            quads
        };
        assert!(render(640.0).is_empty());
        assert_eq!(render(720.0).len(), 2);
        assert_eq!(render(800.0).len(), 4);
        let end = render(3600.0);
        assert_eq!(end.len(), 9 * 2 + 6);
        assert_eq!(render(720.0).len(), 2);
        assert_eq!(render(3600.0), end);
    }
}
