//! lazer's PlayerLoader (PLAN D14, L4.2): the screen between song select's
//! confirmation and gameplay, and the hand-over of the global chrome
//! (toolbar, footer, legacy back button, logo) on both sides of it.
//!
//! Lazer source: osu.Game/Screens/Play/PlayerLoader.cs, ReplayPlayerLoader.cs,
//! BeatmapMetadataDisplay.cs, osu.Game/Graphics/Containers/LogoTrackingContainer.cs,
//! osu.Game/Graphics/UserInterface/{LoadingSpinner,LoadingLayer,BackButton,TwoLayerButton}.cs,
//! osu.Game/Screens/OsuScreen.cs, osu.Game/Screens/Footer/{ScreenStackFooter,ScreenFooter,ScreenFooterButton}.cs,
//! osu.Game/Overlays/Toolbar/Toolbar.cs, osu.Game/OsuGame.cs (the toolbar offset),
//! osu.Game/Screens/Play/Player.cs (OnEntering) and osu-framework
//! osu.Framework/Screens/ScreenStack.cs (a suspended screen draws until its
//! transforms end, under the next one).
//!
//! All times are real milliseconds. `l` runs from song select's
//! confirmation, when the loader enters. The player is taken to finish
//! loading by the first push check, and the screens to load in no frames.

mod panels;

use serde::{Deserialize, Serialize};

use super::{
    TOOLBAR_HEIGHT,
    chrome,
    colours::{WHITE, hex, opacity},
    spec::SelectSpec,
    wedges::{self, Pen},
};
use crate::{
    framework::{easing::{Easing, value_at}, text::TextStyle},
    gpu::{SpriteBlend, quad::{Affine, Container, EdgeEffect, EdgeEffectKind, Quad}, triangles::TrianglesV2},
    lazer_play::{
        assets::{Assets, FontUsage, Tex},
        hud::HudViewport,
        replay_overlay::{ModIconSpec, ReplaySpec, unscaled_icon_width},
        stage::Canvas,
    },
};

pub use panels::{Disclaimer, Group, Setting};

/// `PlayerLoader.PlayerPushDelay` (1800 + 500 per disclaimer) and the
/// 500 ms push debounce of `pushWhenLoaded`.
pub const PUSH_DELAY: f64 = 1800.0;
pub const DISCLAIMER_DELAY: f64 = 500.0;
pub const PUSH_DEBOUNCE: f64 = 500.0;
/// `PlayerLoader.CONTENT_OUT_DURATION`.
pub const CONTENT_OUT: f64 = 300.0;
/// `PlayerLoader.BACKGROUND_BLUR`.
pub const BACKGROUND_BLUR: f32 = 15.0;
/// `OnEntering`'s `metadata_delay`, and the side content 250 after it.
const METADATA_DELAY: f64 = 500.0;
const SIDE_DELAY: f64 = METADATA_DELAY + 250.0;
/// `contentIn`: the content scales from 0.7 over 650 ms, then the player
/// starts loading (taken as instant, so the spinner hides then).
const CONTENT_SCALE_IN: f64 = 650.0;
const CONTENT_SCALE: f32 = 0.7;
/// `LogoArriving`: 300 ms move and scale to 0.15, tracking from 250 ms
/// over 500 ms (InOutExpo). Song select left the logo at 0.4.
const LOGO_MOVE: f64 = 300.0;
const LOGO_SCALE: f32 = 0.15;
const SELECT_LOGO_SCALE: f32 = 0.4;
const LOGO_TRACK_DELAY: f64 = 250.0;
const LOGO_TRACK: f64 = 500.0;
/// `Toolbar.transition_time`.
const TOOLBAR_TRANSITION: f64 = 500.0;
/// `BackButton` pop in/out and `TwoLayerButton` geometry.
const BACK_MOVE: f64 = 400.0;
const BACK_WIDTH: f32 = 100.0;
const BACK_HEIGHT: f32 = 50.0;
const BACK_EXTENDED: f32 = 140.0;
const BACK_SHEAR: f32 = 5.0 / BACK_HEIGHT;
/// `Player.OnEntering`: scale from 0.7 over 750 ms; transparent for
/// 250 ms, then in over 250; the clock container in over 750 (OutQuint).
const PLAYER_SCALE: f64 = 750.0;
const PLAYER_FADE_DELAY: f64 = 250.0;
const PLAYER_FADE: f64 = 250.0;
/// How long the loader's screen and chrome still move after the push.
pub const EXIT_WINDOW: f64 = CONTENT_OUT * 2.0 + 200.0;

/// `FontAwesome.Solid.CircleNotch` and `Undo`.
pub const CIRCLE_NOTCH: char = '\u{f1ce}';
pub const UNDO: char = '\u{f0e2}';
pub const BARS: char = '\u{f0c9}';

const REGULAR: FontUsage = FontUsage::torus("Regular");

/// What the loader shows, resolved natively.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoaderSpec {
    pub title: String,
    pub artist: String,
    pub difficulty: String,
    /// The star rating with the replay's mods.
    pub stars: f64,
    /// (label, value) of the metadata grid's rows.
    pub source: [String; 2],
    pub mapper: [String; 2],
    pub mods: Vec<ModIconSpec>,
    pub disclaimers: Vec<Disclaimer>,
    pub groups: Vec<Group>,
    /// `CommonStrings.Back`, lowercased, and `OsuIcon.LeftCircle`.
    pub back: String,
    pub back_icon: Option<usize>,
}

impl LoaderSpec {
    /// Real ms from entering to pushing the player.
    pub fn push(&self) -> f64 {
        PUSH_DELAY + DISCLAIMER_DELAY * self.disclaimers.len() as f64 + PUSH_DEBOUNCE
    }
}

/// `contentIn`'s track filters `l` ms after entering: the low-pass from
/// its detached maximum to 1000 Hz in 650 ms (OutQuint), the high-pass at
/// 300 Hz, then down to 0 in 1250 ms. `None`: detached. Removed at the
/// push, when the track stops.
pub fn filter_cutoffs(l: f64) -> (Option<f64>, Option<f64>) {
    if l < 0.0 {
        return (None, None);
    }
    use crate::audio::filter::MAX_LOWPASS_CUTOFF;
    let low = value_at(l.min(650.0), MAX_LOWPASS_CUTOFF, 1000.0, 0.0, 650.0, Easing::OutQuint);
    let high = value_at(l.min(1250.0), 300.0, 0.0, 0.0, 1250.0, Easing::None);
    (Some(low), Some(high))
}

/// The text the loader draws.
pub fn texts(spec: &LoaderSpec) -> Vec<(FontUsage, String)> {
    let mut out = vec![
        (REGULAR, spec.title.clone()),
        (REGULAR, spec.artist.clone()),
        (REGULAR, spec.difficulty.clone()),
        (REGULAR, spec.back.clone()),
    ];
    out.extend(spec.source.iter().chain(&spec.mapper).map(|s| (REGULAR, s.clone())));
    out.extend(spec.mods.iter().map(|m| (FontUsage::torus("Bold"), m.extended.clone())));
    out.extend(panels::texts(spec));
    out
}

fn progress(elapsed: f64, duration: f64, easing: Easing) -> f32 {
    super::timeline::progress(elapsed, duration, easing)
}

fn place(at: Affine, x: f32, y: f32) -> Affine {
    at.compose(&Affine::rect(x, y, 1.0, 1.0))
}

fn scaled_about(at: Affine, cx: f32, cy: f32, scale: f32) -> Affine {
    at.compose(&Affine { a: scale, b: 0.0, c: 0.0, d: scale, tx: cx * (1.0 - scale), ty: cy * (1.0 - scale) })
}

fn rounded(at: Affine, w: f32, h: f32, radius: f32) -> Container {
    let mut container = Container::new([0.0, 0.0, w, h], at);
    container.corner_radius = radius;
    container
}

fn style(size: f32) -> TextStyle<'static> {
    TextStyle { size, ..Default::default() }
}

/// The screens' top: `ScreenOffsetContainer` is padded by the toolbar's
/// bottom edge, which slides up over 500 ms once the player hides it.
fn toolbar_shift(l: f64, push: f64) -> f32 {
    -TOOLBAR_HEIGHT * progress(l - push, TOOLBAR_TRANSITION, Easing::OutQuint)
}

/// The area the screens and the logo container cover, in UI units.
fn area(viewport: HudViewport, l: f64, push: f64) -> [f32; 4] {
    let top = TOOLBAR_HEIGHT + toolbar_shift(l, push);
    [0.0, top, viewport.size[0], viewport.size[1] - top]
}

/// The metadata display's content scale and alpha (`contentIn`,
/// `ContentOut`).
fn content_state(l: f64, push: f64) -> (f32, f32) {
    let mut scale = CONTENT_SCALE + (1.0 - CONTENT_SCALE) * progress(l, CONTENT_SCALE_IN, Easing::OutQuint);
    let mut alpha = progress(l, 500.0, Easing::OutQuint);
    if l >= push {
        scale += (CONTENT_SCALE - scale) * progress(l - push, CONTENT_OUT * 2.0, Easing::OutQuint);
        alpha *= 1.0 - progress(l - push, CONTENT_OUT, Easing::OutQuint);
    }
    (scale, alpha)
}

/// The logo's scale at `l` (`LogoArriving`, then `LogoSuspending`).
fn logo_scale(l: f64, push: f64) -> f32 {
    let scale = SELECT_LOGO_SCALE + (LOGO_SCALE - SELECT_LOGO_SCALE) * progress(l, LOGO_MOVE, Easing::OutQuint);
    if l < push {
        return scale;
    }
    scale * (1.0 + (0.8 - 1.0) * progress(l - push, CONTENT_OUT * 2.0, Easing::OutQuint))
}

/// Everything the metadata display places, in its own units.
struct Metadata {
    size: [f32; 2],
    facade: f32,
    title: [f32; 3],
    artist: [f32; 3],
    thumb: [f32; 2],
    difficulty: [f32; 3],
    stars: [f32; 2],
    grid: [f32; 3],
    columns: [f32; 2],
    mods: [f32; 3],
}

/// `BeatmapMetadataDisplay`'s fill flow: each child top-centred under the
/// last, with the logo's facade (its logo's flow size) on top.
fn metadata_layout(pen: &Pen<'_, '_>, spec: &LoaderSpec, facade: f32) -> Metadata {
    let measure = |text: &str, size: f32| pen.measure(REGULAR, text, style(size))[0];
    let title_w = measure(&spec.title, 36.0);
    let artist_w = measure(&spec.artist, 26.0);
    let difficulty_w = measure(&spec.difficulty, 26.0);
    let star_w = wedges::star_pill_width(pen, spec.stars);
    let label_w = measure(&spec.source[0], 16.0).max(measure(&spec.mapper[0], 16.0)) + 5.0;
    let info_w = measure(&spec.source[1], 16.0).max(measure(&spec.mapper[1], 16.0)) + 5.0;
    let mods_w = if spec.mods.is_empty() {
        0.0
    } else {
        spec.mods.iter().map(|m| unscaled_icon_width(m) * 0.6).sum::<f32>() - 25.0 * (spec.mods.len() - 1) as f32
    };
    let version_w = difficulty_w.max(star_w);
    let width = [facade, title_w, artist_w, 320.0, version_w, label_w + info_w, mods_w].into_iter().fold(0.0, f32::max);
    let mut y = facade;
    let title = [(width - title_w) / 2.0, y + 15.0, title_w];
    y += 15.0 + 36.0;
    let artist = [(width - artist_w) / 2.0, y, artist_w];
    y += 26.0;
    let thumb = [(width - 300.0) / 2.0, y + 10.0];
    y += 80.0;
    let difficulty = [(width - difficulty_w) / 2.0, y, difficulty_w];
    let stars = [(width - star_w) / 2.0, y + 26.0 + 5.0];
    y += 26.0 + 5.0 + wedges::STAR_PILL_HEIGHT + 40.0;
    let grid = [(width - label_w - info_w) / 2.0, y, label_w + info_w];
    y += 32.0;
    let mods = [(width - mods_w) / 2.0, y + 20.0, mods_w];
    y += 20.0 + if spec.mods.is_empty() { 0.0 } else { 80.0 * 0.6 };
    Metadata { size: [width, y], facade, title, artist, thumb, difficulty, stars, grid, columns: [label_w, info_w], mods }
}

/// The metadata display's top-left and the logo's facade centre (UI),
/// for the loader content at `l`.
fn metadata_frame(meta: &Metadata, viewport: HudViewport, l: f64, push: f64) -> (Affine, [f32; 2]) {
    let [x, y, w, h] = area(viewport, l, push);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let (scale, _) = content_state(l, push);
    let content = scaled_about(Affine::IDENTITY, cx, cy, scale);
    let top_left = place(content, cx - meta.size[0] / 2.0, cy - meta.size[1] / 2.0);
    let facade = top_left.apply(meta.size[0] / 2.0, meta.facade / 2.0);
    (viewport.to_screen.compose(&top_left), [facade.0, facade.1])
}

/// The logo's centre (UI) at `l`: song select left it on the footer's
/// facade; it moves to the screen centre, then follows the metadata
/// display's facade until the push.
fn logo_centre(meta: &Metadata, viewport: HudViewport, l: f64, push: f64) -> [f32; 2] {
    let [w, h] = viewport.size;
    let from = [w - chrome::LOGO_FACADE[0], h - chrome::LOGO_FACADE[1]];
    let [ax, ay, aw, ah] = area(viewport, l.min(push), push);
    let centre = [ax + aw / 2.0, ay + ah / 2.0];
    let moved = |l: f64| {
        let p = progress(l, LOGO_MOVE, Easing::OutQuint);
        [from[0] + (centre[0] - from[0]) * p, from[1] + (centre[1] - from[1]) * p]
    };
    // The move's transform runs after the tracking until it ends.
    if l < LOGO_MOVE {
        return moved(l);
    }
    let start = moved(LOGO_TRACK_DELAY);
    let l = l.min(push);
    let (_, target) = metadata_frame(meta, viewport, l, push);
    let amount = Easing::InOutExpo.apply(((l - LOGO_TRACK_DELAY) / LOGO_TRACK).clamp(0.0, 1.0)) as f32;
    [start[0] + (target[0] - start[0]) * amount, start[1] + (target[1] - start[1]) * amount]
}

/// The player's transform and alpha `real` ms after it entered: scaled
/// about the screen area's centre.
pub fn player_entry(viewport: HudViewport, push: f64, real: f64) -> Option<(Affine, f32)> {
    if real >= PLAYER_SCALE {
        return None;
    }
    let [x, y, w, h] = area(viewport, push + real, push);
    let scale = CONTENT_SCALE + (1.0 - CONTENT_SCALE) * progress(real, PLAYER_SCALE, Easing::OutQuint);
    let fade = progress(real - PLAYER_FADE_DELAY, PLAYER_FADE, Easing::None);
    let alpha = fade * progress(real, PLAYER_SCALE, Easing::OutQuint);
    let (cx, cy) = viewport.to_screen.apply(x + w / 2.0, y + h / 2.0);
    Some((scaled_about(Affine::IDENTITY, cx, cy, scale), alpha))
}

/// The loader screen at `l` (in front of the background, behind the
/// player once pushed).
#[allow(clippy::too_many_arguments)]
pub fn draw_screen(
    canvas: &mut Canvas<'_>, white: u32, viewport: HudViewport, spec: &SelectSpec, loader: &LoaderSpec,
    assets: &Assets, background: Option<Tex>, l: f64,
) {
    let push = loader.push();
    if l < 0.0 || l >= push + EXIT_WINDOW {
        return;
    }
    let mut pen = Pen { canvas, assets, white };
    let facade = logo_texture_width(spec, assets) * logo_scale(l, push);
    let meta = metadata_layout(&pen, loader, facade);
    let (top_left, _) = metadata_frame(&meta, viewport, l, push);
    let (_, content_alpha) = content_state(l, push);
    let alpha = content_alpha * progress(l - METADATA_DELAY, 500.0, Easing::OutQuint);
    if alpha > 0.0 {
        let (assets, white) = (pen.assets, pen.white);
        pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            draw_metadata(&mut pen, spec, loader, &meta, top_left, background, l);
        });
    }
    let [_, top, _, _] = area(viewport, l, push);
    let side = viewport.to_screen.compose(&Affine::rect(0.0, top, 1.0, 1.0));
    panels::draw(&mut pen, loader, side, viewport.size[0], l, push);
}

fn logo_texture_width(spec: &SelectSpec, assets: &Assets) -> f32 {
    spec.chrome.as_ref().and_then(|c| c.logo.texture).and_then(|i| assets.get(i)).map_or(0.0, |t| t.width)
}

#[allow(clippy::too_many_arguments)]
fn draw_metadata(
    pen: &mut Pen<'_, '_>, spec: &SelectSpec, loader: &LoaderSpec, meta: &Metadata, top_left: Affine,
    background: Option<Tex>, l: f64,
) {
    // The italic Torus faces do not exist; the lookup falls back to the
    // first store with the glyph (Torus Regular).
    pen.text(place(top_left, meta.title[0], meta.title[1]), REGULAR, &loader.title, style(36.0), WHITE, true, None);
    pen.text(place(top_left, meta.artist[0], meta.artist[1]), REGULAR, &loader.artist, style(26.0), WHITE, true, None);
    draw_thumbnail(pen, spec, place(top_left, meta.thumb[0], meta.thumb[1]), background, l);
    pen.text(place(top_left, meta.difficulty[0], meta.difficulty[1]), REGULAR, &loader.difficulty, style(26.0), WHITE, true, None);
    // `StarRatingDisplay` fades in over 300 ms (InQuint) on load.
    let star_alpha = progress(l, 300.0, Easing::InQuint);
    let (assets, white) = (pen.assets, pen.white);
    pen.canvas.tinted([1.0, 1.0, 1.0, star_alpha], |canvas| {
        let mut pen = Pen { canvas, assets, white };
        wedges::star_pill(&mut pen, place(top_left, meta.stars[0], meta.stars[1]), loader.stars);
    });
    // `MetadataLineLabel` (TopRight, 5 right margin, grey 0.8) and
    // `MetadataLineInfo` (5 left margin).
    let grey = [0.8, 0.8, 0.8, 1.0];
    for (row, [label, info]) in [&loader.source, &loader.mapper].into_iter().enumerate() {
        let y = meta.grid[1] + row as f32 * 16.0;
        let label_w = pen.measure(REGULAR, label, style(16.0))[0];
        pen.text(place(top_left, meta.grid[0] + meta.columns[0] - 5.0 - label_w, y), REGULAR, label, style(16.0), grey, true, None);
        pen.text(place(top_left, meta.grid[0] + meta.columns[0] + 5.0, y), REGULAR, info, style(16.0), WHITE, true, None);
    }
    // `ModDisplay`, not hovered: contracted at once (−25 spacing), earlier
    // icons on top.
    let replay = ReplaySpec { mod_background: spec.mod_background, mod_extender: spec.mod_extender, ..Default::default() };
    let mut x = meta.mods[0];
    let xs: Vec<f32> = loader.mods.iter().map(|m| {
        let at = x;
        x += unscaled_icon_width(m) * 0.6 - 25.0;
        at
    }).collect();
    for (m, x) in loader.mods.iter().zip(xs).rev() {
        replay.draw_icon(pen.canvas, pen.assets, top_left.compose(&Affine::rect(x, meta.mods[1], 0.6, 0.6)), m);
    }
}

/// The 300×60 background thumbnail with its `LoadingLayer` (dimmed, boxed
/// spinner of 20).
fn draw_thumbnail(pen: &mut Pen<'_, '_>, spec: &SelectSpec, at: Affine, background: Option<Tex>, l: f64) {
    let frame = rounded(at, 300.0, 60.0, 10.0);
    if let Some(tex) = background {
        let aspect = tex.width / tex.height.max(f32::MIN_POSITIVE);
        let (w, h) = if aspect > 5.0 { (60.0 * aspect, 60.0) } else { (300.0, 300.0 / aspect) };
        let q = Quad::new(tex.slot, at.compose(&Affine::rect((300.0 - w) / 2.0, (60.0 - h) / 2.0, w, h)));
        pen.canvas.push(q.masked(frame.mask()));
    }
    // `LoadingSpinner.PopIn` (0.01 over 50 ms, then in over 500) when the
    // content comes in; `PopOut` when the player has loaded.
    let shown = if l < 50.0 {
        0.01 * (l / 50.0).clamp(0.0, 1.0) as f32
    } else {
        0.01 + 0.99 * progress(l - 50.0, 500.0, Easing::OutQuint)
    };
    let out = l - CONTENT_SCALE_IN;
    let at_hide = 0.01 + 0.99 * progress(CONTENT_SCALE_IN - 50.0, 500.0, Easing::OutQuint);
    let (alpha, scale) = if out < 0.0 {
        (shown, 1.0)
    } else {
        (at_hide * (1.0 - progress(out, 250.0, Easing::OutQuint)), 1.0 + (0.6 - 1.0) * progress(out, 500.0, Easing::OutQuint))
    };
    if alpha <= 0.0 {
        return;
    }
    pen.canvas.masked_rect(&frame, frame.rect, [0.0, 0.0, 0.0, 0.5 * alpha], SpriteBlend::Normal);
    let size = 20.0 * scale;
    let rotation = spinner_rotation(spec, l).to_radians();
    let (s, c) = rotation.sin_cos();
    let centre = place(at, 150.0, 30.0).compose(&Affine { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 });
    let content = rounded(place(centre, -size / 2.0, -size / 2.0), size, size, size / 4.0);
    pen.canvas.masked_rect(&content, content.rect, [0.0, 0.0, 0.0, 0.7 * alpha], SpriteBlend::Normal);
    // The triangles counter-rotate to stay upright.
    let upright = rounded(place(at, 150.0 - size / 2.0, 30.0 - size / 2.0), size, size, size / 4.0);
    let triangles = TrianglesV2 { scale_adjust: 0.4, velocity: 0.8, spawn_ratio: 2.0, ..Default::default() };
    let black = [0.0, 0.0, 0.0, 0.2 * alpha];
    for q in triangles.quads(pen.white, [size, size], upright.to_screen, [black; 4], l) {
        pen.canvas.push(q.masked(content.mask()));
    }
    // `CircleNotch` at 0.6, spinning once per 3150 ms about 0.4963 of its
    // size.
    let icon = size * 0.6;
    let spin = (l.max(0.0) / 3150.0 * std::f64::consts::TAU) as f32;
    let (s, c) = spin.sin_cos();
    let pivot = icon * 0.496_333_33;
    let spun = centre.compose(&Affine { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 });
    chrome::icon(pen, place(spun, -pivot, -pivot), CIRCLE_NOTCH, icon, opacity(WHITE, alpha));
}

/// `LoadingSpinner.onBeat`: +90° per step of at least 600 ms of beats,
/// over the step (InOutQuart), fired a third of a step early; reset when
/// shown.
fn spinner_rotation(spec: &SelectSpec, l: f64) -> f32 {
    let confirm = super::timeline::confirm(spec.rate);
    let mut rotation = 0.0f32;
    let mut target = 0.0f32;
    let mut last: Option<(f64, f64, f32)> = None;
    for (trigger, length) in spec.beat_steps(confirm, confirm + l, 600.0, |step| step / 3.0) {
        let from = match last {
            Some((at, len, from)) => from + (target - from) * Easing::InOutQuart.apply(((trigger - at) / len).clamp(0.0, 1.0)) as f32,
            None => rotation,
        };
        target += 90.0;
        rotation = from;
        last = Some((trigger, length, from));
    }
    match last {
        Some((at, len, from)) => from + (target - from) * Easing::InOutQuart.apply(((confirm + l - at) / len).clamp(0.0, 1.0)) as f32,
        None => rotation,
    }
}

/// The global chrome from song select's confirmation on: the footer's
/// buttons leaving, the legacy back button, the toolbar (hidden by the
/// player) and the logo. `t` is song select's clock.
#[allow(clippy::too_many_arguments)]
pub fn draw_globals(
    canvas: &mut Canvas<'_>, white: u32, viewport: HudViewport, spec: &SelectSpec, loader: &LoaderSpec,
    assets: &Assets, t: f64,
) {
    let Some(chrome) = &spec.chrome else { return };
    let confirm = super::timeline::confirm(spec.rate);
    let l = t - confirm;
    let push = loader.push();
    let mut pen = Pen { canvas, assets, white };
    chrome.draw_footer_exit(&mut pen, viewport, t, l);
    draw_back_button(&mut pen, spec, loader, viewport, t, l, push);
    // The player closes the toolbar.
    if l < push + TOOLBAR_TRANSITION {
        let shift = toolbar_shift(l, push);
        let alpha = 1.0 - progress(l - push, TOOLBAR_TRANSITION, Easing::InQuint);
        let moved = HudViewport { to_screen: viewport.to_screen.compose(&Affine::rect(0.0, shift, 1.0, 1.0)), ..viewport };
        let (assets, white) = (pen.assets, pen.white);
        pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            let mut pen = Pen { canvas, assets, white };
            chrome.draw_toolbar(&mut pen, spec, moved, t);
        });
    }
    // `LogoSuspending`: out over 150 ms.
    let alpha = 1.0 - progress(l - push, CONTENT_OUT / 2.0, Easing::OutQuint);
    if alpha > 0.0 {
        let facade = logo_texture_width(spec, assets) * logo_scale(l, push);
        let meta = metadata_layout(&pen, loader, facade);
        let [x, y] = logo_centre(&meta, viewport, l, push);
        chrome.logo.draw_at(&mut pen, spec, place(viewport.to_screen, x, y), logo_scale(l, push), alpha, t);
    }
}

/// `BackButton` (legacy footer mode, shown for the loader and hidden for
/// the player): a pink `TwoLayerButton`, retracted.
#[allow(clippy::too_many_arguments)]
fn draw_back_button(pen: &mut Pen<'_, '_>, spec: &SelectSpec, loader: &LoaderSpec, viewport: HudViewport, t: f64, l: f64, push: f64) {
    let hidden_x = -BACK_EXTENDED / 2.0;
    let (x, alpha) = if l < push {
        (hidden_x * (1.0 - progress(l, BACK_MOVE, Easing::OutQuint)), progress(l, 150.0, Easing::OutQuint))
    } else {
        let at_push = (hidden_x * (1.0 - progress(push, BACK_MOVE, Easing::OutQuint)), progress(push, 150.0, Easing::OutQuint));
        let p = progress(l - push, BACK_MOVE, Easing::OutQuint);
        (at_push.0 + (hidden_x - at_push.0) * p, at_push.1 * (1.0 - p))
    };
    back_button_at(pen, spec, loader, viewport, t, x, alpha);
}

/// The legacy back button popping in `r` ms after a screen that shows it
/// arrived (the results screen, L4.3).
pub(super) fn draw_back_popping_in(pen: &mut Pen<'_, '_>, spec: &SelectSpec, loader: &LoaderSpec, viewport: HudViewport, t: f64, r: f64) {
    let x = -BACK_EXTENDED / 2.0 * (1.0 - progress(r, BACK_MOVE, Easing::OutQuint));
    back_button_at(pen, spec, loader, viewport, t, x, progress(r, 150.0, Easing::OutQuint));
}

#[allow(clippy::too_many_arguments)]
fn back_button_at(pen: &mut Pen<'_, '_>, spec: &SelectSpec, loader: &LoaderSpec, viewport: HudViewport, t: f64, x: f32, alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let [_, height] = viewport.size;
    // In UI units; the children are counter-sheared about their centres.
    let sheared = Affine::rect(x, height - BACK_HEIGHT, 1.0, 1.0).compose(&Affine { c: -BACK_SHEAR, ..Affine::IDENTITY });
    let ui = viewport.to_screen;
    let pink = hex(0xff66aa);
    let shadow = EdgeEffect {
        kind: EdgeEffectKind::Shadow, colour: [0.0, 0.0, 0.0, 0.2], radius: 2.0, roundness: 0.0, offset: [2.0, 0.0], hollow: false,
    };
    let (assets, white) = (pen.assets, pen.white);
    pen.canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        let mut pen = Pen { canvas, assets, white };
        // c1 (text, 60 wide at the right) behind c2 (icon, 40 at the left).
        let text_layer = Container::new([0.0, 0.0, BACK_WIDTH * 0.6, BACK_HEIGHT], ui.compose(&place(sheared, BACK_WIDTH * 0.4, 0.0)));
        pen.canvas.edge(&text_layer, &shadow, 1.0);
        pen.canvas.masked_rect(&text_layer, text_layer.rect, pink, SpriteBlend::Normal);
        let (cx, cy) = sheared.apply(BACK_WIDTH * 0.7, BACK_HEIGHT / 2.0);
        let [tw, _] = pen.measure(REGULAR, &loader.back, style(16.0));
        pen.text(place(ui, cx - tw / 2.0, cy - 8.0), REGULAR, &loader.back, style(16.0), WHITE, true, None);
        let icon_layer = Container::new([0.0, 0.0, BACK_WIDTH * 0.4, BACK_HEIGHT], ui.compose(&sheared));
        pen.canvas.edge(&icon_layer, &shadow, 1.0);
        pen.canvas.masked_rect(&icon_layer, icon_layer.rect, pink, SpriteBlend::Normal);
        let (ix, iy) = sheared.apply(BACK_WIDTH * 0.2, BACK_HEIGHT / 2.0);
        let size = 25.0 * bounce(spec, t);
        pen.icon(loader.back_icon, place(ui, ix - size / 2.0, iy - size / 2.0), size, WHITE);
    });
}

/// `TwoLayerButton.BouncingIcon`: to 1 − 0.1 × amplitude over the 60 ms
/// early activation, back over two beats (OutQuint).
fn bounce(spec: &SelectSpec, t: f64) -> f32 {
    let Some(chrome) = &spec.chrome else { return 1.0 };
    let mut scale = 1.0f32;
    let mut last: Option<(f64, f64, f32, f32)> = None;
    let value = |(at, length, from, amp): (f64, f64, f32, f32), now: f64| {
        let target = 1.0 - 0.1 * amp;
        if now < at + 60.0 {
            from + (target - from) * Easing::Out.apply(((now - at) / 60.0).clamp(0.0, 1.0)) as f32
        } else {
            target + (1.0 - target) * Easing::OutQuint.apply(((now - at - 60.0) / (length * 2.0)).clamp(0.0, 1.0)) as f32
        }
    };
    for (trigger, length) in spec.beat_steps(0.0, t, 0.0, |_| 60.0) {
        if let Some(previous) = last {
            scale = value(previous, trigger);
        }
        last = Some((trigger, length, scale, (0.4 + chrome.logo.peak(trigger)).min(1.0)));
    }
    last.map_or(1.0, |previous| value(previous, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_waits_for_the_delay_disclaimers_and_debounce() {
        let mut spec = LoaderSpec::default();
        assert_eq!(spec.push(), 2300.0);
        spec.disclaimers.push(Disclaimer::default());
        assert_eq!(spec.push(), 2800.0);
    }

    #[test]
    fn player_fades_in_after_a_quarter_second_and_scales_from_seven_tenths() {
        let viewport = HudViewport::new([1365.0, 768.0]);
        let (_, alpha) = player_entry(viewport, 2300.0, 250.0).unwrap();
        assert_eq!(alpha, 0.0);
        let (xform, alpha) = player_entry(viewport, 2300.0, 500.0).unwrap();
        assert!(alpha > 0.9 && alpha <= 1.0);
        assert!(xform.a > 0.99 && xform.a < 1.0);
        assert!(player_entry(viewport, 2300.0, 750.0).is_none());
    }
}
