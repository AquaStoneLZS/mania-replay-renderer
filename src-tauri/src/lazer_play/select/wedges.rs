//! The left side of song select (L4.1c): the title wedge with its
//! difficulty display.
//!
//! Lazer source: osu.Game/Screens/Select/SongSelect.cs (the sheared left
//! column, 20 past the screen's top-left), BeatmapTitleWedge.cs (+
//! .DifficultyDisplay.cs, .DifficultyStatisticsDisplay.cs,
//! .StatisticDifficulty.cs, .Statistic.cs, .StatisticPlayCount.cs,
//! .FavouriteButton.cs), WedgeBackground.cs, osu.Game/Graphics/Containers/
//! ShearAligningWrapper.cs, osu.Game/Beatmaps/Drawables/StarRatingDisplay.cs,
//! osu.Game/Overlays/MarqueeContainer.cs.
//!
//! `ShearAligningWrapper` pads each child by the column's shear at its
//! height, so upright content lines up on one vertical edge while each
//! wedge's own box leans with the shear from its top-left.

use super::marquee;
use super::colours::{self, for_star_difficulty, for_star_difficulty_text, opacity, Colour, Provider};
use super::panels::{format_stars, STAR};
use super::spec::{BeatmapDetails, SelectSpec, status};
use crate::framework::easing::{value_at, Easing};
use crate::framework::text::TextStyle;
use crate::gpu::quad::{Affine, Container, Quad};
use crate::gpu::SpriteBlend;
use crate::lazer_play::assets::{Assets, FontUsage};
use crate::lazer_play::stage::Canvas;

/// `OsuGame.SHEAR.X`.
pub const SHEAR: f32 = 0.2;
/// `SongSelect.CORNER_RADIUS_HIDE_OFFSET` and `WEDGE_CONTENT_MARGIN`.
const HIDE_OFFSET: f32 = 20.0;
const CONTENT_MARGIN: f32 = HIDE_OFFSET + 12.0;
/// `SongSelect.ENTER_DURATION`.
const ENTER: f64 = 600.0;
/// The title wedge's height: its fill flow (32 top padding; pill 16,
/// title 32 − 4, artist 18, statistics 30, difficulty display 83, 4 apart).
pub const TITLE_HEIGHT: f32 = 223.0;
/// `FontAwesome.Regular.Heart`.
const HEART: char = '\u{f004}';

const SEMIBOLD: FontUsage = FontUsage::torus("SemiBold");
const REGULAR: FontUsage = FontUsage::torus("Regular");
const BOLD: FontUsage = FontUsage::torus("Bold");
const TITLE: FontUsage = FontUsage { family: "Torus-Alternate", weight: "Regular" };
const AWESOME_REGULAR: FontUsage = FontUsage { family: "FontAwesome", weight: "Regular" };

pub(super) fn sheared(at: Affine) -> Affine {
    at.compose(&Affine { c: -SHEAR, ..Affine::IDENTITY })
}

/// Draws into `canvas` with lazer's text and shadow rules.
pub(super) struct Pen<'a, 'c> {
    pub canvas: &'c mut Canvas<'a>,
    pub assets: &'c Assets,
    pub white: u32,
}

impl Pen<'_, '_> {
    /// Text at `at` (its top-left), optionally masked; returns its size.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &mut self, at: Affine, usage: FontUsage, s: &str, style: TextStyle, colour: Colour, shadow: bool,
        mask: Option<&Container>,
    ) -> [f32; 2] {
        let mut quads = Vec::new();
        let mut layer = Canvas::new(&mut quads, self.white);
        if shadow {
            let offset = at.compose(&Affine::rect(0.0, 0.06 * style.size, 1.0, 1.0));
            self.assets.draw_lazer_text(&mut layer, usage, offset, s, style, [0.0, 0.0, 0.0, 0.2 * colour[3]], SpriteBlend::Normal);
        }
        let placed = self.assets.draw_lazer_text(&mut layer, usage, at, s, style, colour, SpriteBlend::Normal);
        for q in quads {
            self.canvas.push(match mask { Some(m) => q.masked(m.mask()), None => q });
        }
        placed.bounds
    }

    pub fn measure(&self, usage: FontUsage, s: &str, style: TextStyle) -> [f32; 2] {
        self.assets.layout_text(usage, s, style).bounds
    }

    /// A texture fitted into a `size` square at `at`.
    pub fn icon(&mut self, tex: Option<usize>, at: Affine, size: f32, colour: Colour) {
        let Some(tex) = tex.and_then(|i| self.assets.get(i)) else { return };
        let fit = size / tex.width.max(tex.height);
        let (w, h) = (tex.width * fit, tex.height * fit);
        self.canvas.push(Quad::new(tex.slot, at.compose(&Affine::rect((size - w) / 2.0, (size - h) / 2.0, w, h))).colour(colour));
    }

    /// `WedgeBackground` over `mask`'s rect.
    pub fn wedge_background(&mut self, mask: &Container, colours: Provider) {
        let [x, y, w, h] = mask.rect;
        let b2 = colours.background2();
        let b5 = colours.background5();
        let glow = Quad::new(self.white, mask.to_screen.compose(&Affine::rect(x, y, w * 0.6, h)));
        let glow = Quad { colours: [opacity(b2, 0.5), opacity(b2, 0.5), opacity(b2, 0.0), opacity(b2, 0.0)], blend: SpriteBlend::Additive, ..glow };
        self.canvas.push(glow.masked(mask.mask()));
        self.canvas.masked_rect(mask, [x, y, w * 0.7, h], opacity(b5, 0.9), SpriteBlend::Normal);
        let right = Quad::new(self.white, mask.to_screen.compose(&Affine::rect(x + w * 0.7, y, w * 0.3, h)));
        let right = Quad { colours: [opacity(b5, 0.9), opacity(b5, 0.9), opacity(b5, 0.6), opacity(b5, 0.6)], ..right };
        self.canvas.push(right.masked(mask.mask()));
    }
}

/// The left column: its top-left (UI) and width.
pub fn column(size: [f32; 2]) -> (Affine, f32) {
    let [width, height] = size;
    let screen = height - super::TOOLBAR_HEIGHT;
    let bonus = (width / screen - 2.0).max(0.0);
    let column = (width * 0.5).min(700.0 + bonus * 100.0);
    (Affine::rect(-HIDE_OFFSET, super::TOOLBAR_HEIGHT - HIDE_OFFSET, 1.0, 1.0), column + HIDE_OFFSET)
}

/// `PopIn`: in from −150 over `ENTER_DURATION` (OutQuint), alpha within a
/// third of it (`Easing.In`).
pub fn pop_in(shown: f64, t: f64) -> (f32, f32) {
    let x = value_at(t.min(shown + ENTER), -150.0, 0.0, shown, shown + ENTER, Easing::OutQuint) as f32;
    let a = value_at(t.min(shown + ENTER / 3.0), 0.0, 1.0, shown, shown + ENTER / 3.0, Easing::In) as f32;
    (x, a)
}

pub(super) fn pop_out(elapsed: f64, to: f32) -> (f32, f32) {
    let x = to * super::timeline::progress(elapsed, ENTER, Easing::OutQuint);
    let alpha = 1.0 - super::timeline::progress(elapsed, ENTER / 3.0, Easing::In);
    (x, alpha)
}

/// `BeatmapTitleWedge`'s marquee `OverflowSpacing`.
const MARQUEE_SPACING: f32 = 50.0;

/// A marquee row's width at `y` in the title wedge: the fill flow is the
/// wedge's width less its 32 left padding, and `ShearAligningWrapper` pads
/// the row by `SHEAR · y` (its relative Y times the shear width), so the
/// row ends on the wedge's sheared right edge.
fn marquee_width(wedge_width: f32, y: f32, margin: f32) -> f32 {
    wedge_width - CONTENT_MARGIN - SHEAR * y - margin
}

fn style(size: f32) -> TextStyle<'static> {
    TextStyle { size, ..Default::default() }
}

/// The title wedge for `details` at `t` (the wedges show at `shown`);
/// `history` lists each beatmap displayed so far with its time.
#[allow(clippy::too_many_arguments)]
pub fn draw_title(
    pen: &mut Pen<'_, '_>, spec: &SelectSpec, details: &BeatmapDetails, history: &[(f64, &BeatmapDetails)], ui: Affine,
    size: [f32; 2], shown: f64, t: f64, stars: f64,
) {
    let colours = colours::BLUE_SCHEME;
    let (origin, width) = column(size);
    let (dx, alpha) = pop_in(shown, t);
    if alpha <= 0.0 {
        return;
    }
    let top = ui.compose(&origin).compose(&Affine::rect(dx, 0.0, 1.0, 1.0));
    let canvas_tint = [1.0, 1.0, 1.0, alpha];
    let white = pen.white;
    let assets = pen.assets;
    pen.canvas.tinted(canvas_tint, |canvas| {
        let mut pen = Pen { canvas, assets, white };
        let mut wedge = Container::new([0.0, 0.0, width, TITLE_HEIGHT], sheared(top));
        wedge.corner_radius = 10.0;
        pen.wedge_background(&wedge, colours);
        // Upright content: the fill flow from (32, 32).
        let at = |x: f32, y: f32| top.compose(&Affine::rect(x, y, 1.0, 1.0));
        let x0 = CONTENT_MARGIN;
        // Status pill (Caption1 bold, 6/1 padding; `ShowUnknownStatus`).
        let pill_style = style(14.0);
        let [tw, _] = pen.measure(BOLD, &details.status_text, pill_style);
        let (pw, ph) = (tw + 12.0, 14.0 + 2.0);
        let mut pill = Container::new([0.0, 0.0, pw, ph], at(x0, 32.0));
        pill.corner_radius = ph / 2.0;
        let background = colours::for_status(details.status).unwrap_or(colours.light1());
        let foreground = if details.status == status::GRAVEYARD { colours.background1() } else { colours.background3() };
        pen.canvas.masked_rect(&pill, [0.0, 0.0, pw, ph], background, SpriteBlend::Normal);
        pen.text(at(x0 + 6.0, 33.0), BOLD, &details.status_text, pill_style, foreground, true, Some(&pill));
        // Title (`OsuFont.Style.Title`) and artist (Heading2, 1 in), each in
        // a `MarqueeContainer` (`OverflowSpacing = 50`) clipped by the wedge.
        let lines: [(f32, f32, FontUsage, f32, fn(&BeatmapDetails) -> &str); 2] = [
            (52.0, 0.0, TITLE, 32.0, |d| &d.title),
            (84.0, 1.0, SEMIBOLD, 18.0, |d| &d.artist),
        ];
        for (y, margin, usage, size, text) in lines {
            let available = marquee_width(width, y, margin);
            let contents: Vec<marquee::Content> = history.iter()
                .map(|&(time, d)| marquee::Content {
                    time,
                    width: pen.measure(usage, text(d), style(size))[0],
                    available,
                    spacing: MARQUEE_SPACING,
                })
                .collect();
            let (x, copy) = marquee::offset(&contents, t);
            let s = text(details);
            let [w, _] = pen.text(at(x0 + margin + x, y), usage, s, style(size), colours::WHITE, true, Some(&wedge));
            if copy {
                pen.text(at(x0 + margin + x + w + MARQUEE_SPACING, y), usage, s, style(size), colours::WHITE, true, Some(&wedge));
            }
        }
        draw_statistics(&mut pen, spec, details, top, 106.0, colours);
        draw_difficulty(&mut pen, details, top, width, 140.0, t - shown, stars, colours);
    });
}

/// The statistics row (height 30): play count and favourites on sheared
/// dark boxes, then length and BPM.
fn draw_statistics(pen: &mut Pen<'_, '_>, spec: &SelectSpec, details: &BeatmapDetails, top: Affine, y: f32, colours: Provider) {
    let value_style = style(18.0);
    let content2 = colours.content2();
    let mut x = 0.0;
    // `StatisticPlayCount` (background, left padding 32, min 50, margin −32
    // against the flow's 32): offline the count is "-".
    let play_text = "-";
    let tw = pen.measure(SEMIBOLD, play_text, value_style)[0].max(50.0);
    let w = CONTENT_MARGIN + 18.0 + 4.0 + tw + 10.0;
    let mut boxed = Container::new([0.0, 0.0, w, 30.0], sheared(top.compose(&Affine::rect(x, y, 1.0, 1.0))));
    boxed.corner_radius = 5.0;
    pen.canvas.masked_rect(&boxed, [0.0, 0.0, w, 30.0], [0.0, 0.0, 0.0, 0.2], SpriteBlend::Normal);
    let icon_x = x + CONTENT_MARGIN;
    pen.icon(spec.icons[0], top.compose(&Affine::rect(icon_x, y + 6.0, 1.0, 1.0)), 18.0, content2);
    let [vw, _] = pen.measure(SEMIBOLD, play_text, value_style);
    pen.text(top.compose(&Affine::rect(icon_x + 22.0 + (tw - vw) / 2.0, y + 5.0, 1.0, 1.0)), SEMIBOLD, play_text, value_style, content2, true, None);
    x += w + 2.0;
    // `FavouriteButton` with no online set: a white outline heart and "-".
    let fav_text = "-";
    let fw = pen.measure(SEMIBOLD, fav_text, value_style)[0].max(25.0);
    let w = 10.0 + 18.0 + 4.0 + fw + 10.0;
    let mut boxed = Container::new([0.0, 0.0, w, 30.0], sheared(top.compose(&Affine::rect(x, y, 1.0, 1.0))));
    boxed.corner_radius = 5.0;
    pen.canvas.masked_rect(&boxed, [0.0, 0.0, w, 30.0], [0.0, 0.0, 0.0, 0.2], SpriteBlend::Normal);
    let heart = HEART.to_string();
    let [hw, hh] = pen.measure(AWESOME_REGULAR, &heart, style(18.0));
    pen.text(top.compose(&Affine::rect(x + 10.0 + (18.0 - hw) / 2.0, y + 6.0 + (18.0 - hh) / 2.0, 1.0, 1.0)), AWESOME_REGULAR, &heart, style(18.0), colours::WHITE, false, None);
    let [vw, _] = pen.measure(SEMIBOLD, fav_text, value_style);
    pen.text(top.compose(&Affine::rect(x + 32.0 + (fw - vw) / 2.0, y + 5.0, 1.0, 1.0)), SEMIBOLD, fav_text, value_style, content2, true, None);
    x += w + 2.0;
    // Length and BPM: no background, 5 apart vertically centred.
    for (i, (icon, text)) in [(spec.icons[1], &details.length), (spec.icons[2], &details.bpm)].into_iter().enumerate() {
        if i == 1 {
            x += 5.0;
        }
        pen.icon(icon, top.compose(&Affine::rect(x, y + 6.0, 1.0, 1.0)), 18.0, content2);
        let [tw, _] = pen.text(top.compose(&Affine::rect(x + 22.0, y + 5.0, 1.0, 1.0)), SEMIBOLD, text, value_style, content2, true, None);
        x += 22.0 + tw + 2.0;
    }
}

/// `StarRatingDisplay` (Regular)'s height.
pub(super) const STAR_PILL_HEIGHT: f32 = 14.4 + 1.5 + 4.0;

fn star_label(stars: f64) -> String {
    if stars < 0.0 { "-".to_string() } else { format_stars(stars) }
}

const STAR_DIGITS: TextStyle<'static> = TextStyle { size: 14.4, spacing: -1.4, fixed_width: Some(&['.', ',', ':', ' ']) };

/// `StarRatingDisplay` (Regular)'s width.
pub(super) fn star_pill_width(pen: &Pen<'_, '_>, stars: f64) -> f32 {
    8.0 + 3.0 + pen.measure(BOLD, &star_label(stars), STAR_DIGITS)[0].max(25.0) + 16.0
}

/// `StarRatingDisplay` (Regular: 8/2 margins) with its top-left at `at`;
/// returns its size.
pub(super) fn star_pill(pen: &mut Pen<'_, '_>, at: Affine, stars: f64) -> [f32; 2] {
    let label = star_label(stars);
    let digits = STAR_DIGITS;
    let [tw, _] = pen.measure(BOLD, &label, digits);
    let text_col = tw.max(25.0);
    let (w, h) = (star_pill_width(pen, stars), STAR_PILL_HEIGHT);
    let mut pill = Container::new([0.0, 0.0, w, h], at);
    pill.corner_radius = h / 2.0;
    let foreground = for_star_difficulty_text(stars);
    pen.canvas.masked_rect(&pill, [0.0, 0.0, w, h], for_star_difficulty(stars), SpriteBlend::Normal);
    if let Some(font) = &pen.assets.awesome_solid {
        if let Some(glyph) = font.font.glyph(STAR) {
            if let Some(Some(tex)) = font.pages.get(usize::from(glyph.page)) {
                let (gw, gh) = (f32::from(glyph.width), f32::from(glyph.height));
                let fit = 8.0 / gw.max(gh);
                let uv = [f32::from(glyph.x) / tex.width, f32::from(glyph.y) / tex.height,
                    (f32::from(glyph.x) + gw) / tex.width, (f32::from(glyph.y) + gh) / tex.height];
                let q = Quad::new(tex.slot, at.compose(&Affine::rect(8.0 + (8.0 - gw * fit) / 2.0, (h - gh * fit) / 2.0, gw * fit, gh * fit)));
                pen.canvas.push(Quad { uv, ..q.colour(foreground) });
            }
        }
    }
    let x = 8.0 + 8.0 + 3.0 + (text_col - tw) / 2.0;
    pen.assets.draw_lazer_text(pen.canvas, BOLD, at.compose(&Affine::rect(x, (h - 1.5 - 14.4) / 2.0, 1.0, 1.0)), &label, digits, foreground, SpriteBlend::Normal);
    [w, h]
}

/// `DifficultyDisplay` at `y` in the wedge: the rating and name line, then
/// the statistics box. `elapsed` runs from the wedges showing.
#[allow(clippy::too_many_arguments)]
fn draw_difficulty(
    pen: &mut Pen<'_, '_>, details: &BeatmapDetails, top: Affine, width: f32, y: f32, elapsed: f64, stars: f64,
    colours: Provider,
) {
    let place = top.compose(&Affine::rect(0.0, y, 1.0, 1.0));
    let mut display = Container::new([0.0, 0.0, width, 83.0], sheared(place));
    display.corner_radius = 10.0;
    pen.wedge_background(&display, colours);
    // `ForegroundTextColour`: the pill's text colour from 6.5 stars, else
    // its background.
    let accent = if stars >= colours::STAR_DEFINED_COLOUR_CUTOFF { for_star_difficulty_text(stars) } else { for_star_difficulty(stars) };
    let [pw, _] = star_pill(pen, place.compose(&Affine::rect(CONTENT_MARGIN, 5.0, 1.0, 1.0)), stars);
    let body = style(16.0);
    let mut x = CONTENT_MARGIN + pw + 6.0;
    let line_bottom = 5.0 + 20.0 - 2.0;
    for (usage, text, colour, shadow) in [
        (SEMIBOLD, details.difficulty.as_str(), accent, true),
        (REGULAR, " mapped by ", accent, true),
        (SEMIBOLD, details.mapper.as_str(), colours.light2(), true),
    ] {
        let [tw, th] = pen.measure(usage, text, body);
        pen.text(place.compose(&Affine::rect(x, line_bottom - th, 1.0, 1.0)), usage, text, body, colour, shadow, Some(&display));
        x += tw;
    }
    // The statistics box: 53 high with 2 bottom/right border, an inner
    // sheared box (`Background5` at 0.8) and the grid 7.5 in.
    let box_top = 30.0;
    let inner_h = 7.5 + 34.0 + 7.5;
    let mut inner = Container::new([0.0, 0.0, width - 2.0, inner_h], sheared(place.compose(&Affine::rect(0.0, box_top, 1.0, 1.0))));
    inner.corner_radius = 8.0;
    pen.canvas.masked_rect(&inner, [0.0, 0.0, width - 2.0, inner_h], opacity(colours.background5(), 0.8), SpriteBlend::Normal);
    let row = place.compose(&Affine::rect(0.0, box_top + 7.5, 1.0, 1.0));
    // Right: the attributes (auto-sized); left: the counts.
    let fade = value_at(elapsed.min(200.0), 0.0, 1.0, 0.0, 200.0, Easing::InQuint) as f32;
    let widths = |pen: &Pen<'_, '_>, labels: &mut dyn Iterator<Item = &str>| {
        labels.map(|l| pen.measure(SEMIBOLD, l, style(14.0))[0].min(85.0)).fold(65.0f32, f32::max)
    };
    let attr_w = widths(pen, &mut details.attributes.iter().map(|a| a.0.as_str()));
    let n = details.attributes.len() as f32;
    let attrs_width = attr_w * n + 8.0 * (n - 1.0).max(0.0);
    let right = width - 2.0 - 20.0 - attrs_width;
    for (i, (label, original, adjusted, max)) in details.attributes.iter().enumerate() {
        let x = right + i as f32 * (attr_w + 8.0);
        statistic(pen, row, x, attr_w, label, *original, *adjusted, *max, None, accent, elapsed, fade, colours);
    }
    let count_w = widths(pen, &mut details.counts.iter().map(|c| c.0.as_str()));
    for (i, (label, content, share)) in details.counts.iter().enumerate() {
        let x = CONTENT_MARGIN + i as f32 * (count_w + 8.0);
        statistic(pen, row, x, count_w, label, *share, *share, 1.0, Some(content), accent, elapsed, fade, colours);
    }
}

/// `StatisticDifficulty`: a 2-high bar (black track, accent fill growing
/// over 300 ms), the label and the value.
#[allow(clippy::too_many_arguments)]
fn statistic(
    pen: &mut Pen<'_, '_>, row: Affine, x: f32, w: f32, label: &str, value: f32, adjusted: f32, max: f32,
    content: Option<&str>, accent: Colour, elapsed: f64, alpha: f32, colours: Provider,
) {
    if alpha <= 0.0 {
        return;
    }
    let bar = |pen: &mut Pen<'_, '_>, fraction: f32, colour: Colour| {
        if fraction <= 0.0 {
            return;
        }
        let mut c = Container::new([0.0, 0.0, w * fraction, 2.0], row.compose(&Affine::rect(x, 0.0, 1.0, 1.0)));
        c.corner_radius = 1.0;
        pen.canvas.masked_rect(&c, [0.0, 0.0, w * fraction, 2.0], colour, SpriteBlend::Normal);
    };
    let grow = |target: f32| value_at(elapsed.min(300.0), 0.0, f64::from(target), 0.0, 300.0, Easing::OutQuint) as f32;
    let fraction = |v: f32| if max == 0.0 { 0.0 } else { (v / max).clamp(0.0, 1.0) };
    bar(pen, 1.0, opacity(colours::BLACK, alpha));
    let changed = value != adjusted;
    let (value_colour, bar_alpha) = match (changed, value < adjusted) {
        (false, _) => (colours::WHITE, 1.0),
        (true, true) => (colours::RED1, 1.0),
        (true, false) => (colours::LIME1, 0.5),
    };
    bar(pen, grow(fraction(value)), opacity(accent, alpha * bar_alpha));
    if changed {
        let colour = if value < adjusted { colours::RED1 } else { colours::LIME1 };
        bar(pen, grow(fraction(adjusted)), opacity(colour, alpha));
    }
    let content2 = opacity(colours.content2(), alpha);
    pen.text(row.compose(&Affine::rect(x, 4.0, 1.0, 1.0)), SEMIBOLD, label, style(14.0), content2, true, None);
    let text = content.map_or_else(|| format_value(adjusted), str::to_string);
    pen.text(row.compose(&Affine::rect(x, 18.0, 1.0, 1.0)), REGULAR, &text, style(16.0), opacity(value_colour, alpha), true, None);
}

/// .NET `ToString("0.##")`.
fn format_value(v: f32) -> String {
    let s = format!("{:.2}", (f64::from(v) * 100.0).round() / 100.0);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The texts the title wedge draws.
pub fn texts(spec: &SelectSpec) -> Vec<(FontUsage, String)> {
    let mut out = vec![
        (SEMIBOLD, "-0123456789:() mostly".to_string()),
        (REGULAR, " mapped by 0123456789.".to_string()),
        (AWESOME_REGULAR, HEART.to_string()),
    ];
    for d in &spec.details {
        out.push((BOLD, d.status_text.clone()));
        out.push((TITLE, d.title.clone()));
        out.extend([&d.artist, &d.difficulty, &d.mapper, &d.length, &d.bpm].into_iter().map(|s| (SEMIBOLD, s.clone())));
        out.extend(d.counts.iter().map(|c| (SEMIBOLD, c.0.clone())));
        out.extend(d.attributes.iter().map(|a| (SEMIBOLD, a.0.clone())));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_format_like_dotnet_two_optional_decimals() {
        assert_eq!(format_value(8.0), "8");
        assert_eq!(format_value(7.5), "7.5");
        assert_eq!(format_value(11.5974), "11.6");
    }

    #[test]
    fn marquee_rows_end_on_the_sheared_wedge_edge() {
        // 1920 × 1080: the wedge is 682.67 + 20 wide; the title row (y 52)
        // loses 32 + 10.4, the artist row (y 84, 1 in) 32 + 16.8 + 1.
        let (_, width) = column([1365.3334, 768.0]);
        assert!((marquee_width(width, 52.0, 0.0) - 660.2667).abs() < 1e-3);
        assert!((marquee_width(width, 84.0, 1.0) - 652.8667).abs() < 1e-3);
    }

    #[test]
    fn left_column_is_half_the_screen_past_the_hidden_corner() {
        let (origin, width) = column([1365.3334, 768.0]);
        assert_eq!((origin.tx, origin.ty), (-20.0, 20.0));
        assert!((width - 702.6667).abs() < 1e-3);
    }
}
