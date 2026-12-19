//! The loader's side content: the player settings groups on the right and
//! the disclaimers on the left.
//!
//! Lazer source: osu.Game/Screens/Play/PlayerLoader.cs (layout and
//! transitions), PlayerLoaderDisclaimer.cs, osu.Game/Screens/Play/PlayerSettings/
//! {PlayerSettingsGroup,VisualSettings,AudioSettings,InputSettings,PlayerSliderBar,
//! PlayerCheckbox,BeatmapOffsetControl}.cs, osu.Game/Overlays/{SettingsToolboxGroup,
//! RevertToDefaultButton,SettingsPanel}.cs, osu.Game/Overlays/Settings/{SettingsItem,
//! SettingsSlider,SettingsCheckbox}.cs, osu.Game/Graphics/UserInterface/{RoundedSliderBar,
//! Nub,OsuCheckbox}.cs and osu.Game/Graphics/OsuColour.cs.
//!
//! The cursor rests at the screen centre: nothing here is hovered, so the
//! groups stay at their resting fade and no nub glows.

use serde::{Deserialize, Serialize};

use super::{CONTENT_OUT, LoaderSpec, SIDE_DELAY, place, progress, rounded, style};
use crate::{
    framework::easing::Easing,
    gpu::{SpriteBlend, quad::Affine},
    lazer_play::{
        assets::FontUsage,
        select::{chrome, colours::{self, Provider, WHITE, hex, opacity}, wedges::Pen},
    },
};

/// One `PlayerLoaderDisclaimer` (none here is `IsImportant`: the score
/// processing notice needs the API).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Disclaimer {
    pub title: String,
    pub content: String,
    /// The epilepsy warning shows only with storyboards on; hidden, it
    /// still delays the push.
    pub visible: bool,
}

/// One `PlayerSettingsGroup`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Group {
    pub title: String,
    pub items: Vec<Setting>,
}

/// A `PlayerSliderBar` (value normalised to its range) or `PlayerCheckbox`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub label: String,
    pub slider: bool,
    pub value: f32,
    /// Not at its default: the revert button shows.
    pub changed: bool,
}

/// `OverlayColourScheme.Purple`, cached by the loader.
const PURPLE: Provider = Provider { hue: 255.0 };
const YELLOW: colours::Colour = hex(0xffcc22);
/// `SettingsToolboxGroup.CONTAINER_WIDTH` and the loader's padding.
const GROUP_WIDTH: f32 = 270.0;
const PADDING: f32 = 25.0;
pub(super) const SIDE_WIDTH: f32 = GROUP_WIDTH + PADDING * 2.0;
const HEADER_HEIGHT: f32 = 30.0;
/// `SettingsPanel.CONTENT_MARGINS`.
const CONTENT_MARGINS: f32 = 20.0;
/// `Nub.HEIGHT` and `DEFAULT_EXPANDED_SIZE`.
const NUB_HEIGHT: f32 = 15.0;
const NUB_WIDTH: f32 = 50.0;
const BOLD: FontUsage = FontUsage::torus("Bold");
const REGULAR: FontUsage = FontUsage::torus("Regular");

pub(super) fn texts(spec: &LoaderSpec) -> Vec<(FontUsage, String)> {
    let mut out = Vec::new();
    for group in &spec.groups {
        out.push((BOLD, group.title.to_uppercase()));
        out.extend(group.items.iter().map(|item| (REGULAR, item.label.clone())));
    }
    for disclaimer in &spec.disclaimers {
        out.push((BOLD, disclaimer.title.clone()));
        out.push((REGULAR, disclaimer.content.clone()));
    }
    out
}

/// `TextFlowContainer`'s word wrap: words fill each line up to `width`;
/// newlines start paragraphs.
fn wrap(pen: &Pen<'_, '_>, font: FontUsage, text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && pen.measure(font, &candidate, style(size))[0] > width {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = candidate;
            }
        }
        lines.push(line);
    }
    lines
}

/// The side content (right) and disclaimers (left) at `l`; `top` is the
/// screen area's top-left.
pub(super) fn draw(pen: &mut Pen<'_, '_>, spec: &LoaderSpec, top: Affine, width: f32, l: f64, push: f64) {
    // In from their sides 750 ms after entering: alpha over 500 (Out), x
    // over 500 (OutQuint). Out at the push: x over 600 (OutQuint), alpha
    // over 300 (OutQuint for the settings, Out for the disclaimers).
    let slide = |l: f64| {
        let shown = 1.0 - progress(l - SIDE_DELAY, 500.0, Easing::OutQuint);
        if l < push {
            shown
        } else {
            let at = 1.0 - progress(push - SIDE_DELAY, 500.0, Easing::OutQuint);
            at + (1.0 - at) * progress(l - push, CONTENT_OUT * 2.0, Easing::OutQuint)
        }
    };
    let fade = |easing: Easing| {
        let shown = progress(l - SIDE_DELAY, 500.0, Easing::Out);
        if l < push {
            shown
        } else {
            progress(push - SIDE_DELAY, 500.0, Easing::Out) * (1.0 - progress(l - push, CONTENT_OUT, easing))
        }
    };
    let offset = slide(l) * SIDE_WIDTH;
    let (assets, white) = (pen.assets, pen.white);
    let settings_alpha = fade(Easing::OutQuint);
    if settings_alpha > 0.0 {
        pen.canvas.tinted([1.0, 1.0, 1.0, settings_alpha], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            let mut y = PADDING;
            for group in &spec.groups {
                y += draw_group(&mut pen, group, place(top, width - SIDE_WIDTH + offset + PADDING, y), l) + 20.0;
            }
        });
    }
    let disclaimer_alpha = fade(Easing::Out);
    if disclaimer_alpha > 0.0 && spec.disclaimers.iter().any(|d| d.visible) {
        pen.canvas.tinted([1.0, 1.0, 1.0, disclaimer_alpha], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            let mut y = PADDING;
            for disclaimer in spec.disclaimers.iter().filter(|d| d.visible) {
                y += draw_disclaimer(&mut pen, disclaimer, place(top, PADDING - offset, y)) + 20.0;
            }
        });
    }
}

/// One settings group at `at`; returns its height.
fn draw_group(pen: &mut Pen<'_, '_>, group: &Group, at: Affine, l: f64) -> f32 {
    let inner = GROUP_WIDTH - 20.0 - CONTENT_MARGINS * 2.0;
    let heights: Vec<f32> = group.items.iter().map(|item| item_height(pen, item, inner)).collect();
    let content = heights.iter().sum::<f32>() + 15.0 * heights.len().saturating_sub(1) as f32;
    let height = HEADER_HEIGHT + 5.0 + content + 10.0;
    let frame = rounded(at, GROUP_WIDTH, height, 5.0);
    pen.canvas.masked_rect(&frame, frame.rect, opacity(PURPLE.background4(), 0.1), SpriteBlend::Normal);
    pen.text(place(at, 10.0, (HEADER_HEIGHT - 17.0) / 2.0), BOLD, &group.title.to_uppercase(), style(17.0), WHITE, true, None);
    // The expand button fades out 600 ms after loading (not hovered).
    let button = 1.0 - progress(l - 600.0, 500.0, Easing::OutQuint);
    if button > 0.0 {
        let size = 18.0 * 0.75;
        chrome::icon(pen, place(at, GROUP_WIDTH - 15.0 - size / 2.0, HEADER_HEIGHT / 2.0 - size / 2.0), super::BARS, size, opacity(WHITE, button));
    }
    let mut y = HEADER_HEIGHT + 5.0;
    for (item, h) in group.items.iter().zip(heights) {
        draw_item(pen, item, place(at, 10.0, y), inner);
        y += h + 15.0;
    }
    height
}

fn item_height(pen: &Pen<'_, '_>, item: &Setting, inner: f32) -> f32 {
    if item.slider {
        16.0 + 5.0 + NUB_HEIGHT
    } else {
        (wrap(pen, REGULAR, &item.label, 16.0, inner - NUB_WIDTH - 10.0).len() as f32 * 16.0).max(NUB_HEIGHT)
    }
}

/// A `SettingsItem`: the revert button in the left margin, then the label
/// and control (`inner` wide).
fn draw_item(pen: &mut Pen<'_, '_>, item: &Setting, at: Affine, inner: f32) {
    let content = place(at, CONTENT_MARGINS, 0.0);
    let indicator_height = if item.slider {
        pen.text(content, REGULAR, &item.label, style(16.0), WHITE, true, None);
        draw_slider(pen, place(content, 0.0, 21.0), inner, item.value);
        16.0
    } else {
        let lines = wrap(pen, REGULAR, &item.label, 16.0, inner - NUB_WIDTH - 10.0);
        for (i, line) in lines.iter().enumerate() {
            pen.text(place(content, 0.0, i as f32 * 16.0), REGULAR, line, style(16.0), WHITE, true, None);
        }
        let height = item_height(pen, item, inner);
        draw_nub(pen, place(content, inner - NUB_WIDTH, (height - NUB_HEIGHT) / 2.0), item.value > 0.5);
        height
    };
    if item.changed {
        // `RevertToDefaultButton`: a 14 circle (Background3) with an 8 px
        // Undo (Colour0), centred in the margin.
        let circle = rounded(place(at, CONTENT_MARGINS / 2.0 - 7.0, indicator_height / 2.0 - 7.0), 14.0, 14.0, 7.0);
        pen.canvas.masked_rect(&circle, circle.rect, PURPLE.background3(), SpriteBlend::Normal);
        chrome::icon(pen, place(at, CONTENT_MARGINS / 2.0 - 4.0, indicator_height / 2.0 - 4.0), super::UNDO, 8.0, PURPLE.colour0());
    }
}

/// `RoundedSliderBar` with the player's yellow accent: two 5 px bars
/// either side of a filled 50 × 15 nub, its centre `RangePadding` (25) in
/// from either end at the ends of the range.
fn draw_slider(pen: &mut Pen<'_, '_>, at: Affine, width: f32, value: f32) {
    let range = width - NUB_WIDTH;
    let nub_x = value.clamp(0.0, 1.0) * range;
    let bars = rounded(place(at, 2.0, (NUB_HEIGHT - 5.0) / 2.0), width - 4.0, 5.0, 2.5);
    pen.canvas.masked_rect(&bars, [0.0, 0.0, nub_x, 5.0], YELLOW, SpriteBlend::Normal);
    let right = range - nub_x;
    pen.canvas.masked_rect(&bars, [width - 4.0 - right, 0.0, right, 5.0], PURPLE.background5(), SpriteBlend::Normal);
    draw_nub(pen, place(at, nub_x, 0.0), true);
}

/// `Nub`: filled (full width, 8.5 border) or empty (0.75 wide, 3 border),
/// in its accent colour.
fn draw_nub(pen: &mut Pen<'_, '_>, at: Affine, filled: bool) {
    let width = if filled { NUB_WIDTH } else { NUB_WIDTH * 0.75 };
    let mut nub = rounded(place(at, (NUB_WIDTH - width) / 2.0, 0.0), width, NUB_HEIGHT, NUB_HEIGHT / 2.0);
    nub.border_thickness = if filled { 8.5 } else { 3.0 };
    nub.border_colour = YELLOW;
    pen.canvas.masked_rect_always(&nub, nub.rect);
    if filled {
        pen.canvas.masked_rect(&nub, nub.rect, YELLOW, SpriteBlend::Normal);
    }
}

/// One disclaimer at `at` (270 wide); returns its height.
fn draw_disclaimer(pen: &mut Pen<'_, '_>, disclaimer: &Disclaimer, at: Affine) -> f32 {
    let text_width = GROUP_WIDTH - 20.0 - 12.0;
    let title = wrap(pen, BOLD, &disclaimer.title, 17.0, text_width);
    let content = wrap(pen, REGULAR, &disclaimer.content, 16.0, text_width);
    let height = 10.0 + title.len() as f32 * 17.0 + 2.0 + content.len() as f32 * 16.0 + 10.0;
    let frame = rounded(at, GROUP_WIDTH, height, 5.0);
    pen.canvas.masked_rect(&frame, frame.rect, opacity(PURPLE.background4(), 0.1), SpriteBlend::Normal);
    let marker = rounded(place(at, 10.0, 12.0), 7.0, 15.0, 3.5);
    pen.canvas.masked_rect(&marker, marker.rect, colours::ORANGE1, SpriteBlend::Normal);
    let mut y = 10.0;
    for line in &title {
        pen.text(place(at, 22.0, y), BOLD, line, style(17.0), WHITE, true, None);
        y += 17.0;
    }
    y += 2.0;
    for line in &content {
        pen.text(place(at, 22.0, y), REGULAR, line, style(16.0), WHITE, true, None);
        y += 16.0;
    }
    height
}
