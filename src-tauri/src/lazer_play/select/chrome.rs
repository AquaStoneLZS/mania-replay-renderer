//! Lazer source: osu.Game/Screens/Select/FilterControl.cs,
//! osu.Game/Screens/Footer/ScreenFooter.cs and osu.Game/Overlays/Toolbar/Toolbar.cs.

use serde::{Deserialize, Serialize};

use super::{
    FOOTER_HEIGHT, TOOLBAR_HEIGHT, carousel::Geometry,
    colours::{self, BLUE_SCHEME, BLACK, WHITE, Colour, hex, opacity},
    details::{draw_dropdown, draw_toggle, truncate},
    spec::SelectSpec,
    wedges::{Pen, SHEAR, pop_in, sheared},
};
use crate::{
    framework::{easing::{Easing, value_at}, text::TextStyle},
    gpu::{SpriteBlend, quad::{Affine, Container, EdgeEffect, EdgeEffectKind, Quad}},
    lazer_play::{
        assets::FontUsage,
        hud::HudViewport,
        replay_overlay::{ModIconSpec, ReplaySpec, glyph_extent, icon_quad, unscaled_icon_width},
        stage::Canvas,
    },
};

mod logo;
pub use logo::{Logo, SPECTRUM_BINS, SPECTRUM_TICK, SpectrumFrame};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chrome {
    pub filter: Filter,
    pub footer: Footer,
    pub toolbar: Toolbar,
    pub logo: Logo,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub search: String,
    pub matches: String,
    pub show_converts: String,
    pub converts_enabled: bool,
    pub stars: String,
    pub minimum: f64,
    pub maximum: f64,
    pub sort: [String; 2],
    pub group: [String; 2],
    pub collection: [String; 2],
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Footer {
    pub back: String,
    pub labels: [String; 3],
    pub multiplier: f64,
    pub multiplier_text: String,
    pub mods: Vec<ModIconSpec>,
    pub mod_background: Option<usize>,
    pub mod_extender: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Toolbar {
    pub left: [Option<usize>; 2],
    pub rulesets: [Option<usize>; 4],
    pub right: [Option<usize>; 9],
    pub clock_mode: String,
    pub clock_start: u32,
    pub clock_24h: bool,
    pub runtime: String,
    #[serde(alias = "guest")]
    pub username: String,
    pub avatar: Option<usize>,
    pub volume: f32,
}

const CORE: FontUsage = FontUsage::torus("Regular");
const SEMIBOLD: FontUsage = FontUsage::torus("SemiBold");
const MEDIUM: FontUsage = FontUsage::torus("Medium");
const BOLD: FontUsage = FontUsage::torus("Bold");
const ALTERNATE: FontUsage = FontUsage { family: "Torus-Alternate", weight: "Regular" };
const AWESOME: FontUsage = FontUsage { family: "FontAwesome", weight: "Solid" };
const NORMAL: SpriteBlend = SpriteBlend::Normal;

/// OsuGame.SCREEN_EDGE_MARGIN.
const SCREEN_EDGE: f32 = 12.0;
pub const SEARCH: char = '\u{f002}';
const BACK: char = '\u{f053}';
const MOD: char = '\u{f362}';
const RANDOM: char = '\u{f074}';
const OPTIONS: char = '\u{f013}';
/// `ScreenFooter`'s logo facade, from the bottom-right corner.
pub const LOGO_FACADE: [f32; 2] = [76.0, 36.0];

impl Chrome {
    /// Song select's chrome; once it is suspended (`exit`), the footer,
    /// logo and toolbar are left to the loader when `globals` is false.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self, pen: &mut Pen<'_, '_>, spec: &SelectSpec, viewport: HudViewport, geometry: Geometry, t: f64, exit: Option<f64>,
        globals: bool,
    ) {
        self.filter.draw(pen, viewport, geometry, t, exit);
        if exit.is_some() && !globals {
            return;
        }
        self.footer.draw(pen, viewport, t, exit);
        self.logo.draw(pen, spec, viewport, footer_offset(t), t);
        self.toolbar.draw(pen, viewport, spec.guest_avatar, t);
    }

    /// The footer after song select's suspension, `elapsed` ms in.
    pub(super) fn draw_footer_exit(&self, pen: &mut Pen<'_, '_>, viewport: HudViewport, t: f64, elapsed: f64) {
        self.footer.draw(pen, viewport, t, Some(elapsed));
    }

    pub(super) fn draw_toolbar(&self, pen: &mut Pen<'_, '_>, spec: &SelectSpec, viewport: HudViewport, t: f64) {
        self.toolbar.draw(pen, viewport, spec.guest_avatar, t);
    }

    pub(super) fn texts(&self) -> Vec<(FontUsage, String)> {
        let f = &self.filter;
        let mut out = vec![
            (SEMIBOLD, f.search.clone()),
            (SEMIBOLD, f.matches.clone()),
            (SEMIBOLD, f.stars.clone()),
            (SEMIBOLD, "0123456789.∞".into()),
            (SEMIBOLD, format!("{}0123456789:", self.toolbar.runtime)),
            (ALTERNATE, f.show_converts.clone()),
            (ALTERNATE, self.footer.back.clone()),
            (MEDIUM, format!("{}…0123456789:AM Pm", self.toolbar.username)),
            (BOLD, format!("{}0123456789×", self.footer.multiplier_text)),
            (AWESOME, format!("{SEARCH}{BACK}{MOD}{RANDOM}{OPTIONS}\u{f078}")),
        ];
        for [label, value] in [&f.sort, &f.group, &f.collection] {
            out.push((SEMIBOLD, label.clone()));
            out.push((CORE, value.clone()));
        }
        out.extend(self.footer.labels.iter().map(|s| (ALTERNATE, s.clone())));
        out.extend(self.footer.mods.iter().map(|m| (BOLD, m.extended.clone())));
        out
    }
}

fn place(at: Affine, x: f32, y: f32) -> Affine {
    at.compose(&Affine::rect(x, y, 1.0, 1.0))
}

fn style(size: f32) -> TextStyle<'static> {
    TextStyle { size, ..Default::default() }
}

fn easing(t: f64, duration: f64, kind: Easing) -> f32 {
    value_at(t.clamp(0.0, duration), 0.0, 1.0, 0.0, duration, kind) as f32
}

fn rounded(at: Affine, w: f32, h: f32, radius: f32) -> Container {
    let mut container = Container::new([0.0, 0.0, w, h], at);
    container.corner_radius = radius;
    container
}

fn fill(pen: &mut Pen<'_, '_>, mask: &Container, colour: Colour) {
    pen.canvas.masked_rect(mask, mask.rect, colour, NORMAL);
}

pub(super) fn icon(pen: &mut Pen<'_, '_>, at: Affine, symbol: char, size: f32, colour: Colour) {
    let to_screen = at.compose(&Affine::rect(0.0, 0.0, size, size));
    if let Some(q) = pen.assets.awesome_solid.as_ref().and_then(|f| icon_quad(f, symbol, to_screen)) {
        pen.canvas.push(q.colour(colour));
    }
}

fn centred_text(pen: &mut Pen<'_, '_>, at: Affine, font: FontUsage, text: &str, style: TextStyle, colour: Colour, full_height: bool) {
    let layout = pen.assets.layout_text(font, text, style);
    let [top, bottom] = if full_height { [0.0, layout.bounds[1]] } else { glyph_extent(&layout).unwrap_or([0.0; 2]) };
    pen.text(place(at, -layout.bounds[0] / 2.0, -(bottom + top) / 2.0), font, text, style, colour, true, None);
}

/// Lazer source: osu.Game/Screens/Select/FilterControl.cs and
/// osu.Game/Graphics/UserInterface/ShearedFilterTextBox.cs.
const FILTER_SEARCH_HEIGHT: f32 = 42.0 + 12.0;
const FILTER_PAD: f32 = 5.0;
const FILTER_OVERHANG: f32 = 40.0;

impl Filter {
    fn draw(&self, pen: &mut Pen<'_, '_>, viewport: HudViewport, geometry: Geometry, t: f64, exit: Option<f64>) {
        let (slide, alpha) = exit.map_or_else(|| {
            let (x, a) = pop_in(0.0, t);
            (-x, a)
        }, |elapsed| super::wedges::pop_out(elapsed, 150.0));
        if alpha <= 0.0 {
            return;
        }
        let [screen_width, _] = viewport.size;
        let top = place(viewport.to_screen, geometry.x + slide, TOOLBAR_HEIGHT - 10.0);
        let width = screen_width - geometry.x + FILTER_OVERHANG;
        let (white, assets) = (pen.white, pen.assets);
        pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            // FilterControl's WedgeBackground faces left.
            let mirrored = sheared(top).compose(&Affine::rect(width, 0.0, -1.0, 1.0));
            let mask = rounded(mirrored, width, 141.0, 10.0);
            pen.wedge_background(&mask, BLUE_SCHEME);

            let content_width = width - FILTER_OVERHANG - 2.0;
            let content = place(top, 2.0, 15.0);
            self.draw_search(&mut pen, content, content_width);
            let slider_y = FILTER_SEARCH_HEIGHT + FILTER_PAD;
            let converts_width = pen.measure(ALTERNATE, &self.show_converts, style(17.0))[0] + 30.0;
            self.draw_stars(&mut pen, place(content, -SHEAR * slider_y, slider_y), content_width - converts_width);
            draw_toggle(&mut pen, place(content, content_width - converts_width - SHEAR * (slider_y - 15.0), slider_y),
                converts_width, &self.show_converts, self.converts_enabled);

            let dropdowns_y = slider_y + 30.0 + FILTER_PAD;
            let dropdowns = place(content, -SHEAR * dropdowns_y, dropdowns_y);
            let capped = ((content_width - 10.0) / 3.0).min(180.0);
            draw_dropdown(&mut pen, dropdowns, capped, &self.sort[0], &self.sort[1]);
            draw_dropdown(&mut pen, place(dropdowns, capped + 5.0, 0.0), capped, &self.group[0], &self.group[1]);
            draw_dropdown(&mut pen, place(dropdowns, capped * 2.0 + 10.0, 0.0),
                content_width - capped * 2.0 - 10.0, &self.collection[0], &self.collection[1]);
        });
    }

    fn draw_search(&self, pen: &mut Pen<'_, '_>, top: Affine, width: f32) {
        let outer = rounded(sheared(top), width, FILTER_SEARCH_HEIGHT, 7.0);
        let inner = rounded(sheared(top), width - 50.0, FILTER_SEARCH_HEIGHT, 7.0);
        fill(pen, &outer, BLUE_SCHEME.background3());
        fill(pen, &inner, BLUE_SCHEME.background4());
        pen.text(place(top, 9.0, 10.0), SEMIBOLD, &self.search, style(20.0), opacity(WHITE, 0.5), true, Some(&inner));
        pen.text(place(top, 8.0, 34.0), SEMIBOLD, &self.matches, style(12.0), hex(0xffcc22), true, Some(&inner));
        icon(pen, place(top, width - 25.0 - 8.0 - SHEAR * FILTER_SEARCH_HEIGHT / 2.0, (FILTER_SEARCH_HEIGHT - 16.0) / 2.0), SEARCH, 16.0, WHITE);
    }

    /// Lazer source: osu.Game/Graphics/UserInterface/ShearedRangeSlider.cs,
    /// ShearedNub.cs and Screens/Select/FilterControl.DifficultyRangeSlider.cs.
    fn draw_stars(&self, pen: &mut Pen<'_, '_>, top: Affine, width: f32) {
        const HEIGHT: f32 = 30.0;
        const NUB: f32 = HEIGHT * 1.16;
        let label = pen.measure(SEMIBOLD, &self.stars, style(16.0))[0] + 24.0;
        let label_mask = rounded(sheared(top), label, HEIGHT, 5.0);
        let slider = place(top, label - 10.0, 0.0);
        let width = width - label + 10.0;
        if width < NUB {
            return;
        }
        fill(pen, &label_mask, BLUE_SCHEME.background3());
        centred_text(pen, place(top, label / 2.0 - SHEAR * HEIGHT / 2.0, HEIGHT / 2.0),
            SEMIBOLD, &self.stars, style(16.0), WHITE, true);
        let mask = rounded(sheared(slider), width, HEIGHT, 5.0);
        let spectrum = &colours::STAR_SPECTRUM[1..];
        for (index, pair) in spectrum.windows(2).enumerate() {
            let [(start, c0), (end, c1)] = [pair[0], pair[1]];
            let start = if index == 0 { 0.0 } else { start };
            let quad = Quad::new(pen.white, mask.to_screen.compose(&Affine::rect(start * width / 10.0, 0.0, (end - start) * width / 10.0, HEIGHT)));
            pen.canvas.push(Quad { colours: [hex(c0), hex(c0), hex(c1), hex(c1)], ..quad }.masked(mask.mask()));
        }
        let nub_at = |star: f64| (star / 10.1).clamp(0.0, 1.0) as f32 * (width - NUB);
        let (low, high) = (nub_at(self.minimum), nub_at(self.maximum));
        pen.canvas.masked_rect(&mask, [0.0, 0.0, low + NUB / 2.0, HEIGHT], opacity([0.05, 0.05, 0.05, 1.0], 0.7), NORMAL);
        pen.canvas.masked_rect(&mask, [low + NUB / 2.0, 0.0, high - low, HEIGHT], opacity([0.4, 0.4, 0.4, 1.0], 0.2), NORMAL);
        let mut selection = rounded(place(mask.to_screen, low, 0.0), high - low + NUB, HEIGHT, 5.0);
        selection.border_thickness = 2.0;
        selection.border_colour = BLUE_SCHEME.highlight1();
        pen.canvas.masked_rect_always(&selection, selection.rect);
        for (lower, star, x) in [(true, self.minimum, low), (false, self.maximum, high)] {
            let colour = if star >= 8.0 { hex(0x444444) } else { colours::for_star_difficulty(star.max(0.1)) };
            let handle = rounded(place(mask.to_screen, x, 0.0), NUB, HEIGHT, 5.0);
            fill(pen, &handle, colour);
            let text = if !lower && star >= 10.1 { "∞".to_string() } else { format!("{star:.1}") };
            let centre = place(slider, x + NUB / 2.0 - 3.0 - SHEAR * HEIGHT / 2.0, HEIGHT / 2.0);
            centred_text(pen, centre, SEMIBOLD, &text, style(16.0),
                if !lower && star >= 10.1 { WHITE } else { colours::for_star_difficulty_text(star) }, false);
        }
    }
}

/// Lazer source: osu.Game/Screens/Footer/ScreenFooter.cs and ScreenFooterButton.cs.
const FOOTER_ENTRANCE: f64 = 500.0;
const BUTTON_STAGGER: f64 = 30.0;
const BUTTON_DURATION: f64 = 240.0;
const BUTTON_WIDTH: f32 = 116.0;
const BUTTON_HEIGHT: f32 = 75.0;
const BACK_WIDTH: f32 = 240.0;
const FOOTER_PAD: f32 = 60.0;

fn footer_offset(t: f64) -> f32 {
    BUTTON_HEIGHT * (1.0 - easing(t, FOOTER_ENTRANCE, Easing::OutQuint))
}

fn button_entrance(t: f64, index: usize) -> (f32, f32) {
    let progress = easing(t - index as f64 * BUTTON_STAGGER, BUTTON_DURATION, Easing::OutCubic);
    (100.0 * (1.0 - progress), progress)
}

/// `SetButtons` with no buttons: each old one `DisappearToBottom`s after
/// `(count − index) × 30` ms, down 100 and out over 240 (InOutCubic).
fn button_exit(exit: Option<f64>, index: usize, count: usize) -> (f32, f32) {
    exit.map_or((0.0, 1.0), |elapsed| {
        let progress = easing(elapsed - (count - index) as f64 * BUTTON_STAGGER, BUTTON_DURATION, Easing::InOutCubic);
        (100.0 * progress, 1.0 - progress)
    })
}

impl Footer {
    fn draw(&self, pen: &mut Pen<'_, '_>, viewport: HudViewport, t: f64, exit: Option<f64>) {
        let [width, height] = viewport.size;
        let drift = footer_offset(t) + exit.map_or(0.0, |elapsed| BUTTON_HEIGHT * easing(elapsed, FOOTER_ENTRANCE, Easing::OutQuint));
        let top = place(viewport.to_screen, 0.0, height + drift);
        pen.canvas.rect(top, [0.0, -FOOTER_HEIGHT, width, FOOTER_HEIGHT], BLUE_SCHEME.background5(), NORMAL);

        let (back_y, back_alpha) = button_entrance(t, 0);
        let (white, assets) = (pen.white, pen.assets);
        pen.canvas.tinted([1.0, 1.0, 1.0, back_alpha], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            self.draw_back(&mut pen, place(top, SCREEN_EDGE, -SCREEN_EDGE - FOOTER_HEIGHT + back_y));
        });
        let flow_alpha = easing(t, FOOTER_ENTRANCE / 4.0, Easing::OutQuint);
        let accent = [colours::LIME1, hex(0x66ccff), hex(0x8c66ff)];
        for (index, symbol) in [MOD, RANDOM, OPTIONS].into_iter().enumerate() {
            let (shift, alpha) = button_entrance(t, index);
            let (drop, kept) = button_exit(exit, index, 3);
            let x = SCREEN_EDGE + BACK_WIDTH + FOOTER_PAD + index as f32 * (BUTTON_WIDTH + 7.0);
            let at = place(top, x, 10.0 - BUTTON_HEIGHT + drop);
            pen.canvas.tinted([1.0, 1.0, 1.0, alpha * flow_alpha * kept], |canvas| {
                let mut pen = Pen { canvas, assets, white };
                self.draw_button(&mut pen, place(at, 0.0, shift), index, symbol, accent[index]);
            });
            if index == 0 && !self.mods.is_empty() {
                self.draw_mod_bar(pen, place(at, 0.0, -35.0), flow_alpha * kept * easing(t, BUTTON_DURATION, Easing::OutQuint));
            }
        }
    }

    fn draw_back(&self, pen: &mut Pen<'_, '_>, top: Affine) {
        // Lazer source: osu.Game/Screens/Footer/ScreenBackButton.cs.
        let outer = rounded(sheared(place(top, SHEAR * FOOTER_HEIGHT / 2.0, 0.0)), BACK_WIDTH, FOOTER_HEIGHT, 7.0);
        let dark = hex(0xde31ae);
        let edge = Quad::new(pen.white, outer.to_screen.compose(&Affine::rect(0.0, 0.0, BACK_WIDTH, FOOTER_HEIGHT)))
            .gradient_vertical(dark, hex(0xff86dd)).masked(outer.mask());
        pen.canvas.push(edge);
        let inner = rounded(place(outer.to_screen, 2.0, 2.0), BACK_WIDTH - 4.0, FOOTER_HEIGHT - 4.0, 5.0);
        fill(pen, &inner, dark);
        let tw = pen.measure(ALTERNATE, &self.back, style(17.0))[0];
        let left = (BACK_WIDTH - 17.0 - 20.0 - tw) / 2.0 - 10.0;
        icon(pen, place(top, left, (FOOTER_HEIGHT - 17.0) / 2.0), BACK, 17.0, WHITE);
        centred_text(pen, place(top, left + 37.0 + tw / 2.0, FOOTER_HEIGHT / 2.0), ALTERNATE, &self.back, style(17.0), WHITE, false);
    }

    fn draw_button(&self, pen: &mut Pen<'_, '_>, top: Affine, index: usize, symbol: char, accent: Colour) {
        let frame = rounded(sheared(top), BUTTON_WIDTH, BUTTON_HEIGHT, 10.0);
        footer_shadow(pen, &frame);
        fill(pen, &frame, BLUE_SCHEME.background3());
        let glow = Quad::new(pen.white, frame.to_screen.compose(&Affine::rect(0.0, 0.0, BUTTON_WIDTH, BUTTON_HEIGHT)))
            .gradient_vertical(opacity(accent, 0.0), opacity(accent, 0.2)).masked(frame.mask());
        pen.canvas.push(glow);
        let centre = BUTTON_WIDTH / 2.0 - SHEAR * BUTTON_HEIGHT / 2.0;
        icon(pen, place(top, centre - 8.0, 10.0), symbol, 16.0, accent);
        centred_text(pen, place(top, centre, 43.0), ALTERNATE, &self.labels[index], style(16.0), WHITE, true);
        let bar = rounded(place(top, (BUTTON_WIDTH - 100.0) / 2.0 - SHEAR * 65.0, 62.5), 100.0, 5.0, 3.0);
        fill(pen, &bar, accent);
    }

    fn draw_mod_bar(&self, pen: &mut Pen<'_, '_>, top: Affine, alpha: f32) {
        let (assets, white) = (pen.assets, pen.white);
        pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            let frame = rounded(sheared(top), BUTTON_WIDTH, 30.0, 10.0);
            footer_shadow(&mut pen, &frame);
            fill(&mut pen, &frame, BLUE_SCHEME.background4());
            let left_width = BUTTON_WIDTH * 0.65;
            let left = rounded(frame.to_screen, left_width, 30.0, 10.0);
            fill(&mut pen, &left, BLUE_SCHEME.background3());
            let multiplier_colour = if self.multiplier > 1.0 { colours::RED1 } else if self.multiplier < 1.0 { colours::LIME1 } else { WHITE };
            let centre = place(top, (BUTTON_WIDTH + left_width) / 2.0 - SHEAR * 15.0, 15.0);
            centred_text(&mut pen, centre, BOLD, &self.multiplier_text, style(14.0), multiplier_colour, false);
            // ModDisplay: 0.6 icon scale, container scale 0.5 and -25
            // contracted spacing before the footer's own scale.
            let spacing = -25.0 * 0.5;
            let occupied = self.mods.iter().map(|m| unscaled_icon_width(m) * 0.3).sum::<f32>() + spacing * (self.mods.len() - 1) as f32;
            if occupied > left_width {
                let count = format!("{}×", self.mods.len());
                let at = place(top, left_width / 2.0 - SHEAR * 15.0, 15.0);
                centred_text(&mut pen, at, BOLD, &count, style(14.0), WHITE, false);
            } else {
                let replay = ReplaySpec { mod_background: self.mod_background, mod_extender: self.mod_extender, ..Default::default() };
                let mut x = (left_width - occupied) / 2.0 - SHEAR * 15.0;
                for m in &self.mods {
                    let transform = top.compose(&Affine::rect(x, 3.0, 0.3, 0.3));
                    let mut quads = Vec::new();
                    replay.draw_icon(&mut Canvas::new(&mut quads, white), assets, transform, m);
                    for q in quads {
                        pen.canvas.push(q.masked(left.mask()));
                    }
                    x += unscaled_icon_width(m) * 0.3 + spacing;
                }
            }
        });
    }
}

fn footer_shadow(pen: &mut Pen<'_, '_>, mask: &Container) {
    pen.canvas.edge(mask, &EdgeEffect {
        kind: EdgeEffectKind::Shadow, colour: opacity(BLACK, 0.25), radius: 4.0,
        roundness: 0.0, offset: [0.0, 2.0], hollow: false,
    }, 1.0);
}

/// Lazer source: osu.Game/Overlays/Toolbar/ToolbarButton.cs,
/// ToolbarSettingsButton.cs, ToolbarMusicButton.cs and ToolbarUserButton.cs.
const TOOL_ICON: f32 = 20.0;
const TOOL_PAD: f32 = 3.0;
const SETTINGS_W: f32 = TOOLBAR_HEIGHT * 1.4;
const MUSIC_W: f32 = TOOL_ICON + 3.0 + 10.0 + TOOLBAR_HEIGHT / 2.0 + TOOL_PAD * 2.0;
const AVATAR: f32 = 32.0;
const TOOL_BG: Colour = [0.1, 0.1, 0.1, 1.0];

impl Toolbar {
    fn draw(&self, pen: &mut Pen<'_, '_>, viewport: HudViewport, guest_avatar: Option<usize>, t: f64) {
        // Toolbar already exists when song select arrives. Top-area hover
        // gradients and active overlay accents have zero alpha offline.
        let [width, _] = viewport.size;
        let ui = viewport.to_screen;
        let now = self.clock_start + (t.max(0.0) / 1000.0) as u32;
        let clock_text = clock_text(now, self.clock_24h);
        let clock_font = TextStyle { spacing: -1.5, fixed_width: Some(&[':', ' ']), ..style(16.0) };
        let analog = matches!(self.clock_mode.as_str(), "Analog" | "Full");
        let digital = self.clock_mode != "Analog";
        let show_runtime = matches!(self.clock_mode.as_str(), "Full" | "DigitalWithRuntime");
        let runtime = runtime_text(&self.runtime, t);
        let digital_width = if digital { pen.measure(MEDIUM, &clock_text, clock_font)[0] } else { 0.0 };
        let runtime_width = if show_runtime { pen.measure(SEMIBOLD, &runtime, style(10.0))[0] } else { 0.0 };
        let clock_width = 2.0 * (10.0 + TOOL_PAD) + if analog { 22.0 } else { 0.0 }
            + if analog && digital { 5.0 } else { 0.0 } + digital_width.max(runtime_width);
        let rulesets_x = SETTINGS_W + TOOLBAR_HEIGHT;
        let rulesets_end = rulesets_x + TOOLBAR_HEIGHT * self.rulesets.len() as f32;
        let user_fixed_width = TOOLBAR_HEIGHT + AVATAR + 5.0 + 2.0 * TOOL_PAD;
        let right_fixed_width = TOOLBAR_HEIGHT * 8.0 + MUSIC_W + user_fixed_width + clock_width;
        let max_text_width = (width - right_fixed_width - rulesets_end - 8.0).max(0.0);
        let name_style = style(16.0);
        let username = truncate(pen, MEDIUM, &self.username, name_style, max_text_width);
        let name_width = pen.measure(MEDIUM, &username, name_style)[0];
        let user_width = user_fixed_width + name_width;
        pen.canvas.rect(ui, [0.0, 0.0, width, TOOLBAR_HEIGHT], TOOL_BG, NORMAL);
        pen.icon(self.left[0], place(ui, (SETTINGS_W - TOOL_ICON) / 2.0, 10.0), TOOL_ICON, WHITE);
        pen.icon(self.left[1], place(ui, SETTINGS_W + 10.0, 10.0), TOOL_ICON, WHITE);
        let rulesets = self.rulesets.iter().enumerate();
        for (i, &texture) in rulesets {
            let x = rulesets_x + i as f32 * TOOLBAR_HEIGHT;
            pen.icon(texture, place(ui, x + 10.0, 9.0), TOOL_ICON,
                if i == 3 { hex(0x00ffaa) } else { WHITE });
            if i == 3 {
                let underline = rounded(place(ui, x + 11.0, TOOLBAR_HEIGHT - 4.0), 18.0, 3.0, 1.5);
                fill(pen, &underline, WHITE);
            }
        }
        let mut x = width - right_fixed_width - name_width;
        pen.canvas.horizontal(ui, [x - 50.0, 0.0, 50.0, TOOLBAR_HEIGHT], opacity(TOOL_BG, 0.0), TOOL_BG, NORMAL);
        for &texture in &self.right[..7] {
            pen.icon(texture, place(ui, x + 10.0, 10.0), TOOL_ICON, WHITE);
            x += TOOLBAR_HEIGHT;
        }
        let music_x = x + TOOL_PAD + TOOLBAR_HEIGHT / 4.0;
        pen.icon(self.right[7], place(ui, music_x, 10.0), TOOL_ICON, WHITE);
        let volume = rounded(place(ui, music_x + TOOL_ICON + 7.5, 10.0), 3.0, TOOL_ICON, 1.5);
        fill(pen, &volume, opacity(WHITE, 0.25));
        let level = self.volume.clamp(0.0, 1.0) * TOOL_ICON;
        pen.canvas.masked_rect(&volume, [0.0, TOOL_ICON - level, 3.0, level], WHITE, NORMAL);
        x += MUSIC_W;

        let name = x + TOOL_PAD + TOOLBAR_HEIGHT / 2.0;
        pen.text(place(ui, name, 12.0), MEDIUM, &username, name_style, WHITE, true, None);
        let avatar = rounded(place(ui, name + name_width + 5.0, 4.0), AVATAR, AVATAR, 4.0);
        if let Some(tex) = self.avatar.and_then(|i| pen.assets.get(i)).or_else(|| guest_avatar.and_then(|i| pen.assets.get(i))) {
            pen.canvas.push(Quad::new(tex.slot, avatar.to_screen.compose(&Affine::rect(0.0, 0.0, AVATAR, AVATAR))).masked(avatar.mask()));
        }
        x += user_width;
        let mut clock_x = x + TOOL_PAD + 10.0;
        if analog {
            analog_clock(pen, place(ui, clock_x + 11.0, 20.0), now, t % 1000.0);
            clock_x += 27.0;
        }
        if digital {
            pen.text(place(ui, clock_x, if show_runtime { 7.0 } else { 12.0 }), MEDIUM, &clock_text, clock_font, WHITE, true, None);
        }
        if show_runtime {
            pen.text(place(ui, clock_x, 21.0), SEMIBOLD, &runtime, style(10.0), hex(0xff99cc), true, None);
        }
        x += clock_width;
        pen.icon(self.right[8], place(ui, x + 10.0, 10.0), TOOL_ICON, WHITE);
    }
}

fn runtime_text(label: &str, elapsed_ms: f64) -> String {
    let seconds = (elapsed_ms.max(0.0) / 1000.0) as u32;
    format!("{label} {:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

fn clock_text(seconds: u32, prefer_24h: bool) -> String {
    let hours = seconds / 3600 % 24;
    let minutes = seconds / 60 % 60;
    if prefer_24h {
        format!("{hours:02}:{minutes:02}")
    } else {
        let hour = (hours + 11) % 12 + 1;
        format!("{hour}:{minutes:02} {}", if hours < 12 { "AM" } else { "PM" })
    }
}

/// Lazer source: osu.Game/Overlays/Toolbar/AnalogClockDisplay.cs.
fn analog_clock(pen: &mut Pen<'_, '_>, centre: Affine, seconds: u32, tick_elapsed: f64) {
    let mut face = rounded(place(centre, -11.0, -11.0), 22.0, 22.0, 11.0);
    face.border_thickness = 2.0;
    face.border_colour = WHITE;
    pen.canvas.masked_rect_always(&face, face.rect);
    let duration = 320.0;
    let blend = if seconds == 0 { 1.0 } else { easing(tick_elapsed, duration, Easing::OutElastic) };
    let now = seconds as f32 - (1.0 - blend);
    for (period, length, thickness, origin, colour) in [
        (43200.0, 0.34, 2.4, 1.2, WHITE),
        (3600.0, 0.48, 2.4, 1.2, WHITE),
        (60.0, 0.66, 2.4 * 0.7, 2.4 * 0.7 * 2.0, hex(0xff99cc)),
    ] {
        let angle = std::f32::consts::TAU * (now / period - 0.25);
        let (sin, cos) = angle.sin_cos();
        let transform = centre.compose(&Affine { a: cos, b: sin, c: -sin, d: cos, tx: 0.0, ty: 0.0 });
        let mut hand = rounded(place(transform, -origin, -thickness / 2.0), length * 22.0, thickness, thickness / 2.0);
        if thickness == 2.4 {
            hand.border_thickness = 0.7;
            hand.border_colour = hex(0x222222);
        }
        fill(pen, &hand, colour);
    }
    for (r, colour) in [(1.2, WHITE), (1.2 * 0.7, hex(0xff99cc))] {
        let mask = rounded(place(centre, -r, -r), r * 2.0, r * 2.0, r);
        fill(pen, &mask, colour);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footer_uses_source_durations_and_stagger() {
        assert_eq!(footer_offset(0.0), 75.0);
        assert_eq!(footer_offset(500.0), 0.0);
        assert_eq!(button_entrance(60.0, 2), (100.0, 0.0));
        assert_eq!(button_entrance(300.0, 2), (0.0, 1.0));
    }

    #[test]
    fn filter_fits_its_source_height_with_hidden_top_corner() {
        let full = 15.0 + FILTER_SEARCH_HEIGHT + FILTER_PAD + 30.0 + FILTER_PAD + 30.0 + 2.0;
        assert_eq!(full - 10.0, super::super::FILTER_HEIGHT_FROM_SCREEN_TOP);
    }

    #[test]
    fn toolbar_runtime_counts_total_hours_and_whole_seconds() {
        for (ms, expected) in [
            (-1_000.0, "00:00:00"),
            (59_999.0, "00:00:59"),
            (60_000.0, "00:01:00"),
            (278_000.0, "00:04:38"),
            (3_599_000.0, "00:59:59"),
            (3_600_000.0, "01:00:00"),
            (90_062_000.0, "25:01:02"),
        ] {
            assert_eq!(runtime_text("Runtime", ms), format!("Runtime {expected}"));
        }
    }

    #[test]
    fn toolbar_uses_the_configured_clock_format() {
        assert_eq!(TOOLBAR_HEIGHT, 40.0);
        assert_eq!(SETTINGS_W, 56.0);
        assert_eq!(clock_text(13 * 3600 + 7 * 60, true), "13:07");
        assert_eq!(clock_text(13 * 3600 + 7 * 60, false), "1:07 PM");
    }
}
