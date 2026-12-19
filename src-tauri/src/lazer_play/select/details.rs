//! Lazer source: osu.Game/Screens/Select/BeatmapDetailsArea.cs,
//! BeatmapDetailsArea.Header.cs, BeatmapDetailsArea.WedgeSelector.cs,
//! BeatmapLeaderboardWedge.cs, BeatmapLeaderboardScore.cs and
//! BeatmapMetadataWedge.cs (+ .MetadataDisplay.cs, .TagsLine.cs).

use super::{
    colours::{self, BLUE_SCHEME, BLACK, WHITE, Colour, opacity},
    panels::{rank_colour, rank_letter},
    spec::{BeatmapDetails, ScoreRow, SelectSpec},
    wedges::{self, Pen, SHEAR, sheared},
};
use crate::{
    framework::{easing::{Easing, value_at}, text::TextStyle, transforms::{Track, mix}},
    gpu::{SpriteBlend, quad::{Affine, Container, Quad}, triangles::TrianglesV2},
    lazer_play::{
        assets::FontUsage,
        hud::HudViewport,
        replay_overlay::{ReplaySpec, glyph_extent, icon_quad, unscaled_icon_width},
        stage::Canvas,
    },
};

const HEADER: f32 = 35.0;
const WEDGE_GAP: f32 = 4.0;
const WEDGE_MARGIN: f32 = 32.0;
const ROW_HEIGHT: f32 = 50.0;
const ROW_GAP: f32 = 4.0;
const SCROLL_TOP: f32 = 5.0;
const SCROLL_LEFT: f32 = 80.0;
const RANK_WIDTH: f32 = 40.0;
const GRADE_WIDTH: f32 = 35.0;
const STANDARDISED_WIDTH: f32 = 170.0;
const CLASSIC_WIDTH: f32 = 200.0;
const USERNAME_MIN: f32 = 120.0;
const REGULAR_STATISTICS_MIN: f32 = 165.0;
const COMPACT_STATISTICS_MIN: f32 = 90.0;
const CONTROL_HEIGHT: f32 = 30.0;
const CONTROL_RADIUS: f32 = 7.0;
const ELLIPSIS: char = '…';
const CHEVRON: char = '\u{f078}';
const EXCLAMATION_CIRCLE: char = '\u{f06a}';

const BODY: FontUsage = FontUsage::torus("Regular");
const SEMIBOLD: FontUsage = FontUsage::torus("SemiBold");
const LIGHT: FontUsage = FontUsage::torus("Light");
const MEDIUM: FontUsage = FontUsage::torus("Medium");
const BOLD: FontUsage = FontUsage::torus("Bold");
const ALTERNATE: FontUsage = FontUsage { family: "Torus-Alternate", weight: "Regular" };
const NUMERIC: FontUsage = FontUsage { family: "Venera", weight: "Bold" };
const AWESOME: FontUsage = FontUsage { family: "FontAwesome", weight: "Solid" };
const NORMAL: SpriteBlend = SpriteBlend::Normal;

fn at(parent: Affine, x: f32, y: f32) -> Affine {
    parent.compose(&Affine::rect(x, y, 1.0, 1.0))
}

fn round_box(place: Affine, width: f32, height: f32, radius: f32) -> Container {
    let mut box_mask = Container::new([0.0, 0.0, width, height], place);
    box_mask.corner_radius = radius;
    box_mask
}

fn font(size: f32) -> TextStyle<'static> {
    TextStyle { size, ..Default::default() }
}

fn transform(t: f64, from: f64, to: f64, duration: f64) -> f32 {
    value_at(t.clamp(0.0, duration), from, to, 0.0, duration, Easing::OutQuint) as f32
}

/// `history` lists each beatmap displayed so far with its time.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    pen: &mut Pen<'_, '_>, spec: &SelectSpec, details: &BeatmapDetails, history: &[(f64, &BeatmapDetails)],
    viewport: HudViewport, t: f64, shown: f64, previous: Option<(f64, &BeatmapDetails)>,
) {
    let (origin, width) = wedges::column(viewport.size);
    let (dx, alpha) = wedges::pop_in(0.0, t);
    if alpha <= 0.0 {
        return;
    }
    let top_y = origin.ty + wedges::TITLE_HEIGHT + WEDGE_GAP;
    let top = at(viewport.to_screen, origin.tx + dx, top_y);
    let height = viewport.size[1] - super::FOOTER_HEIGHT - top_y - WEDGE_GAP;
    let (white, assets) = (pen.white, pen.assets);
    pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        let mut pen = Pen { canvas, assets, white };
        draw_header(&mut pen, top, width, spec, t);
        let content_top = at(top, 0.0, HEADER);
        if !spec.labels.ranking_tab {
            draw_metadata(&mut pen, &spec.labels, details, history, content_top, width, t);
            return;
        }
        let content_height = height - HEADER;
        let fade = transform(t, 0.0, 1.0, 300.0);
        pen.canvas.tinted([1.0, 1.0, 1.0, fade], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            if let Some((at, previous)) = previous {
                let size = [width, content_height];
                if previous.scores.is_empty() {
                    let alpha = 1.0 - transform(t - shown, 0.0, 1.0, 150.0);
                    pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
                        let mut pen = Pen { canvas, assets, white };
                        draw_placeholder(&mut pen, &spec.labels.no_records, content_top, size, shown - at);
                    });
                } else {
                    draw_scores(&mut pen, spec, previous, content_top, size, t - at, Some(shown - at));
                }
            }
            if details.scores.is_empty() {
                draw_placeholder(&mut pen, &spec.labels.no_records, content_top, [width, content_height], t - shown);
            } else {
                draw_scores(&mut pen, spec, details, content_top, [width, content_height], t - shown, None);
            }
        });
    });
}

fn draw_header(pen: &mut Pen<'_, '_>, top: Affine, width: f32, spec: &SelectSpec, t: f64) {
    let labels = &spec.labels;
    let mut x = WEDGE_MARGIN;
    // WedgeSelector: centred 22 high, 2 top margin, with 20 between tabs.
    let tab_y = (HEADER - 22.0 + 2.0) / 2.0;
    for (title, selected) in [(&labels.details, !labels.ranking_tab), (&labels.ranking, labels.ranking_tab)] {
        let usage = if selected { SEMIBOLD } else { BODY };
        let colour = if selected { BLUE_SCHEME.content1() } else { BLUE_SCHEME.content2() };
        let [w, _] = pen.text(at(top, x, tab_y), usage, title, font(16.0), colour, true, None);
        if selected {
            let strip = round_box(at(top, x, tab_y + 20.0), w, 2.0, 1.0);
            pen.canvas.masked_rect(&strip, strip.rect, BLUE_SCHEME.highlight1(), NORMAL);
        }
        x += w + 20.0;
    }
    if !labels.ranking_tab {
        return;
    }
    // Right anchored fill flow: its child width excludes the control
    // padding (258) and all of the containing header's padding (32 + 5).
    let w = (width - WEDGE_MARGIN - 5.0 - 258.0).max(0.0) * 0.4;
    let y = (HEADER - CONTROL_HEIGHT) / 2.0;
    let scope_x = width - 5.0 - w;
    let sort_x = scope_x - 5.0 - w;
    let toggle_width = pen.measure(ALTERNATE, &labels.selected_mods, font(17.0))[0] + 30.0;
    let (assets, white) = (pen.assets, pen.white);
    pen.canvas.tinted([1.0, 1.0, 1.0, transform(t, 0.0, 1.0, 300.0)], |canvas| {
        let mut pen = Pen { canvas, assets, white };
        // The toggle is centre-right anchored, with the -9.2 left margin
        // aligning its centre-origin shear against the top-origin dropdown.
        let toggle_x = sort_x - 5.0 - toggle_width + 9.2 - SHEAR * CONTROL_HEIGHT / 2.0;
        draw_toggle(&mut pen, at(top, toggle_x, y), toggle_width, &labels.selected_mods, spec.detail_mods_filter);
        draw_dropdown(&mut pen, at(top, sort_x, y), w, &labels.sort, &labels.sort_value);
        draw_dropdown(&mut pen, at(top, scope_x, y), w, &labels.scope, &labels.scope_value);
    });
}

/// Lazer source: osu.Game/Graphics/UserInterface/ShearedToggleButton.cs
/// and osu.Game/Graphics/UserInterface/ShearedButton.cs.
pub(super) fn draw_toggle(pen: &mut Pen<'_, '_>, top: Affine, width: f32, title: &str, active: bool) {
    let (dark, light, content) = if active {
        (BLUE_SCHEME.highlight1(), BLUE_SCHEME.colour0(), BLUE_SCHEME.background6())
    } else {
        (BLUE_SCHEME.background3(), BLUE_SCHEME.background1(), BLUE_SCHEME.content1())
    };
    let outer = round_box(sheared(top), width, CONTROL_HEIGHT, CONTROL_RADIUS);
    let border = Quad::new(pen.white, outer.to_screen.compose(&Affine::rect(0.0, 0.0, width, CONTROL_HEIGHT)))
        .gradient_vertical(dark, light).masked(outer.mask());
    pen.canvas.push(border);
    let inner = round_box(at(outer.to_screen, 2.0, 2.0), width - 4.0, CONTROL_HEIGHT - 4.0, CONTROL_RADIUS - 2.0);
    pen.canvas.masked_rect(&inner, inner.rect, dark, NORMAL);
    pen.text(at(top, 15.0 - SHEAR * CONTROL_HEIGHT / 2.0, (CONTROL_HEIGHT - 17.0) / 2.0),
        ALTERNATE, title, font(17.0), content, true, Some(&outer));
}

/// Lazer source: osu.Game/Graphics/UserInterfaceV2/ShearedDropdown.cs.
pub(super) fn draw_dropdown(pen: &mut Pen<'_, '_>, top: Affine, width: f32, label: &str, value: &str) {
    if width <= 0.0 {
        return;
    }
    let label_width = (pen.measure(SEMIBOLD, label, font(16.0))[0] + 20.0).min(width);
    let label_mask = round_box(sheared(top), label_width, CONTROL_HEIGHT, CONTROL_RADIUS);
    let mask = round_box(sheared(top), width, CONTROL_HEIGHT, CONTROL_RADIUS);
    let background_left = label_width - CONTROL_RADIUS;
    pen.canvas.masked_rect(&mask, [background_left, 0.0, width - background_left, CONTROL_HEIGHT], BLUE_SCHEME.background5(), NORMAL);
    pen.canvas.masked_rect(&label_mask, label_mask.rect, BLUE_SCHEME.background3(), NORMAL);
    pen.text(at(top, 10.0, 7.0), SEMIBOLD, label, font(16.0), WHITE, true, Some(&label_mask));
    let x = label_width + 10.0 - SHEAR * CONTROL_HEIGHT / 2.0;
    let value = truncate(pen, BODY, value, font(16.0), width - label_width - 35.0);
    pen.text(at(top, x, 7.0), BODY, &value, font(16.0), WHITE, true, Some(&mask));
    if let Some(q) = pen.assets.awesome_solid.as_ref().and_then(|f| icon_quad(f, CHEVRON,
        top.compose(&Affine::rect(width - 20.0 - SHEAR * CONTROL_HEIGHT / 2.0, 11.0, 10.0, 10.0)))) {
        pen.canvas.push(q.masked(mask.mask()));
    }
}

pub(super) fn truncate<'a>(pen: &Pen<'_, '_>, usage: FontUsage, text: &'a str, style: TextStyle, max: f32) -> std::borrow::Cow<'a, str> {
    if pen.measure(usage, text, style)[0] <= max {
        return text.into();
    }
    let mut fit = ELLIPSIS.to_string();
    if pen.measure(usage, &fit, style)[0] > max {
        return "".into();
    }
    for (index, ch) in text.char_indices() {
        fit.clear();
        fit.push_str(&text[..index + ch.len_utf8()]);
        fit.push(ELLIPSIS);
        if pen.measure(usage, &fit, style)[0] > max {
            fit.clear();
            fit.push_str(&text[..index]);
            fit.push(ELLIPSIS);
            break;
        }
    }
    fit.into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisplayMode { Minimal, Compact, Regular, Full }

fn display_mode(width: f32) -> DisplayMode {
    let full = USERNAME_MIN + REGULAR_STATISTICS_MIN + CLASSIC_WIDTH + RANK_WIDTH;
    if width >= full {
        DisplayMode::Full
    } else if width >= full - RANK_WIDTH {
        DisplayMode::Regular
    } else if width >= USERNAME_MIN + COMPACT_STATISTICS_MIN + CLASSIC_WIDTH {
        DisplayMode::Compact
    } else {
        DisplayMode::Minimal
    }
}

/// How many of `count` rows `SetScores` finds inside the scroll's masking
/// bounds (their tops above its bottom edge), which play the swish.
pub(super) fn visible_rows(size: [f32; 2], count: usize) -> usize {
    let (origin, _) = wedges::column(size);
    let top_y = origin.ty + wedges::TITLE_HEIGHT + WEDGE_GAP;
    let content_height = size[1] - super::FOOTER_HEIGHT - top_y - WEDGE_GAP - HEADER;
    (0..count).take_while(|&i| row_position(i, 0.0)[1] < content_height).count()
}

fn row_position(index: usize, slide: f32) -> [f32; 2] {
    let y = SCROLL_TOP + (ROW_HEIGHT + ROW_GAP) * index as f32;
    [SCROLL_LEFT - SHEAR * y + slide, y]
}

fn row_motion(index: usize, elapsed: f64) -> (f32, f32) {
    let local = elapsed - row_delay(index);
    (transform(local, -20.0, 0.0, 300.0), transform(local, 0.0, 1.0, 300.0))
}

pub(super) fn row_delay(index: usize) -> f64 {
    200.0 + 30.0 * index as f64
}

fn scroll_fade(top: f32, scroll: f32, height: f32) -> [f32; 2] {
    let fade_bottom = scroll + height;
    let fade_top = scroll + ((scroll.max(0.0) + 1.0).log10() * ROW_HEIGHT).min(ROW_HEIGHT);
    let bottom = top + ROW_HEIGHT;
    if top > fade_bottom + ROW_HEIGHT || bottom < fade_top - ROW_HEIGHT {
        [0.0; 2]
    } else if bottom >= fade_bottom {
        [top, bottom].map(|y| (1.0 - (y - fade_bottom) / ROW_HEIGHT).min(1.0))
    } else if top < fade_top {
        [top, bottom].map(|y| (1.0 - (fade_top - y) / ROW_HEIGHT).min(1.0))
    } else {
        [1.0; 2]
    }
}

fn rank_label(rank: usize) -> String {
    // Lazer source: osu.Game/Utils/FormatUtils.cs (FormatRank).
    // ToMetric keeps one decimal below ten thousand.
    if rank < 1000 {
        return format!("#{rank}");
    }
    let units = ["k", "M", "G"];
    let exponent = (rank.ilog10() / 3).min(units.len() as u32);
    let scaled = rank as f64 / f64::from(1000u32.pow(exponent));
    let number = if rank < 10_000 {
        format!("{scaled:.1}").trim_end_matches(".0").to_owned()
    } else {
        format!("{scaled:.0}")
    };
    format!("#{number}{}", units[exponent as usize - 1])
}

fn draw_scores(
    pen: &mut Pen<'_, '_>, spec: &SelectSpec, details: &BeatmapDetails, top: Affine, size: [f32; 2], elapsed: f64,
    retired: Option<f64>,
) {
    let width = size[0] - SCROLL_LEFT;
    if width <= 0.0 {
        return;
    }
    let replay = ReplaySpec { mod_background: spec.mod_background, mod_extender: spec.mod_extender, ..Default::default() };
    let viewport_bottom = top.apply(0.0, size[1]).1;
    for (index, score) in details.scores.iter().enumerate() {
        let (mut dx, mut alpha) = row_motion(index, elapsed);
        // BeatmapLeaderboardWedge.clearScores: only visible rows advance
        // the 20 ms stagger, and the 120 ms fade is Easing.Out.
        let delay = retired.map(|t| t + 20.0 * index as f64);
        if let Some(at) = delay.filter(|&at| elapsed >= at) {
            (dx, alpha) = row_motion(index, at);
            let p = super::timeline::progress(elapsed - at, 120.0, Easing::Out);
            dx += (-10.0 - dx) * p;
            alpha *= 1.0 - p;
        }
        let [x, y] = row_position(index, dx);
        if y >= size[1] {
            break;
        }
        if alpha <= 0.0 {
            continue;
        }
        let mut quads = Vec::new();
        let mut canvas = Canvas::new(&mut quads, pen.white);
        let mut row_pen = Pen { canvas: &mut canvas, assets: pen.assets, white: pen.white };
        let row_top = at(top, x, y);
        draw_row(&mut row_pen, spec, &replay, score, row_top, width, index, elapsed);
        let fade = scroll_fade(y - SCROLL_TOP, 0.0, size[1]);
        let row_pixels = row_top.d * ROW_HEIGHT;
        for mut q in quads {
            // Clip in screen Y without removing the inherited X shear.
            let (qy0, qy1) = (q.xform.ty, q.xform.apply(0.0, 1.0).1);
            if qy0 >= viewport_bottom {
                continue;
            }
            if qy1 > viewport_bottom {
                let part = (viewport_bottom - qy0) / (qy1 - qy0);
                q.xform.c *= part;
                q.xform.d *= part;
                q.uv[3] = q.uv[1] + (q.uv[3] - q.uv[1]) * part;
                for (upper, lower) in [(0, 1), (2, 3)] {
                    q.colours[lower] = mix(q.colours[upper], q.colours[lower], part);
                }
            }
            for (point, colour) in q.colours.iter_mut().enumerate() {
                let offset = q.xform.apply(0.0, (point % 2) as f32).1 - row_top.ty;
                let fraction = (offset / row_pixels).clamp(0.0, 1.0);
                colour[3] *= alpha * (fade[0] + (fade[1] - fade[0]) * fraction).clamp(0.0, 1.0);
            }
            pen.canvas.push(q);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_row(pen: &mut Pen<'_, '_>, spec: &SelectSpec, replay: &ReplaySpec, score: &ScoreRow, top: Affine, width: f32, index: usize, elapsed: f64) {
    let mode = display_mode(width);
    let frame = round_box(sheared(top), width, ROW_HEIGHT, 10.0);
    pen.canvas.masked_rect(&frame, frame.rect, opacity(BLUE_SCHEME.background3(), 0.4), NORMAL);
    let rank_width = if mode == DisplayMode::Full {
        let rank = rank_label(index + 1);
        let [w, h] = pen.measure(SEMIBOLD, &rank, font(18.0));
        let (x, y) = frame.to_screen.apply((RANK_WIDTH - w) / 2.0, ROW_HEIGHT / 2.0);
        let place = Affine { tx: x, ty: y - h * top.d / 2.0, ..top };
        pen.text(place, SEMIBOLD, &rank, font(18.0), BLUE_SCHEME.content1(), true, Some(&frame));
        RANK_WIDTH
    } else {
        0.0
    };
    let score_width = if spec.classic_score_display { CLASSIC_WIDTH } else { STANDARDISED_WIDTH }.min(width);
    let centre_width = width - rank_width - score_width;
    if centre_width > 0.0 {
        let centre = at(top, rank_width, 0.0);
        draw_identity(pen, spec, score, centre, centre_width, mode, elapsed - row_delay(index));
    }
    draw_grade(pen, replay, score, top, &frame, width, score_width, index, elapsed);
}

/// Lazer source: osu.Game/Users/CoverBackground.cs, osu.Game/Models/RealmUser.cs,
/// osu.Game/Users/Drawables/DrawableAvatar.cs and UpdateableTeamFlag.cs.
fn draw_identity(pen: &mut Pen<'_, '_>, spec: &SelectSpec, score: &ScoreRow, top: Affine, width: f32, mode: DisplayMode, elapsed: f64) {
    let mask = round_box(sheared(top), width, ROW_HEIGHT, 10.0);
    pen.canvas.masked_rect(&mask, mask.rect, opacity(BLUE_SCHEME.background5(), 0.4), NORMAL);
    // A RealmUser has no cover URL. CoverBackground supplies a gradient
    // instead, under the Cover parent's horizontal white-to-dark tint.
    let cover_fade = ((elapsed - 300.0) / 400.0).clamp(0.0, 1.0) as f32;
    let cover = Quad::new(pen.white, top.compose(&Affine::rect(-SHEAR * ROW_HEIGHT, 0.0, width + SHEAR * ROW_HEIGHT, ROW_HEIGHT)));
    let cover = Quad { colours: [
        opacity(BLACK, 0.1 * 0.5 * cover_fade), opacity(BLACK, 0.75 * 0.5 * cover_fade),
        opacity(BLACK, 0.1 * cover_fade), opacity(BLACK, 0.75 * cover_fade),
    ], ..cover };
    pen.canvas.push(cover.masked(mask.mask()));
    let avatar_size = ROW_HEIGHT.min(width);
    let avatar = round_box(sheared(top), avatar_size, ROW_HEIGHT, 10.0);
    if let Some(texture) = spec.guest_avatar.and_then(|i| pen.assets.get(i)) {
        let elapsed = (elapsed - 500.0).max(0.0);
        let opacity = (elapsed / 200.0).min(1.0) as f32 * transform(elapsed, 0.0, 1.0, 300.0);
        let size = ROW_HEIGHT * 1.1;
        let q = Quad::new(texture.slot, top.compose(&Affine::rect(
            (avatar_size - size) / 2.0 - SHEAR * ROW_HEIGHT / 2.0, (ROW_HEIGHT - size) / 2.0, size, size,
        )));
        pen.canvas.push(q.colour(colours::opacity(WHITE, opacity)).masked(avatar.mask()));
    }
    let stat_width = draw_statistics(pen, spec, score, top, width, mode, &mask);
    let name_x = avatar_size + 10.0;
    let date_style = font(14.0);
    let layout = pen.assets.layout_text(SEMIBOLD, &score.date, date_style);
    let [date_top, date_bottom] = glyph_extent(&layout).unwrap_or([0.0; 2]);
    let flag_height = 14.0;
    let first_line = (date_bottom - date_top).max(flag_height);
    let start_y = (ROW_HEIGHT - first_line - 18.0) / 2.0;
    let name = truncate(pen, SEMIBOLD, &score.username, font(18.0), width - stat_width - name_x - 10.0);
    if let Some(texture) = score.flag.and_then(|i| pen.assets.get(i)) {
        let q = Quad::new(texture.slot, top.compose(&Affine::rect(
            name_x - SHEAR * start_y, start_y + (first_line - flag_height) / 2.0, 20.0, 14.0,
        )));
        pen.canvas.push(q.masked(mask.mask()));
    }
    // A null team is absent from the flow (including its 5-unit spacing).
    pen.text(at(top, name_x + 25.0 - SHEAR * start_y, start_y + (first_line - date_bottom + date_top) / 2.0 - date_top),
        SEMIBOLD, &score.date, date_style, BLUE_SCHEME.content2(), true, Some(&mask));
    let y = start_y + first_line;
    pen.text(at(top, name_x - SHEAR * y, y), SEMIBOLD, &name, font(18.0), WHITE, true, Some(&mask));
}

fn draw_statistics(pen: &mut Pen<'_, '_>, spec: &SelectSpec, score: &ScoreRow, top: Affine, width: f32, mode: DisplayMode, mask: &Container) -> f32 {
    if mode == DisplayMode::Minimal {
        return 0.0;
    }
    let labels = &spec.labels;
    let combo_width = pen.measure(SEMIBOLD, &labels.combo, font(12.0))[0].max(60.0);
    let accuracy_width = pen.measure(SEMIBOLD, &labels.accuracy, font(12.0))[0].max(55.0);
    let compact = mode == DisplayMode::Compact;
    let (total_width, scale, total_height) = if compact {
        (combo_width.max(accuracy_width), 0.8, 56.0)
    } else {
        (combo_width + 20.0 + accuracy_width, 1.0, 28.0)
    };
    let y = (ROW_HEIGHT - total_height * scale) / 2.0;
    let occupied = (total_width + 10.0) * scale;
    let place = top.compose(&Affine::rect(width - occupied - SHEAR * ROW_HEIGHT / 2.0, y, scale, scale));
    for (x, y, label, value, perfect) in [
        (0.0, 0.0, &labels.combo, &score.combo, score.combo_perfect),
        (if compact { 0.0 } else { combo_width + 20.0 }, if compact { 28.0 } else { 0.0 },
            &labels.accuracy, &score.accuracy, score.accuracy_perfect),
    ] {
        pen.text(at(place, x, y), SEMIBOLD, label, font(12.0), BLUE_SCHEME.content2(), true, Some(mask));
        let colour = if perfect { colours::LIME1 } else { WHITE };
        pen.text(at(place, x, y + 12.0), BODY, value, font(16.0), colour, true, Some(mask));
    }
    occupied
}

#[allow(clippy::too_many_arguments)]
fn draw_grade(pen: &mut Pen<'_, '_>, replay: &ReplaySpec, score: &ScoreRow, top: Affine, frame: &Container, width: f32, score_width: f32, index: usize, elapsed: f64) {
    let grade = rank_colour(&score.rank);
    let score_x = width - score_width;
    let grade_width = GRADE_WIDTH.min(score_width);
    let grade_x = width - grade_width;
    let content_width = score_width - grade_width;
    let clear = opacity(BLUE_SCHEME.background3(), 0.0);
    let horizontal = |pen: &mut Pen<'_, '_>, mask: &Container, x: f32, w: f32, right: Colour| {
        let q = Quad::new(pen.white, mask.to_screen.compose(&Affine::rect(x, 0.0, w, ROW_HEIGHT)));
        pen.canvas.push(Quad { colours: [clear, clear, right, right], ..q }.masked(mask.mask()));
    };
    horizontal(pen, frame, score_x, content_width, grade);
    pen.canvas.masked_rect(frame, [grade_x, 0.0, grade_width, ROW_HEIGHT], grade, NORMAL);
    let triangles = TrianglesV2 { spawn_ratio: 2.0, velocity: 0.7, seed: index as u64, ..Default::default() };
    let dim = colours::darken(grade, 0.2);
    for q in triangles.quads(pen.white, [score_width, ROW_HEIGHT], at(top, score_x, 0.0), [clear, clear, dim, dim], elapsed) {
        pen.canvas.push(q.masked(frame.mask()));
    }

    let (letter, upper, lower) = rank_letter(&score.rank);
    let style = TextStyle { spacing: -2.0, ..font(14.0) };
    let layout = pen.assets.layout_text(NUMERIC, letter, style);
    let [glyph_top, glyph_bottom] = glyph_extent(&layout).unwrap_or([0.0; 2]);
    let grade_text = at(top, grade_x + (grade_width - layout.bounds[0]) / 2.0 - SHEAR * ROW_HEIGHT / 2.0,
        (ROW_HEIGHT - (glyph_bottom - glyph_top)) / 2.0 - glyph_top);
    let mut quads = Vec::new();
    let mut layer = Canvas::new(&mut quads, pen.white);
    pen.assets.draw_lazer_text(&mut layer, NUMERIC, at(grade_text, 0.0, 0.08 * 14.0), letter, style, opacity(BLACK, 0.3), NORMAL);
    let shadow_len = quads.len();
    let mut layer = Canvas::new(&mut quads, pen.white);
    pen.assets.draw_lazer_text(&mut layer, NUMERIC, grade_text, letter, style, WHITE, NORMAL);
    for (i, mut q) in quads.into_iter().enumerate() {
        if i >= shadow_len {
            let colour_at = |v: f32| {
                let y = (q.xform.apply(0.0, v).1 - grade_text.ty) / grade_text.d;
                mix(upper, lower, ((y - glyph_top) / (glyph_bottom - glyph_top).max(f32::EPSILON)).clamp(0.0, 1.0))
            };
            let (a, b) = (colour_at(0.0), colour_at(1.0));
            q.colours = [a, b, a, b];
        }
        pen.canvas.push(q.masked(frame.mask()));
    }
    if content_width <= 0.0 {
        return;
    }
    let score_mask = round_box(at(frame.to_screen, score_x, 0.0), content_width, ROW_HEIGHT, 10.0);
    horizontal(pen, &score_mask, 0.0, content_width, BLUE_SCHEME.background3());
    horizontal(pen, &score_mask, 0.0, content_width, opacity(grade, 0.5));
    let style = TextStyle { spacing: -1.5, fixed_width: Some(&['.', ',', ':', ' ']), ..font(28.0) };
    let layout = pen.assets.layout_text(LIGHT, &score.total, style);
    let [glyph_top, glyph_bottom] = glyph_extent(&layout).unwrap_or([0.0; 2]);
    let text_height = glyph_bottom - glyph_top;
    let icon_height = if score.mods.is_empty() { 0.0 } else { 4.0 + 80.0 * 0.75 * 0.3 - 2.0 };
    let y = (ROW_HEIGHT - text_height - icon_height) / 2.0;
    let value = at(top, grade_x - 10.0 - layout.bounds[0] - SHEAR * y, y - glyph_top);
    pen.text(value, LIGHT, &score.total, style, WHITE, true, Some(&score_mask));
    let icons_y = y + text_height - 2.0 + 4.0;
    let mut right = grade_x - 10.0 - SHEAR * (icons_y - 4.0);
    for m in score.mods.iter().rev() {
        let icon_width = unscaled_icon_width(m) * 0.3;
        let icon_at = top.compose(&Affine::rect(right - icon_width, icons_y - 3.0, 0.3, 0.3));
        let mut quads = Vec::new();
        replay.draw_icon(&mut Canvas::new(&mut quads, pen.white), pen.assets, icon_at, m);
        for q in quads {
            pen.canvas.push(q.masked(score_mask.mask()));
        }
        right -= icon_width - 10.0;
    }
}

/// `BeatmapMetadataWedge` (`StartHidden`, shown with the details area at
/// t = 0) for an offline guest: the online lookup completes with no
/// result, so genre and language read "-" and the ratings and fail/retry
/// wedges stay hidden. `top` is the details area's content (below the
/// header), `width` the area's width.
fn draw_metadata(
    pen: &mut Pen<'_, '_>, labels: &super::spec::Labels, details: &BeatmapDetails, history: &[(f64, &BeatmapDetails)], top: Affine,
    width: f32, t: f64,
) {
    // `PopIn`: FadeIn(300, OutQuint); X is already 0.
    let alpha = transform(t, 0.0, 1.0, METADATA_TRANSITION);
    if alpha <= 0.0 {
        return;
    }
    let label_style = font(14.0);
    let display_height = pen.measure(SEMIBOLD, &labels.creator, label_style)[1] + 14.0;
    let user = user_tags(history, t);
    // The inner flow autosizes over 100 ms (OutQuint): from 0 when it
    // loads, then whenever the user tags enter or leave the flow.
    let mut flow_height = Track::new(0.0f32);
    flow_height.push(0.0, METADATA_TRANSITION / 3.0, metadata_height(display_height, false), Easing::OutQuint);
    for &(at, present) in &user.presence {
        flow_height.push(at, METADATA_TRANSITION / 3.0, metadata_height(display_height, present), Easing::OutQuint);
    }
    let height = 2.0 * METADATA_PADDING_V + flow_height.value(t);
    let user_present = user.presence.iter().rev().find(|&&(at, _)| at <= t).is_some_and(|&(_, p)| p);
    let (white, assets) = (pen.white, pen.assets);
    pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        let mut pen = Pen { canvas, assets, white };
        // `Padding.Top = 4`, `Width = 0.9`; the flow is sheared and its
        // first wedge (`ShearAligningWrapper` at y 0) leans from its top-left.
        let origin = at(top, 0.0, 4.0);
        let wedge_width = width * 0.9;
        let wedge = round_box(sheared(origin), wedge_width, height, 10.0);
        pen.wedge_background(&wedge, BLUE_SCHEME);
        // Upright content, padded left 32, right 35, vertically 16.
        let content = at(origin, WEDGE_MARGIN, METADATA_PADDING_V);
        let content_width = wedge_width - WEDGE_MARGIN - 35.0;
        let column = content_width / 3.0;
        let dash = "-";
        fn date(d: &Option<String>) -> MetadataValue<'_> {
            d.as_deref().map_or(MetadataValue::Text("-"), MetadataValue::Date)
        }
        let source = if details.source.is_empty() { MetadataValue::Text(dash) } else { MetadataValue::Link(&details.source) };
        let columns = [
            [(&labels.creator, MetadataValue::Link(&details.mapper)), (&labels.genre, MetadataValue::Text(dash))],
            [(&labels.source, source), (&labels.language, MetadataValue::Text(dash))],
            [(&labels.submitted, date(&details.submitted)), (&labels.ranked, date(&details.ranked))],
        ];
        for (i, rows) in columns.into_iter().enumerate() {
            for (j, (label, value)) in rows.into_iter().enumerate() {
                let place = at(content, column * i as f32, (display_height + 10.0) * j as f32);
                draw_metadata_display(&mut pen, place, column, label, value, &wedge);
            }
        }
        // `userTags` follows the grid while present (alpha above 0), then
        // `mapperTags`.
        let mut y = 2.0 * display_height + 10.0 + 10.0;
        if user_present {
            if let Some(tags) = user.tags {
                let (assets, white) = (pen.assets, pen.white);
                pen.canvas.tinted([1.0, 1.0, 1.0, user.alpha], |canvas| {
                    let mut pen = Pen { canvas, assets, white };
                    draw_metadata_display(&mut pen, at(content, 0.0, y), content_width, &labels.user_tags, MetadataValue::Tags(tags), &wedge);
                });
            }
            y += display_height + 10.0;
        }
        draw_metadata_display(&mut pen, at(content, 0.0, y), content_width, &labels.mapper_tags, MetadataValue::Tags(&details.tags), &wedge);
    });
}

const METADATA_TRANSITION: f64 = 300.0;
const METADATA_PADDING_V: f32 = 16.0;

/// The metadata wedge's inner flow: the grid (two displays, 10 apart), 10,
/// the user tags and 10 while present (hidden ones take no room), then the
/// mapper tags.
fn metadata_height(display_height: f32, user_tags: bool) -> f32 {
    2.0 * display_height + 10.0 + 10.0 + if user_tags { display_height + 10.0 } else { 0.0 } + display_height
}

/// The user tags display at a time.
struct UserTags<'a> {
    alpha: f32,
    /// The last tags set (a fade-out keeps showing them).
    tags: Option<&'a [String]>,
    /// When it enters (alpha leaves 0) or leaves (a fade-out ends) the flow.
    presence: Vec<(f64, bool)>,
}

/// `updateUserTags` on each displayed beatmap (`history`, in time order;
/// the realm read is taken as immediate): no tags → `FadeOut(300,
/// OutQuint)`, else `FadeIn(300, OutQuint)` with the tags replaced.
fn user_tags<'a>(history: &[(f64, &'a BeatmapDetails)], t: f64) -> UserTags<'a> {
    let mut alpha = Track::new(0.0f32);
    let mut tags = None;
    let mut presence: Vec<(f64, bool)> = Vec::new();
    let mut hide_at = None;
    for &(at, d) in history.iter().take_while(|&&(at, _)| at <= t) {
        if let Some(end) = hide_at.take().filter(|&end| end <= at) {
            presence.push((end, false));
        }
        let present = presence.last().is_some_and(|&(_, present)| present);
        let on = !d.user_tags.is_empty();
        alpha.push(at, METADATA_TRANSITION, if on { 1.0 } else { 0.0 }, Easing::OutQuint);
        if on {
            tags = Some(d.user_tags.as_slice());
            if !present {
                presence.push((at, true));
            }
        } else if present {
            hide_at = Some(at + METADATA_TRANSITION);
        }
    }
    if let Some(end) = hide_at {
        presence.push((end, false));
    }
    UserTags { alpha: alpha.value(t), tags, presence }
}

/// `MetadataDisplay`'s content.
#[derive(Clone, Copy)]
enum MetadataValue<'a> {
    /// `contentText` (`Content2`), truncated to the display's width.
    Text(&'a str),
    /// `contentLink` (`Light2`), truncated to the display's width.
    Link(&'a str),
    /// `DrawableDate` (white, not truncated).
    Date(&'a str),
    Tags(&'a [String]),
}

/// One `MetadataDisplay` `width` wide (10 of it right padding) at `place`:
/// the Caption1 SemiBold label, then a 14-high line.
fn draw_metadata_display(pen: &mut Pen<'_, '_>, place: Affine, width: f32, label: &str, value: MetadataValue<'_>, mask: &Container) {
    let style = font(14.0);
    let [_, label_height] = pen.text(place, SEMIBOLD, label, style, BLUE_SCHEME.content1(), true, Some(mask));
    let line = at(place, 0.0, label_height);
    let inner = width - 10.0;
    match value {
        MetadataValue::Text(s) => {
            let s = truncate(pen, BODY, s, style, inner);
            pen.text(line, BODY, &s, style, BLUE_SCHEME.content2(), true, Some(mask));
        }
        MetadataValue::Link(s) => {
            let s = truncate(pen, BODY, s, style, inner);
            pen.text(line, BODY, &s, style, BLUE_SCHEME.light2(), true, Some(mask));
        }
        MetadataValue::Date(s) => {
            pen.text(line, BODY, s, style, WHITE, true, Some(mask));
        }
        MetadataValue::Tags(tags) => {
            let widths: Vec<f32> = tags.iter().map(|tag| pen.measure(BODY, tag, style)[0]).collect();
            let (shown, overflow_x) = tags_layout(&widths, inner);
            let mut x = 0.0;
            for (tag, w) in tags.iter().zip(&widths).take(shown) {
                pen.text(at(line, x, 0.0), BODY, tag, style, BLUE_SCHEME.light2(), true, Some(mask));
                x += w + TAG_SPACING;
            }
            if let Some(x) = overflow_x {
                draw_tags_overflow(pen, at(line, x, 0.0), style, mask);
            }
        }
    }
}

/// Lazer source: BeatmapMetadataWedge.TagsLine.cs (`TagsOverflowButton`).
fn draw_tags_overflow(pen: &mut Pen<'_, '_>, place: Affine, style: TextStyle<'_>, wedge: &Container) {
    let button = round_box(place, 14.0, 14.0, 1.5);
    // The inset row clears the wedge's side edges. Clip the animated
    // height in screen space while the quad retains the button's corners.
    let [x, y, _, h] = wedge.rect;
    let (_, top) = wedge.to_screen.apply(x, y);
    let (_, bottom) = wedge.to_screen.apply(x, y + h);
    pen.canvas.clipped([f32::NEG_INFINITY, top, f32::INFINITY, bottom], |canvas| {
        canvas.masked_rect(&button, button.rect, BLUE_SCHEME.light1(), NORMAL);
    });
    let [dw, _] = pen.measure(BOLD, "...", style);
    pen.text(at(place, (14.0 - dw) / 2.0, -2.0), BOLD, "...", style, BLUE_SCHEME.background4(), true, Some(wedge));
}

const TAG_SPACING: f32 = 4.0;

/// `TagsLine.updateLayout` for tags `widths` in a line `width` wide: how
/// many tags show (those ending before the limit, which leaves room for
/// the 14-wide overflow button and 5 more) and, when some are hidden, the
/// overflow button's X (after the shown tags, as hidden tags leave the flow).
fn tags_layout(widths: &[f32], width: f32) -> (usize, Option<f32>) {
    if widths.is_empty() {
        return (0, None);
    }
    let limit = width - 14.0 - 5.0;
    let mut x = 0.0;
    let mut shown = 0;
    for &w in widths {
        if x + w < limit {
            shown += 1;
        } else {
            break;
        }
        x += w + TAG_SPACING;
    }
    let overflow = (shown < widths.len()).then(|| widths[..shown].iter().map(|w| w + TAG_SPACING).sum());
    (shown, overflow)
}

/// Lazer source: osu.Game/Online/Placeholders/MessagePlaceholder.cs and
/// Placeholder.cs, animated by BeatmapLeaderboardWedge.SetState.
fn draw_placeholder(pen: &mut Pen<'_, '_>, text: &str, top: Affine, size: [f32; 2], elapsed: f64) {
    let style = font(22.0);
    let icon = EXCLAMATION_CIRCLE.to_string();
    let icon_width = pen.measure(AWESOME, &icon, style)[0];
    let text_width = pen.measure(MEDIUM, text, style)[0];
    let scale = transform(elapsed, 0.8, 1.0, 900.0);
    let width = icon_width + 10.0 + text_width;
    let place = top.compose(&Affine::rect((size[0] - width * scale) / 2.0, (size[1] - 22.0 * scale) / 2.0, scale, scale));
    let colour = opacity(WHITE, transform(elapsed, 0.0, 1.0, 300.0));
    pen.text(place, AWESOME, &icon, style, colour, true, None);
    pen.text(at(place, icon_width + 10.0, 0.0), MEDIUM, text, style, colour, true, None);
}

pub(super) fn texts(spec: &SelectSpec) -> Vec<(FontUsage, String)> {
    let labels = &spec.labels;
    let mut texts = Vec::new();
    if !labels.ranking_tab {
        let label_texts = [
            &labels.creator, &labels.genre, &labels.source, &labels.language, &labels.submitted, &labels.ranked, &labels.mapper_tags,
            &labels.user_tags,
        ];
        texts.extend(label_texts.into_iter().map(|s| (SEMIBOLD, s.clone())));
        texts.push((BOLD, "...".into()));
        texts.push((BODY, format!("-{ELLIPSIS}")));
        for d in &spec.details {
            let values = [&d.mapper, &d.source].into_iter().chain(&d.tags).chain(&d.user_tags).chain(d.submitted.iter()).chain(d.ranked.iter());
            texts.extend(values.map(|s| (BODY, s.clone())));
        }
    }
    texts.extend([
        (ALTERNATE, labels.selected_mods.clone()),
        (BODY, format!("{}{ELLIPSIS}", labels.details)),
        (BODY, labels.ranking.clone()),
        (BODY, labels.sort_value.clone()),
        (BODY, labels.scope_value.clone()),
        (SEMIBOLD, labels.details.clone()),
        (SEMIBOLD, labels.ranking.clone()),
        (SEMIBOLD, labels.sort.clone()),
        (SEMIBOLD, labels.scope.clone()),
        (SEMIBOLD, labels.combo.clone()),
        (SEMIBOLD, labels.accuracy.clone()),
        (SEMIBOLD, format!("#{ELLIPSIS}0123456789.kMG")),
        (AWESOME, format!("{CHEVRON}{EXCLAMATION_CIRCLE}\u{f013}\u{f111}")),
        (MEDIUM, labels.no_records.clone()),
        (NUMERIC, "SABCDF".into()),
        (LIGHT, "m0123456789,".into()),
    ]);
    for row in spec.details.iter().flat_map(|d| &d.scores) {
        texts.push((SEMIBOLD, row.username.clone()));
        texts.push((SEMIBOLD, row.date.clone()));
        texts.push((BODY, row.combo.clone()));
        texts.push((BODY, row.accuracy.clone()));
        texts.extend(row.mods.iter().map(|m| (BOLD, m.extended.clone())));
    }
    texts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_mode_uses_the_classic_width_in_all_thresholds() {
        for (threshold, below, at) in [
            (410.0, DisplayMode::Minimal, DisplayMode::Compact),
            (485.0, DisplayMode::Compact, DisplayMode::Regular),
            (525.0, DisplayMode::Regular, DisplayMode::Full),
        ] {
            assert_eq!(display_mode(threshold - 0.01), below);
            assert_eq!(display_mode(threshold), at);
        }
    }

    #[test]
    fn row_position_inherits_the_scroll_shear() {
        assert_eq!(row_position(0, 0.0), [79.0, 5.0]);
        assert_eq!(row_position(1, 0.0), [68.2, 59.0]);
        let [x, y] = row_position(1, -20.0);
        assert!((x - 48.2).abs() < 0.00001);
        assert_eq!(y, 59.0);
    }

    #[test]
    fn fade_uses_the_scroll_clock_and_one_row_height() {
        assert_eq!(scroll_fade(0.0, 0.0, 436.0), [1.0, 1.0]);
        assert_eq!(scroll_fade(400.0, 0.0, 425.0), [1.0, 0.5]);
        assert_eq!(scroll_fade(30.0, 9.0, 436.0), [1.0 - 29.0 / 50.0, 1.0]);
        assert_eq!(scroll_fade(500.0, 0.0, 425.0), [0.0, 0.0]);
    }

    #[test]
    fn tags_stop_before_the_overflow_room_and_the_button_follows_them() {
        // 200 wide: tags must end before 200 − 14 − 5 = 181.
        assert_eq!(tags_layout(&[], 200.0), (0, None));
        assert_eq!(tags_layout(&[50.0, 50.0], 200.0), (2, None));
        assert_eq!(tags_layout(&[80.0, 80.0, 30.0], 200.0), (2, Some(168.0)));
        // 80 + 4 + 97 = 181 is not before the limit.
        assert_eq!(tags_layout(&[80.0, 97.0], 200.0), (1, Some(84.0)));
        assert_eq!(tags_layout(&[190.0], 200.0), (0, Some(0.0)));
    }

    #[test]
    fn metadata_wedge_stacks_two_rows_then_the_tags() {
        // Each display: a 14-unit label line plus the 14-high content line.
        assert_eq!(metadata_height(28.0, false), 28.0 + 10.0 + 28.0 + 10.0 + 28.0);
        assert_eq!(metadata_height(28.0, true), 28.0 + 10.0 + 28.0 + 10.0 + 28.0 + 10.0 + 28.0);
    }

    #[test]
    fn user_tags_fade_in_with_their_tags_and_leave_the_flow_after_fading_out() {
        let tagged = BeatmapDetails { user_tags: vec!["tech".into()], ..Default::default() };
        let plain = BeatmapDetails::default();
        let history = [(0.0, &tagged), (1000.0, &plain), (1100.0, &tagged), (2000.0, &plain)];
        let early = user_tags(&history, 150.0);
        assert!(early.alpha > 0.9 && early.tags.is_some());
        assert_eq!(early.presence, vec![(0.0, true)]);
        // Fading out at 1000 is cut by the fade-in at 1100: still present.
        let mid = user_tags(&history, 1200.0);
        assert_eq!(mid.presence, vec![(0.0, true)]);
        // The last fade-out ends at 2300; the old tags show meanwhile.
        let late = user_tags(&history, 2200.0);
        assert!(late.alpha > 0.0 && late.alpha < 0.1 && late.tags.is_some());
        assert_eq!(late.presence, vec![(0.0, true), (2300.0, false)]);
        assert_eq!(user_tags(&[(0.0, &plain)], 500.0).presence, vec![]);
    }

    #[test]
    fn tag_row_leaves_at_the_end_of_the_fade_during_another_untagged_selection() {
        let tagged = BeatmapDetails { user_tags: vec!["tech".into()], ..Default::default() };
        let plain = BeatmapDetails::default();
        let history = [(0.0, &tagged), (1000.0, &plain), (1300.0, &plain)];
        let tags = user_tags(&history, 1300.0);
        assert_eq!(tags.alpha, 0.0);
        assert_eq!(tags.presence, [(0.0, true), (1300.0, false)]);
    }

    #[test]
    fn tags_overflow_background_stops_at_the_animated_wedge_edge() {
        let assets = crate::lazer_play::assets::Assets::default();
        let mut quads = Vec::new();
        let mut canvas = Canvas::new(&mut quads, 0);
        let mut pen = Pen { canvas: &mut canvas, assets: &assets, white: 0 };
        let place = Affine::rect(20.0, 106.0, 1.0, 1.0);
        for height in [94.0, 110.0] {
            let wedge = round_box(sheared(Affine::IDENTITY), 600.0, height, 10.0);
            draw_tags_overflow(&mut pen, place, font(14.0), &wedge);
        }
        assert_eq!(quads.len(), 1);
        assert_eq!(quads[0].xform.ty, 106.0);
        assert_eq!(quads[0].xform.d, 4.0);
        assert!(quads[0].mask.is_some());
    }

    #[test]
    fn rank_matches_the_metric_format() {
        assert_eq!(rank_label(1), "#1");
        assert_eq!(rank_label(999), "#999");
        assert_eq!(rank_label(1_234), "#1.2k");
        assert_eq!(rank_label(12_345), "#12k");
    }

    #[test]
    fn set_scores_delays_each_row_thirty_milliseconds() {
        assert_eq!(row_motion(0, 200.0), (-20.0, 0.0));
        assert_eq!(row_motion(1, 229.0), (-20.0, 0.0));
        assert_eq!(row_motion(1, 530.0), (0.0, 1.0));
        assert!(row_motion(0, 250.0).1 > row_motion(1, 250.0).1);
    }
}
