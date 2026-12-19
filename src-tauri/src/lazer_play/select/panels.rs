//! The carousel's panels (L4.1b): the shared `Panel` frame, the group
//! headers and the standalone difficulty.
//!
//! Lazer source: osu.Game/Screens/Select/Panel.cs, PanelGroup.cs,
//! PanelGroupRankedStatus.cs, PanelGroupStarDifficulty.cs, PanelGroupRankDisplay.cs,
//! PanelBeatmapStandalone.cs (+ .SpreadDisplay.cs), PanelSetBackground.cs,
//! PanelLocalRankDisplay.cs, osu.Game/Beatmaps/Drawables/StarRatingDisplay.cs,
//! BeatmapSetOnlineStatusPill.cs, osu.Game/Online/Leaderboards/DrawableRank.cs,
//! osu.Game/Graphics/Backgrounds/Triangles.cs.

use super::carousel::{displayed_stars, Carousel, PanelLife};
use super::colours::{self, darken, for_star_difficulty, for_star_difficulty_text, opacity, Colour, Provider};
use super::spec::{BeatmapPanel, CarouselSpec, GroupKind, GroupPanel, PanelSpec, status};
use crate::framework::easing::Easing;
use crate::framework::text::TextStyle;
use crate::framework::transforms::Track;
use crate::gpu::quad::{Affine, Container, EdgeEffect, EdgeEffectKind, Quad};
use crate::gpu::triangles::{Triangles, TrianglesV2};
use crate::gpu::SpriteBlend;
use crate::lazer_play::assets::{Assets, FontUsage};
use crate::lazer_play::stage::Canvas;

/// `Panel.CORNER_RADIUS`, `active_x_offset`, `DURATION`.
pub const CORNER_RADIUS: f32 = 10.0;
const ACTIVE_X_OFFSET: f32 = 25.0;
const DURATION: f64 = 400.0;
/// `PanelBeatmapStandalone.PanelXOffset`.
const STANDALONE_X_OFFSET: f32 = 20.0;

pub const STAR: char = '\u{f005}';
pub const CHEVRON_DOWN: char = '\u{f078}';

const TORUS_ALTERNATE_BOLD: FontUsage = FontUsage { family: "Torus-Alternate", weight: "Bold" };
const SEMIBOLD: FontUsage = FontUsage::torus("SemiBold");
const BOLD: FontUsage = FontUsage::torus("Bold");
const REGULAR: FontUsage = FontUsage::torus("Regular");
const VENERA_BOLD: FontUsage = FontUsage { family: "Venera", weight: "Bold" };

/// What a panel draws with.
pub struct Ctx<'a> {
    pub assets: &'a Assets,
    pub colours: Provider,
    /// UI space → screen.
    pub to_screen: Affine,
    pub white: u32,
    /// The ruleset icon texture (`OsuIcon.RulesetMania`).
    pub ruleset_icon: Option<usize>,
    /// `Panel.PulsatingBox` alpha for a depth layer at a time.
    pub pulse: &'a dyn Fn(i32, f64, f64) -> f32,
    /// BeatmapCarousel.selectionFocusOffset when presenting the selection.
    pub focus: f32,
    /// Song select's parent fade, part of the badge's draw alpha.
    pub scene_alpha: f32,
}

/// A selection-driven state's history: (time, on) changes since the panel
/// was prepared, the first applied without animation.
fn states(carousel: &Carousel, life: &PanelLife, end: f64, on: impl Fn(usize) -> bool) -> Vec<(f64, bool)> {
    let mut out: Vec<(f64, bool)> = Vec::new();
    let initial = carousel.selection_at(life.prepared).map_or(false, |s| on(s.item));
    out.push((life.prepared, initial));
    for s in carousel.selections.iter().filter(|s| s.time > life.prepared && s.time <= end) {
        let value = on(s.item);
        if out.last().is_some_and(|&(_, v)| v != value) {
            out.push((s.time, value));
        }
    }
    out
}

/// A transform per state change: immediate first, then `duration`.
fn track(changes: &[(f64, bool)], value: impl Fn(bool) -> f32, duration: f64, easing: Easing) -> Track<f32> {
    let mut track = Track::new(value(changes[0].1));
    for &(time, on) in &changes[1..] {
        track.push(time, duration, value(on), easing);
    }
    track
}

fn panel_states(carousel: &Carousel, spec: &CarouselSpec, life: &PanelLife, t: f64) -> (Vec<(f64, bool)>, Vec<(f64, bool)>, Vec<(f64, bool)>) {
    let item = &spec.items[life.item];
    let end = life.expired.map_or(t, |(at, _)| at.min(t));
    // `Selected`/`Expanded`: a beatmap's follow its selection; the
    // selection's group is expanded throughout.
    match item {
        PanelSpec::Group(group) => {
            let expanded = states(carousel, life, end, |_| group.expanded);
            (states(carousel, life, end, |_| false), expanded, states(carousel, life, end, |_| false))
        }
        PanelSpec::Beatmap(_) => {
            let s = states(carousel, life, end, |i| i == life.item);
            (s.clone(), s.clone(), s)
        }
    }
}

fn content_offset(group: bool, selected: &[(f64, bool)], expanded: &[(f64, bool)], keyboard: &[(f64, bool)], t: f64) -> f32 {
    let panel_x_offset = if group { 0.0 } else { STANDALONE_X_OFFSET };
    // `updateXOffset` on any of the three changing.
    let mut x_changes: Vec<(f64, f32)> = Vec::new();
    for &(time, _) in selected.iter().chain(expanded).chain(keyboard) {
        if !x_changes.iter().any(|&(at, _)| at == time) {
            let state = |list: &[(f64, bool)]| list.iter().rev().find(|&&(at, _)| at <= time).is_some_and(|&(_, v)| v);
            let mut x = panel_x_offset + CORNER_RADIUS;
            if !state(&expanded) && !state(&selected) {
                x += ACTIVE_X_OFFSET * if group { 4.0 } else { 2.0 };
            }
            if !state(&keyboard) {
                x += ACTIVE_X_OFFSET;
            }
            x_changes.push((time, x));
        }
    }
    x_changes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut x_track = Track::new(x_changes[0].1);
    for &(time, x) in &x_changes[1..] {
        x_track.push(time, DURATION, x, Easing::OutQuint);
    }
    x_track.value(t)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn hit(carousel: &Carousel, spec: &CarouselSpec, life: &PanelLife, t: f64, x: f32, y: f32) -> bool {
    let g = carousel.geometry;
    let item = &spec.items[life.item];
    let top = g.y + carousel.draw_y_at(life, t) - carousel.scroll_at(t);
    if !(top..top + item.height()).contains(&y) {
        return false;
    }
    let (selected, expanded, keyboard) = panel_states(carousel, spec, life, t);
    let left = g.x + carousel.panel_x_at(life, spec, t) + content_offset(item.is_group(), &selected, &expanded, &keyboard, t);
    (left..left + g.width).contains(&x)
}

pub fn draw(canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, carousel: &Carousel, spec: &CarouselSpec, life: &PanelLife, t: f64) {
    let item = &spec.items[life.item];
    let g = carousel.geometry;
    let height = item.height();
    let (selected, expanded, keyboard) = panel_states(carousel, spec, life, t);
    let active: Vec<(f64, bool)> = selected.iter().zip(&expanded).map(|(&(t0, a), &(_, b))| (t0, a || b)).collect();
    let content_x = content_offset(item.is_group(), &selected, &expanded, &keyboard, t);

    // Panel alpha: a recycled panel's `FadeIn(400)`, expiry's `FadeOut(150)`.
    let mut alpha = if life.recycled {
        crate::framework::easing::value_at(t.min(life.prepared + DURATION), 0.0, 1.0, life.prepared, life.prepared + DURATION, Easing::OutQuint) as f32
    } else {
        1.0
    };
    if let Some((at, _)) = life.expired {
        let from = alpha;
        alpha = crate::framework::easing::value_at(t.min(at + 150.0), f64::from(from), 0.0, at, at + 150.0, Easing::OutQuint) as f32;
    }
    if alpha <= 0.0 {
        return;
    }
    let scroll = carousel.scroll_at(t);
    let y = g.y + carousel.draw_y_at(life, t) - scroll;
    let x = g.x + carousel.panel_x_at(life, spec, t) + if selected.last().is_some_and(|&(_, on)| on) { 0.0 } else { ctx.focus };
    // `TopLevelContent`: the panel's width, shifted by `content_x`.
    let top = ctx.to_screen.compose(&Affine::rect(x + content_x, y, 1.0, 1.0));
    let width = g.width;
    let mut frame = Container::new([0.0, 0.0, width, height], top);
    frame.corner_radius = CORNER_RADIUS;

    let accent = match item {
        PanelSpec::Group(group) => group_look(group, &ctx.colours).accent,
        PanelSpec::Beatmap(_) => for_star_difficulty(displayed_stars(life, spec, t)),
    };
    canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        // Edge effect: a 2 px accent outline when active, else a soft shadow.
        let active_now = active.iter().rev().find(|&&(at, _)| at <= t).is_some_and(|&(_, v)| v);
        let edge_colour = {
            let colour_for = |on: bool| if on { opacity(accent, 0.8) } else { [0.0, 0.0, 0.0, 0.2] };
            let mut track = Track::new(crate::framework::transforms::Rgba(colour_for(active[0].1)));
            for &(time, on) in &active[1..] {
                track.push(time, DURATION, crate::framework::transforms::Rgba(colour_for(on)), Easing::OutQuint);
            }
            track.value(t).0
        };
        let effect = if active_now {
            EdgeEffect { kind: EdgeEffectKind::Shadow, colour: edge_colour, radius: 2.0, roundness: 0.0, offset: [0.0, 0.0], hollow: true }
        } else {
            EdgeEffect { kind: EdgeEffectKind::Shadow, colour: edge_colour, radius: 4.0, roundness: 0.0, offset: [0.0, 1.0], hollow: true }
        };
        canvas.edge(&frame, &effect, 1.0);

        // `Background` fills the frame; the content sits right of the icon.
        canvas.masked_rect(&frame, [0.0, 0.0, width, height], accent, SpriteBlend::Normal);
        let icon_width = match item {
            PanelSpec::Group(group) => {
                let w = track(&expanded, |on| if on { 20.0 } else { 5.0 }, 500.0, Easing::OutQuint).value(t);
                let a = track(&expanded, |on| if on { 1.0 } else { 0.0 }, 500.0, Easing::OutQuint).value(t);
                let chevron = group_look(group, &ctx.colours).chevron;
                draw_icon(canvas, ctx, &frame, CHEVRON_DOWN, [w / 2.0, height / 2.0], 12.0, opacity(chevron, a));
                w
            }
            PanelSpec::Beatmap(_) => {
                let text = for_star_difficulty_text(displayed_stars(life, spec, t));
                if let Some(tex) = ctx.ruleset_icon.and_then(|i| ctx.assets.get(i)) {
                    let fit = 12.0 / tex.width.max(tex.height);
                    let (w, h) = (tex.width * fit, tex.height * fit);
                    let q = Quad::new(tex.slot, top.compose(&Affine::rect(4.0 + (12.0 - w) / 2.0, (height - h) / 2.0, w, h)));
                    canvas.push(q.colour(text).masked(frame.mask()));
                }
                19.0
            }
        };
        let mut content = Container::new([0.0, 0.0, width - icon_width, height], top.compose(&Affine::rect(icon_width, 0.0, 1.0, 1.0)));
        content.corner_radius = CORNER_RADIUS;
        match item {
            PanelSpec::Group(group) => draw_group(canvas, ctx, &content, group, &expanded, t, life, content_x),
            PanelSpec::Beatmap(panel) => draw_beatmap(canvas, ctx, &content, panel, life, spec, t, alpha),
        }

        // `selectionLayer`: 80 % wide on the right, pulsing on the beat.
        let layer = track(&active, |on| if on { 1.0 } else { 0.0 }, 0.0, Easing::OutQuint);
        let mut layer_alpha = layer.value(t);
        if let Some(&(time, on)) = active[1..].iter().rev().find(|&&(at, _)| at <= t) {
            let (from, to, duration) = if on { (0.0, 1.0, 100.0) } else { (1.0, 0.0, 200.0) };
            layer_alpha = crate::framework::easing::value_at(t.min(time + duration), from, to, time, time + duration, Easing::OutQuint) as f32;
        }
        if layer_alpha > 0.0 {
            let depth_layer = if item.is_group() { 2 } else { 0 };
            let pulse = (ctx.pulse)(depth_layer, life.prepared, t);
            let a = layer_alpha * pulse;
            let left = width * 0.2;
            let q = Quad::new(ctx.white, top.compose(&Affine::rect(left, 0.0, width * 0.8, height)));
            let q = Quad { colours: [opacity(accent, 0.0), opacity(accent, 0.0), opacity(accent, 0.5), opacity(accent, 0.5)].map(|c| scale_alpha(c, a)), ..q };
            canvas.push(Quad { blend: SpriteBlend::Additive, ..q }.masked(frame.mask()));
        }
        // `keyboardSelectionLayer`: in over 80 ms, then to half over 2 s.
        let keyboard_alpha = {
            let mut a = if keyboard[0].1 { 0.5 } else { 0.0 };
            if let Some(&(time, on)) = keyboard[1..].iter().rev().find(|&&(at, _)| at <= t) {
                a = if on {
                    if t < time + 80.0 {
                        crate::framework::easing::value_at(t, 0.0, 1.0, time, time + 80.0, Easing::Out) as f32
                    } else {
                        crate::framework::easing::value_at(t.min(time + 2080.0), 1.0, 0.5, time + 80.0, time + 2080.0, Easing::OutQuint) as f32
                    }
                } else {
                    crate::framework::easing::value_at(t.min(time + 1000.0), 0.5, 0.0, time, time + 1000.0, Easing::OutQuint) as f32
                };
            }
            a
        };
        if keyboard_alpha > 0.0 {
            let h1 = ctx.colours.highlight1();
            let q = Quad::new(ctx.white, top.compose(&Affine::rect(0.0, 0.0, width, height)));
            let q = Quad { colours: [opacity(h1, 0.1), opacity(h1, 0.1), opacity(h1, 0.4), opacity(h1, 0.4)].map(|c| scale_alpha(c, keyboard_alpha)), ..q };
            canvas.push(Quad { blend: SpriteBlend::Additive, ..q }.masked(frame.mask()));
        }
        // `activationFlash`: `FadeOutFromOne(1000)` of white at 0.4.
        if let Some(s) = carousel.selections.iter().rev().find(|s| s.time <= t && s.activated && s.item == life.item) {
            let a = crate::framework::easing::value_at(t.min(s.time + 1000.0), 1.0, 0.0, s.time, s.time + 1000.0, Easing::OutQuint) as f32;
            if a > 0.0 {
                canvas.push(Quad { blend: SpriteBlend::Additive, ..Quad::new(ctx.white, top.compose(&Affine::rect(0.0, 0.0, width, height))).colour([1.0, 1.0, 1.0, 0.4 * a]) }.masked(frame.mask()));
            }
        }
    });
}

fn scale_alpha(c: Colour, a: f32) -> Colour {
    [c[0], c[1], c[2], c[3] * a]
}

/// `PanelGroupRankedStatus`'s status colour (Graveyard shows `Gray5`).
fn status_colour(s: i64) -> Colour {
    if s == status::GRAVEYARD {
        return colours::GRAY5;
    }
    colours::for_status(s).unwrap_or(colours::WHITE)
}

/// The colours a group header is built with: `PanelGroup` (highlight and
/// the overlay's backgrounds) or, for the typed definitions, a colour the
/// content darkens from (`PanelGroupRankedStatus`, `PanelGroupStarDifficulty`,
/// `PanelGroupRankDisplay`).
struct GroupLook {
    /// `AccentColour` and the `Background` box.
    accent: Colour,
    /// The content's base box.
    content: Colour,
    /// The glow's opaque end.
    glow: Colour,
    /// The triangles' left and right colours, and what `PanelGroup` fades
    /// them to when expanded.
    triangles: [Colour; 2],
    triangles_expanded: Option<[Colour; 2]>,
    chevron: Colour,
    /// The title's vertical gradient (a single colour twice for plain text).
    title: [Colour; 2],
}

fn group_look(group: &GroupPanel, provider: &Provider) -> GroupLook {
    // The typed panels share their structure: a colour, its darkened content
    // and glow.
    let typed = |colour: Colour, triangles: [Colour; 2], chevron: Colour, title: [Colour; 2]| GroupLook {
        accent: colour, content: darken(colour, 1.0), glow: colour, triangles, triangles_expanded: None, chevron, title,
    };
    let dark = |colour: Colour| [darken(colour, 0.6), darken(colour, 0.8)];
    match &group.kind {
        GroupKind::Plain => {
            let highlight = provider.highlight1();
            GroupLook {
                accent: highlight,
                content: provider.background5(),
                glow: highlight,
                triangles: [provider.background6(), provider.background5()],
                triangles_expanded: Some([opacity(highlight, 0.25), opacity(highlight, 0.0)]),
                chevron: provider.background3(),
                title: [colours::WHITE; 2],
            }
        }
        GroupKind::Status(s) => {
            let colour = status_colour(*s);
            let chevron = if *s == status::GRAVEYARD { colours::WHITE } else { provider.background5() };
            typed(colour, dark(colour), chevron, [colours::WHITE; 2])
        }
        GroupKind::Stars(n) => {
            // `starNumber >= 9`: `OsuColour.Gray(0.2f)`.
            let colour = if *n >= 9 { [0.2, 0.2, 0.2, 1.0] } else { for_star_difficulty(f64::from(*n)) };
            let triangles = if *n >= 8 { [colour, darken(colour, 0.2)] } else { dark(colour) };
            let chevron = if *n >= 7 { provider.content1() } else { provider.background5() };
            typed(colour, triangles, chevron, [provider.content1(); 2])
        }
        GroupKind::Rank(rank) => {
            let colour = rank_colour(rank);
            let (_, top, bottom) = rank_letter(rank);
            // `DrawableRank.GetRankLetterColour` for the silver and gold
            // ranks and F; the others are white.
            let title = if matches!(rank.as_str(), "SH" | "XH" | "X" | "S" | "F") { [top, bottom] } else { [colours::WHITE; 2] };
            let chevron = if rank == "F" { provider.content1() } else { provider.background5() };
            typed(colour, dark(colour), chevron, title)
        }
    }
}

/// A FontAwesome glyph centred at `centre` (frame space), `size` square.
fn draw_icon(canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, frame: &Container, ch: char, centre: [f32; 2], size: f32, colour: Colour) {
    let Some(font) = &ctx.assets.awesome_solid else { return };
    let Some(glyph) = font.font.glyph(ch) else { return };
    let Some(Some(tex)) = font.pages.get(usize::from(glyph.page)) else { return };
    let (w, h) = (f32::from(glyph.width), f32::from(glyph.height));
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let fit = size / w.max(h);
    let (dw, dh) = (w * fit, h * fit);
    let uv = [
        f32::from(glyph.x) / tex.width, f32::from(glyph.y) / tex.height,
        (f32::from(glyph.x) + w) / tex.width, (f32::from(glyph.y) + h) / tex.height,
    ];
    let q = Quad::new(tex.slot, frame.to_screen.compose(&Affine::rect(centre[0] - dw / 2.0, centre[1] - dh / 2.0, dw, dh)));
    canvas.push(Quad { uv, ..q.colour(colour) }.masked(frame.mask()));
}

/// Text with `OsuSpriteText`'s shadow, masked; `at` is its top-left in
/// `frame` space. Returns its size.
fn text(
    canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, frame: &Container, usage: FontUsage, at: [f32; 2], s: &str, style: TextStyle,
    colour: Colour, shadow: bool,
) -> [f32; 2] {
    let mut quads = Vec::new();
    let mut layer = Canvas::new(&mut quads, ctx.white);
    let place = frame.to_screen.compose(&Affine::rect(at[0], at[1], 1.0, 1.0));
    if shadow {
        let offset = place.compose(&Affine::rect(0.0, 0.06 * style.size, 1.0, 1.0));
        ctx.assets.draw_lazer_text(&mut layer, usage, offset, s, style, [0.0, 0.0, 0.0, 0.2 * colour[3]], SpriteBlend::Normal);
    }
    let placed = ctx.assets.draw_lazer_text(&mut layer, usage, place, s, style, colour, SpriteBlend::Normal);
    for q in quads {
        canvas.push(q.masked(frame.mask()));
    }
    placed.bounds
}

/// `text` in a vertical colour gradient over the text box's `height`
/// (`ColourInfo.GradientVertical`), the shadow unchanged: the gradient is
/// applied per glyph quad by its height. One colour twice is plain text.
#[allow(clippy::too_many_arguments)]
fn gradient_text(
    canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, frame: &Container, usage: FontUsage, at: [f32; 2], s: &str, style: TextStyle,
    [top, bottom]: [Colour; 2], height: f32,
) {
    if top == bottom {
        text(canvas, ctx, frame, usage, at, s, style, top, true);
        return;
    }
    let place = frame.to_screen.compose(&Affine::rect(at[0], at[1], 1.0, 1.0));
    let mut shadow = Vec::new();
    let offset = place.compose(&Affine::rect(0.0, 0.06 * style.size, 1.0, 1.0));
    ctx.assets.draw_lazer_text(&mut Canvas::new(&mut shadow, ctx.white), usage, offset, s, style, [0.0, 0.0, 0.0, 0.2 * top[3]], SpriteBlend::Normal);
    let mut glyphs = Vec::new();
    ctx.assets.draw_lazer_text(&mut Canvas::new(&mut glyphs, ctx.white), usage, place, s, style, colours::WHITE, SpriteBlend::Normal);
    let (y0, y1) = (place.ty, place.apply(0.0, height).1);
    for q in &mut glyphs {
        let (_, qy0) = q.xform.apply(0.0, 0.0);
        let (_, qy1) = q.xform.apply(0.0, 1.0);
        let f = |y: f32| ((y - y0) / (y1 - y0).max(1e-3)).clamp(0.0, 1.0);
        let mix = |k: f32| crate::framework::transforms::mix(top, bottom, k);
        let (a, b) = (mix(f(qy0)), mix(f(qy1)));
        q.colours = [a, b, a, b];
    }
    for q in shadow.into_iter().chain(glyphs) {
        canvas.push(q.masked(frame.mask()));
    }
}

fn measure(ctx: &Ctx<'_>, usage: FontUsage, s: &str, style: TextStyle) -> [f32; 2] {
    ctx.assets.layout_text(usage, s, style).bounds
}

fn style(size: f32) -> TextStyle<'static> {
    TextStyle { size, ..Default::default() }
}

#[allow(clippy::too_many_arguments)]
fn draw_group(
    canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, content: &Container, group: &GroupPanel, expanded: &[(f64, bool)], t: f64,
    life: &PanelLife, content_x: f32,
) {
    let [w, h] = [content.rect[2], content.rect[3]];
    let look = group_look(group, &ctx.colours);
    canvas.masked_rect(content, [0.0, 0.0, w, h], look.content, SpriteBlend::Normal);
    // `TrianglesV2`, thickness 0.02, spawn ratio 0.6; `PanelGroup` fades its
    // colour to the expanded one over 500 ms (OutQuint).
    let [mut left, mut right] = look.triangles;
    if let Some([left_expanded, right_expanded]) = look.triangles_expanded {
        let p = track(expanded, |on| if on { 1.0 } else { 0.0 }, 500.0, Easing::OutQuint).value(t);
        left = crate::framework::transforms::mix(left, left_expanded, p);
        right = crate::framework::transforms::mix(right, right_expanded, p);
    }
    let triangles = TrianglesV2 { spawn_ratio: 0.6, seed: life.item as u64, ..TrianglesV2::default() };
    for q in triangles.quads(ctx.white, [w, h], content.to_screen, [left, left, right, right], t - life.prepared) {
        canvas.push(q.masked(content.mask()));
    }
    // The glow: half the width, fading out to the right.
    let glow = track(expanded, |on| if on { 0.4 } else { 0.0 }, 500.0, Easing::OutQuint).value(t);
    if glow > 0.0 {
        let colour = look.glow;
        let q = Quad::new(ctx.white, content.to_screen.compose(&Affine::rect(0.0, 0.0, w * 0.5, h)));
        let q = Quad { colours: [colour, colour, opacity(colour, 0.0), opacity(colour, 0.0)].map(|c| scale_alpha(c, glow)), ..q };
        canvas.push(q.masked(content.mask()));
    }
    // Title: Heading2 (Torus SemiBold 18), 10 in, centred without the
    // full glyph height.
    let title_style = style(18.0);
    let [_, th] = measure(ctx, SEMIBOLD, &group.title, title_style);
    gradient_text(canvas, ctx, content, SEMIBOLD, [10.0, (h - th) / 2.0], &group.title, title_style, look.title, th);
    // The count pill, 50 × 14, 30 from the panel's right edge (undoing the
    // content's X).
    let pill = [w - 30.0 - 50.0 - content_x, (h - 14.0) / 2.0];
    let mut circle = Container::new([0.0, 0.0, 50.0, 14.0], content.to_screen.compose(&Affine::rect(pill[0], pill[1], 1.0, 1.0)));
    circle.corner_radius = 7.0;
    canvas.masked_rect(&circle, [0.0, 0.0, 50.0, 14.0], [0.0, 0.0, 0.0, 0.7], SpriteBlend::Normal);
    let count_style = style(14.0);
    let [cw, ch] = measure(ctx, BOLD, &group.count, count_style);
    text(canvas, ctx, &circle, BOLD, [(50.0 - cw) / 2.0, (14.0 - ch) / 2.0], &group.count, count_style, colours::WHITE, true);
}

/// Keeps the badge's triangle stream apart from the panel's own seeds.
const RANK_TRIANGLES_SEED: u64 = 0x5241_4E4B;

#[allow(clippy::too_many_arguments)]
fn draw_beatmap(
    canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, content: &Container, panel: &BeatmapPanel, life: &PanelLife, spec: &CarouselSpec, t: f64,
    alpha: f32,
) {
    let [w, h] = [content.rect[2], content.rect[3]];
    // `PanelSetBackground`: a dark gradient, the cropped background fading
    // in, and three sheared shade boxes.
    let base = [ctx.colours.background3(), ctx.colours.background3(), ctx.colours.background4(), ctx.colours.background4()];
    canvas.push(Quad { colours: base, ..Quad::new(ctx.white, content.to_screen.compose(&Affine::rect(0.0, 0.0, w, h))) }.masked(content.mask()));
    if let (Some((loaded, fade)), Some(tex)) = (life.background, panel.background.and_then(|i| ctx.assets.get(i))) {
        if t >= loaded {
            let a = if fade {
                crate::framework::easing::value_at(t.min(loaded + 400.0), 0.0, 1.0, loaded, loaded + 400.0, Easing::OutQuint) as f32
            } else {
                1.0
            };
            // `FillMode.Fill`, centred.
            let scale = (w / tex.width).max(h / tex.height);
            let (dw, dh) = (tex.width * scale, tex.height * scale);
            let q = Quad::new(tex.slot, content.to_screen.compose(&Affine::rect((w - dw) / 2.0, (h - dh) / 2.0, dw, dh)));
            canvas.push(q.colour([1.0, 1.0, 1.0, a]).masked(content.mask()));
        }
    }
    let shear = content.to_screen.compose(&Affine { c: -0.8, ..Affine::IDENTITY });
    let mut x = 0.0;
    for (fraction, left, right) in [(0.4, 0.5, 0.5), (0.2, 0.5, 0.3), (0.45, 0.3, 0.2)] {
        let bw = w * fraction;
        let q = Quad::new(ctx.white, shear.compose(&Affine::rect(x, 0.0, bw, h)));
        let (l, r) = ([0.0, 0.0, 0.0, left], [0.0, 0.0, 0.0, right]);
        canvas.push(Quad { colours: [l, l, r, r], ..q }.masked(content.mask()));
        x += bw;
    }

    // The fill flow: rank, then title / artist / details / stars.
    let shown = displayed_stars(life, spec, t);
    let rank_width = if panel.rank.is_some() { 40.0 * 0.8 } else { 0.0 };
    let mut left = 6.5 + if panel.rank.is_some() { rank_width + 5.0 } else { 0.0 };
    // `mainFill.Margin.Left = 1 / 0.875 · (hasRank ? 0 : −3)`.
    if panel.rank.is_none() {
        left += -3.0 / 0.875;
    }
    let title_style = style(18.0);
    let artist_style = style(14.0);
    let body = style(16.0);
    let caption2 = style(12.0);
    // Heights: title, artist (−2 top padding), details row (2 + 2), stars
    // row; 4.8 bottom padding.
    let title_h = measure(ctx, TORUS_ALTERNATE_BOLD, &panel.title, title_style)[1];
    let artist_h = measure(ctx, SEMIBOLD, &panel.artist, artist_style)[1] - 2.0;
    let pill_h = if panel.status != status::NONE { caption2.size + 1.0 } else { 0.0 };
    let row_h = 2.0 + body.size.max(pill_h).max(artist_style.size) + 2.0;
    let star_h = star_display_height() * 0.875;
    let total = title_h + artist_h + row_h + star_h + 4.8;
    let top = (h - total) / 2.0;
    if let Some(rank) = &panel.rank {
        // The badge loads with the panel; its `Triangles` start then.
        let triangles = RankTriangles {
            seed: life.item as u64 ^ RANK_TRIANGLES_SEED,
            alpha: alpha * ctx.scene_alpha,
            elapsed: t - life.prepared,
        };
        draw_rank(canvas, ctx, content, rank, [6.5, (h - 16.0) / 2.0], 0.8, triangles);
    }
    text(canvas, ctx, content, TORUS_ALTERNATE_BOLD, [left, top], &panel.title, title_style, colours::WHITE, true);
    text(canvas, ctx, content, SEMIBOLD, [left, top + title_h - 2.0], &panel.artist, artist_style, colours::WHITE, true);
    let row_bottom = top + title_h + artist_h + row_h - 2.0;
    let mut x = left;
    if panel.status != status::NONE {
        x += draw_status_pill(canvas, ctx, content, panel, [x, row_bottom]) + 4.0;
    }
    if !panel.key_count.is_empty() {
        let [kw, kh] = measure(ctx, SEMIBOLD, &panel.key_count, body);
        text(canvas, ctx, content, SEMIBOLD, [x, row_bottom - kh], &panel.key_count, body, colours::WHITE, true);
        x += kw;
    }
    let [dw, dh] = measure(ctx, SEMIBOLD, &panel.difficulty, body);
    text(canvas, ctx, content, SEMIBOLD, [x, row_bottom - dh], &panel.difficulty, body, colours::WHITE, true);
    x += dw + 3.0;
    let ah = measure(ctx, SEMIBOLD, &panel.author, artist_style)[1];
    text(canvas, ctx, content, SEMIBOLD, [x, row_bottom - ah], &panel.author, artist_style, ctx.colours.content2(), true);

    let star_top = top + title_h + artist_h + row_h;
    let star_w = draw_star_display(canvas, ctx, content, shown, [left, star_top], 0.875);
    draw_spread(canvas, ctx, content, panel, shown_target(life, panel, t), for_star_difficulty(shown), [left + star_w + 3.0, star_top + star_h / 2.0]);
}

/// The star value the spread splits on (`StarDifficulty.Value.Stars`).
fn shown_target(life: &PanelLife, panel: &BeatmapPanel, t: f64) -> f64 {
    if t >= life.prepared + 150.0 { panel.stars } else { panel.stored_stars }
}

/// `StarRatingDisplay` (Small): icon 8, a 3 gap, then the number.
fn star_display_height() -> f32 {
    // The grid row: the text (14.4 + 1.5 bottom margin) is taller than the icon.
    14.4 + 1.5
}

/// Draws the pill at `at` (frame space) and returns its width (unscaled
/// ones multiplied by `scale`).
fn draw_star_display(canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, frame: &Container, stars: f64, at: [f32; 2], scale: f32) -> f32 {
    let label = if stars < 0.0 { "-".to_string() } else { format_stars(stars) };
    // osu-framework `SpriteText`'s default exclusions from fixed width.
    let fixed: &[char] = &['.', ',', ':', ' '];
    let digits = TextStyle { size: 14.4, spacing: -1.4, fixed_width: Some(fixed) };
    let [tw, _] = measure(ctx, BOLD, &label, digits);
    let text_col = tw.max(25.0);
    let (inner_w, inner_h) = (8.0 + 3.0 + text_col, star_display_height());
    let (w, h) = (inner_w + 14.0, inner_h);
    let place = frame.to_screen.compose(&Affine::rect(at[0], at[1], scale, scale));
    let mut pill = Container::new([0.0, 0.0, w, h], place);
    pill.corner_radius = h / 2.0;
    let background = for_star_difficulty(stars);
    let foreground = for_star_difficulty_text(stars);
    let mut quads = Vec::new();
    let mut layer = Canvas::new(&mut quads, ctx.white);
    layer.masked_rect(&pill, [0.0, 0.0, w, h], background, SpriteBlend::Normal);
    draw_icon(&mut layer, ctx, &pill, STAR, [7.0 + 4.0, h / 2.0], 8.0, foreground);
    let text_left = 7.0 + 8.0 + 3.0 + (text_col - tw) / 2.0;
    let place_text = place.compose(&Affine::rect(text_left, (h - 1.5 - 14.4) / 2.0, 1.0, 1.0));
    ctx.assets.draw_lazer_text(&mut layer, BOLD, place_text, &label, digits, foreground, SpriteBlend::Normal);
    // `gpu::quad` holds one mask per quad (nested masks not ported): the
    // pill's own rounded mask wins over the panel's, as the pill lies inside it.
    for q in quads {
        canvas.push(if q.mask.is_some() { q } else { q.masked(frame.mask()) });
    }
    w * scale
}

/// `FormatStarRating`: two decimals, rounded down.
pub fn format_stars(stars: f64) -> String {
    let floored = (stars * 100.0).floor() / 100.0;
    format!("{floored:.2}")
}

fn draw_spread(
    canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, frame: &Container, panel: &BeatmapPanel, current: f64, current_colour: Colour,
    at: [f32; 2],
) {
    if panel.spread.is_empty() {
        return;
    }
    const MAX: usize = 11;
    let others = &panel.spread;
    let (start, end) = if others.len() <= MAX {
        (0, others.len() - 1)
    } else {
        let start = match others.binary_search_by(|s| s.total_cmp(&current)) {
            Ok(i) => i as isize,
            Err(i) => i as isize - 1,
        };
        let start = (start - (MAX / 2) as isize).clamp(0, others.len() as isize - 1) as usize;
        (start, (start + MAX).min(others.len() - 1))
    };
    let (preceding, succeeding): (Vec<f64>, Vec<f64>) = others[start..=end].iter().partition(|&&s| s < current);
    let mut x = at[0] + 5.0;
    let dot = |canvas: &mut Canvas<'_>, x: f32, size: [f32; 2], colour: Colour| {
        let mut c = Container::new([0.0, 0.0, size[0], size[1]], frame.to_screen.compose(&Affine::rect(x, at[1] - size[1] / 2.0, 1.0, 1.0)));
        c.corner_radius = size[0].min(size[1]) / 2.0;
        canvas.masked_rect(&c, [0.0, 0.0, size[0], size[1]], colour, SpriteBlend::Normal);
    };
    let fade = |i: usize, n: usize, rising: bool| -> f32 {
        let k = if rising { (i + 1) as f32 } else { (n - i) as f32 };
        (1.0 + 4.0 * k / n as f32) / 5.0
    };
    for (i, &s) in preceding.iter().enumerate() {
        let a = 0.5 * if start > 0 { fade(i, preceding.len(), true) } else { 1.0 };
        dot(canvas, x, [5.0, 10.0], opacity(for_star_difficulty(s), a));
        x += 6.0;
    }
    if !preceding.is_empty() {
        x += 1.0;
    }
    dot(canvas, x, [7.0, 12.0], current_colour);
    x += 7.0 + 2.0;
    for (i, &s) in succeeding.iter().enumerate() {
        let a = 0.5 * if end < others.len() - 1 { fade(i, succeeding.len(), false) } else { 1.0 };
        dot(canvas, x, [5.0, 10.0], opacity(for_star_difficulty(s), a));
        x += 6.0;
    }
    let hidden = others.len() - preceding.len() - succeeding.len();
    if hidden > 0 {
        let label = format!("+{hidden}");
        let s = style(12.0);
        let [_, th] = measure(ctx, REGULAR, &label, s);
        text(canvas, ctx, frame, REGULAR, [x - 1.0 + 5.0, at[1] - th / 2.0], &label, s, colours::WHITE, true);
    }
}

/// `BeatmapSetOnlineStatusPill` (Caption2, H4/B1 padding) with its bottom
/// left at `at`; returns its width.
fn draw_status_pill(canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, frame: &Container, panel: &BeatmapPanel, at: [f32; 2]) -> f32 {
    let s = TextStyle { size: 12.0, ..Default::default() };
    let [tw, _] = measure(ctx, BOLD, &panel.status_text, s);
    let (w, h) = (tw + 8.0, 12.0 + 1.0);
    let mut pill = Container::new([0.0, 0.0, w, h], frame.to_screen.compose(&Affine::rect(at[0], at[1] - h, 1.0, 1.0)));
    pill.corner_radius = h / 2.0;
    let background = colours::for_status(panel.status).unwrap_or(ctx.colours.light1());
    let foreground = if panel.status == status::GRAVEYARD { ctx.colours.background1() } else { ctx.colours.background3() };
    canvas.masked_rect(&pill, [0.0, 0.0, w, h], background, SpriteBlend::Normal);
    text(canvas, ctx, &pill, BOLD, [4.0, 0.0], &panel.status_text, s, foreground, true);
    w
}

/// `OsuColour.ForRank`.
pub(super) fn rank_colour(rank: &str) -> Colour {
    colours::hex(match rank {
        "XH" | "X" => 0xde31ae,
        "SH" | "S" => 0x02b5c3,
        "A" => 0x88da20,
        "B" => 0xe3b130,
        "C" => 0xff8e5d,
        "D" => 0xff5a5a,
        _ => 0x3f3f3f,
    })
}

/// `DrawableRank` in a 40 × 20 `UpdateableRank` scaled by `scale`, with
/// its `Triangles` (see [`rank_pill`]).
#[allow(clippy::too_many_arguments)]
fn draw_rank(
    canvas: &mut Canvas<'_>, ctx: &Ctx<'_>, frame: &Container, rank: &str, at: [f32; 2], scale: f32, triangles: RankTriangles,
) {
    // `DrawSizePreservingFillContainer` 64 × 32 in 40 × 20: × 0.625.
    let place = frame.to_screen.compose(&Affine::rect(at[0], at[1], scale * 0.625, scale * 0.625));
    rank_pill(canvas, ctx.assets, ctx.white, place, rank, frame.mask(), Some(triangles));
}

/// `DrawableRank`'s background `Triangles`: the seed, the badge's draw
/// alpha (`HideAlphaDiscrepancies`) and the time since it loaded.
#[derive(Clone, Copy)]
pub(crate) struct RankTriangles {
    pub seed: u64,
    pub alpha: f32,
    pub elapsed: f64,
}

/// `DrawableRank`'s 64 × 32 content mapped by `place`; the letter is
/// masked by `letter_mask`. `triangles` draws the background `Triangles`
/// (`ColourDark = ForRank.Darken(0.1)`, `ColourLight = ForRank.Lighten(0.1)`,
/// `Velocity = 0.25`); `None` leaves them out.
pub(crate) fn rank_pill(
    canvas: &mut Canvas<'_>, assets: &Assets, white: u32, place: Affine, rank: &str, letter_mask: crate::gpu::quad::Mask,
    triangles: Option<RankTriangles>,
) {
    let mut pill = Container::new([0.0, 0.0, 64.0, 32.0], place);
    pill.corner_radius = 16.0;
    canvas.masked_rect(&pill, [0.0, 0.0, 64.0, 32.0], rank_colour(rank), SpriteBlend::Normal);
    if let Some(RankTriangles { seed, alpha, elapsed }) = triangles {
        let colour = rank_colour(rank);
        let background = Triangles {
            colour_dark: crate::lazer_play::stage::darken(colour, 0.1),
            colour_light: crate::lazer_play::stage::lighten(colour, 0.1),
            velocity: 0.25,
            seed,
            ..Triangles::default()
        };
        for q in background.quads(white, [64.0, 32.0], place, alpha, elapsed) {
            canvas.push(q.masked(pill.mask()));
        }
    }
    let (letter, top, bottom) = rank_letter(rank);
    let s = TextStyle { size: 25.0, spacing: -3.0, ..Default::default() };
    let [tw, th] = assets.layout_text(VENERA_BOLD, letter, s).bounds;
    let at_text = [(64.0 - tw) / 2.0, 5.0 + (32.0 - 5.0 - th) / 2.0];
    let mut quads = Vec::new();
    let mut layer = Canvas::new(&mut quads, white);
    let p = place.compose(&Affine::rect(at_text[0], at_text[1], 1.0, 1.0));
    let shadow = p.compose(&Affine::rect(0.0, 0.08 * 25.0, 1.0, 1.0));
    assets.draw_lazer_text(&mut layer, VENERA_BOLD, shadow, letter, s, [0.0, 0.0, 0.0, 0.3], SpriteBlend::Normal);
    assets.draw_lazer_text(&mut layer, VENERA_BOLD, p, letter, s, colours::WHITE, SpriteBlend::Normal);
    // The letter's vertical gradient, applied per glyph quad by height.
    let y0 = p.ty;
    let y1 = p.apply(0.0, th).1;
    let shadows = quads.len() / 2;
    for q in quads.iter_mut().skip(shadows) {
        let (_, qy0) = q.xform.apply(0.0, 0.0);
        let (_, qy1) = q.xform.apply(0.0, 1.0);
        let f = |y: f32| ((y - y0) / (y1 - y0).max(1e-3)).clamp(0.0, 1.0);
        let mix = |k: f32| crate::framework::transforms::mix(top, bottom, k);
        let (a, b) = (mix(f(qy0)), mix(f(qy1)));
        q.colours = [a, b, a, b];
    }
    for q in quads {
        canvas.push(q.masked(letter_mask));
    }
}

/// Lazer source: osu.Game/Online/Leaderboards/DrawableRank.cs.
pub(super) fn rank_letter(rank: &str) -> (&str, Colour, Colour) {
    let letter = match rank {
        "SH" => "S",
        "X" | "XH" => "SS",
        other => other,
    };
    let (top, bottom) = match rank {
        "XH" | "SH" => (colours::WHITE, colours::hex(0xafdff0)),
        "X" | "S" => (colours::hex(0xffe7a8), colours::hex(0xffb800)),
        "A" => (colours::hex(0x275227), colours::hex(0x275227)),
        "B" => (colours::hex(0x553a2b), colours::hex(0x553a2b)),
        "C" => (colours::hex(0x473625), colours::hex(0x473625)),
        "D" => (colours::hex(0x512525), colours::hex(0x512525)),
        _ => (colours::hex(0xcc3333), colours::hex(0xcc3333)),
    };
    (letter, top, bottom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(kind: GroupKind) -> GroupLook {
        group_look(&GroupPanel { kind, ..Default::default() }, &colours::BLUE_SCHEME)
    }

    #[test]
    fn group_headers_follow_their_panel_class() {
        let provider = colours::BLUE_SCHEME;
        // `PanelGroup`: highlight accent, overlay backgrounds, a triangle
        // colour that turns to the highlight when expanded.
        let plain = look(GroupKind::Plain);
        assert_eq!(plain.accent, provider.highlight1());
        assert_eq!(plain.content, provider.background5());
        assert_eq!(plain.chevron, provider.background3());
        assert!(plain.triangles_expanded.is_some());
        // `PanelGroupStarDifficulty`: gray from 9 stars, the gradient's
        // lighter triangles from 8, the light chevron from 7.
        let stars = |n| look(GroupKind::Stars(n));
        assert_eq!(stars(9).accent, [0.2, 0.2, 0.2, 1.0]);
        assert_eq!(stars(8).accent, for_star_difficulty(8.0));
        assert_eq!(stars(8).triangles, [for_star_difficulty(8.0), darken(for_star_difficulty(8.0), 0.2)]);
        assert_eq!(stars(7).triangles, [darken(for_star_difficulty(7.0), 0.6), darken(for_star_difficulty(7.0), 0.8)]);
        assert_eq!((stars(7).chevron, stars(6).chevron), (provider.content1(), provider.background5()));
        assert_eq!(stars(3).title, [provider.content1(); 2]);
        // `PanelGroupRankDisplay`: the rank's colour; gradient titles for the
        // silver and gold ranks and F, white for A to D; F's chevron is light.
        let x = look(GroupKind::Rank("X".into()));
        assert_eq!(x.accent, rank_colour("X"));
        assert_eq!(x.title, [colours::hex(0xffe7a8), colours::hex(0xffb800)]);
        assert_eq!(look(GroupKind::Rank("A".into())).title, [colours::WHITE; 2]);
        assert_eq!(look(GroupKind::Rank("F".into())).title, [colours::hex(0xcc3333); 2]);
        assert_eq!(look(GroupKind::Rank("F".into())).chevron, provider.content1());
        // `PanelGroupRankedStatus`: Graveyard shows `Gray5` with a white chevron.
        let graveyard = look(GroupKind::Status(status::GRAVEYARD));
        assert_eq!((graveyard.accent, graveyard.chevron), (colours::GRAY5, colours::WHITE));
    }

    #[test]
    fn star_text_rounds_down_to_two_decimals() {
        assert_eq!(format_stars(4.526), "4.52");
        assert_eq!(format_stars(5.0), "5.00");
    }
}
