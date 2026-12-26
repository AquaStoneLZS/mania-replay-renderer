//! The beatmap background behind lazer's gameplay: filled to the screen,
//! dimmed by the user's level (lighter in break time) and blurred
//! (lazer 源码: osu.Game/Screens/Backgrounds/BackgroundScreenBeatmap.cs,
//! osu.Game/Graphics/Containers/UserDimContainer.cs,
//! osu.Game/Graphics/Backgrounds/Background.cs, osu.Game/Screens/BackgroundScreen.cs,
//! osu.Game/Screens/OsuScreenStack.cs, osu.Game/Graphics/Containers/ParallaxContainer.cs,
//! osu.Game/Screens/Play/Player.cs).
//!
//! The background stack runs on the game clock: its transforms take real
//! milliseconds. After song select and the PlayerLoader the
//! gameplay screen takes the background over from the loader's state
//! (`Entry`); without them it starts in its gameplay state. The cursor is
//! taken to rest at the screen centre, so the parallax only scales.

use crate::framework::{easing::Easing, transforms::{Rgba, Track}};
use crate::gpu::{quad::{Affine, BlurLayer, Quad}, SpriteBlend};

use super::{assets::Tex, beatmap::BreakTracker, hud::HudViewport, settings::Settings, stage::Canvas};

/// `UserDimContainer.BREAK_LIGHTEN_AMOUNT`.
pub const BREAK_LIGHTEN_AMOUNT: f32 = 0.3;
/// `UserDimContainer.BACKGROUND_FADE_DURATION`.
pub const BACKGROUND_FADE_DURATION: f64 = 800.0;
/// `BackgroundScreenBeatmap.USER_BLUR_FACTOR`.
pub const USER_BLUR_FACTOR: f32 = 25.0;
/// `Player.BackgroundParallaxAmount` × `ParallaxContainer.DEFAULT_PARALLAX_AMOUNT`.
const PARALLAX_AMOUNT: f32 = 0.1 * 0.02;
/// `BackgroundScreen.x_movement_amount`.
const X_MOVEMENT_AMOUNT: f32 = 50.0;
/// The texture slot the blurred background is bound to.
pub const BLUR_SLOT: u32 = u32::MAX - 1;

/// `DimmableBackground.DimLevel` in gameplay (`IgnoreUserSettings` off):
/// full dim when a drawn storyboard replaces the background, else the
/// user's level, lightened in break time.
pub fn dim_level(settings: &Settings, break_time: bool, storyboard_replaces: bool) -> f32 {
    if settings.show_storyboard && storyboard_replaces {
        return 1.0;
    }
    let lighten = if settings.lighten_during_breaks && break_time { BREAK_LIGHTEN_AMOUNT } else { 0.0 };
    (settings.dim_level as f32 - lighten).max(0.0)
}

/// `Background.calculateBlurDownscale`.
pub fn blur_downscale(sigma: f32) -> f32 {
    if sigma <= 1.0 {
        return 1.0;
    }
    let scale = -0.18 * (0.004 * sigma).ln();
    // MidpointRounding.AwayFromZero, in steps of 0.2.
    (scale / 0.2).round() * 0.2
}

/// `FillMode.Fill`: the texture's aspect, covering `size`, centred.
fn fill(size: [f32; 2], tex: Tex) -> [f32; 4] {
    let aspect = tex.width / tex.height.max(f32::MIN_POSITIVE);
    let (w, h) = if aspect > size[0] / size[1] { (size[1] * aspect, size[1]) } else { (size[0], size[0] / aspect) };
    [(size[0] - w) / 2.0, (size[1] - h) / 2.0, w, h]
}

/// The PlayerLoader's hand-over to the player (`Player.OnEntering`):
/// from song select's ignored-settings dim (0.1), the loader's 0.8 grey
/// and blur (15, reached long before the push), the user's dim and blur
/// take over in 800 ms (OutQuint), the colour returns to white in 250,
/// and the parallax amount drops from the loader's 1 to the player's 0.1,
/// damped per update (`update_hz`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub update_hz: f64,
}

/// `ParallaxContainer.Update`: each update moves the scale
/// `OutQuint(elapsed / 1000)` of the way to its target.
fn damped(from: f32, to: f32, real: f64, update_hz: f64) -> f32 {
    if real <= 0.0 {
        return from;
    }
    let step = 1000.0 / update_hz.max(1.0);
    let keep = (1.0 - Easing::OutQuint.apply(step / 1000.0)).powf(real / step);
    to + (from - to) * keep as f32
}

/// The background at `now` (chart ms). `video` maps a chart time to real
/// ms since play started; `completed` is when the score completed;
/// `pixel_ratio` is surface px per output (lazer window) px.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    canvas: &mut Canvas<'_>,
    layers: &mut Vec<BlurLayer>,
    tex: Tex,
    viewport: HudViewport,
    pixel_ratio: f32,
    settings: &Settings,
    breaks: &BreakTracker,
    storyboard_replaces: bool,
    play_start: f64,
    now: f64,
    completed: Option<f64>,
    video: &dyn Fn(f64) -> f64,
    entry: Option<Entry>,
) {
    // `UpdateVisuals` on every `IsBreakTime` change: FadeColour to the new
    // grey over 800 ms (OutQuint), from wherever the last fade had got to.
    let grey = |break_time| {
        let g = 1.0 - dim_level(settings, break_time, storyboard_replaces);
        Rgba([g, g, g, 1.0])
    };
    let (initial, changes) = breaks.changes(play_start, now, completed);
    let real = video(now);
    let mut colour = Track::new(grey(initial));
    if entry.is_some() {
        let g = 1.0 - SELECT_DIM;
        colour = Track::new(Rgba([g, g, g, 1.0]));
        colour.push(0.0, BACKGROUND_FADE_DURATION, grey(initial), Easing::OutQuint);
    }
    for (time, break_time) in changes {
        colour.push(video(time), BACKGROUND_FADE_DURATION, grey(break_time), Easing::OutQuint);
    }
    let mut colour = colour.value(real).0;
    let user_sigma = settings.blur_level as f32 * USER_BLUR_FACTOR;
    let user_parallax = PARALLAX_AMOUNT * settings.menu_parallax_scale as f32;
    let (sigma, parallax) = match entry {
        Some(entry) => {
            let brightness = LOADER_GREY + (1.0 - LOADER_GREY) * super::select::timeline::progress(real, 250.0, Easing::None);
            colour = [colour[0] * brightness, colour[1] * brightness, colour[2] * brightness, colour[3]];
            let blur = super::select::timeline::progress(real, BACKGROUND_FADE_DURATION, Easing::OutQuint);
            let loader = 0.02 * settings.menu_parallax_scale as f32;
            let from = super::select::loader::BACKGROUND_BLUR;
            (from + (user_sigma - from) * blur, damped(loader, user_parallax, real, entry.update_hz))
        }
        None => (user_sigma, user_parallax),
    };
    draw_image(canvas, layers, tex, viewport, pixel_ratio, sigma, parallax, colour, BLUR_SLOT);
}

/// `SongSelect.updateBackgroundDim`'s `DimWhenUserSettingsIgnored`.
const SELECT_DIM: f32 = 0.1;
/// `PlayerLoader.BackgroundBrightnessReduction`.
const LOADER_GREY: f32 = 0.8;

/// Song select's use of BackgroundScreenBeatmap, with the user's game dim
/// and blur overridden. Lazer source: osu.Game/Screens/Select/SongSelect.cs
/// and osu.Game/Screens/Backgrounds/BackgroundScreenBeatmap.cs.
///
/// With a PlayerLoader (`loader`: the confirmation time) the background
/// stays after song select leaves: the loader blurs it to 15 in 800 ms
/// (OutQuint) and greys it to 0.8 in 200. Without one it fades out with
/// song select (`alpha`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_select(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, tex: Tex, viewport: HudViewport,
    pixel_ratio: f32, settings: &Settings, t: f64, alpha: f32, loader: Option<f64>,
) {
    let appear = super::select::timeline::progress(t, 500.0, Easing::OutQuint);
    let dim = SELECT_DIM * super::select::timeline::progress(t, BACKGROUND_FADE_DURATION, Easing::OutQuint);
    // FadeColour(White, 250) starts at white when entering directly.
    let mut grey = 1.0 - dim;
    let select_sigma = if settings.select.background_blur { 20.0 } else { 0.0 };
    let (sigma, alpha) = match loader {
        Some(confirm) => {
            let l = t - confirm;
            grey *= 1.0 - (1.0 - LOADER_GREY) * super::select::timeline::progress(l, 200.0, Easing::None);
            let blur = super::select::timeline::progress(l, BACKGROUND_FADE_DURATION, Easing::OutQuint);
            (select_sigma + (super::select::loader::BACKGROUND_BLUR - select_sigma) * blur, 1.0)
        }
        None => (select_sigma, alpha),
    };
    draw_image(canvas, layers, tex, viewport, pixel_ratio, sigma, 0.02 * settings.menu_parallax_scale as f32,
        [grey, grey, grey, appear * alpha], u32::MAX - 4);
}

/// The results screen's background, `r` real ms after the push.
/// The player's `fadeOut` skips the background once the results screen is
/// current. The same beatmap background is reused at its settled break dim
/// (the results push follows completion by 1050 ms); `ResultsScreen`
/// adds a blur of 10 (800 ms, OutQuint) and greys the screen to 0.5 over
/// 250, and the parallax amount returns to the default (damped per update).
/// Lazer source: osu.Game/Screens/Ranking/ResultsScreen.cs (`OnEntering`),
/// osu.Game/Screens/Play/Player.cs (`fadeOut`), osu.Game/Screens/OsuScreen.cs
/// osu.Game/Screens/BackgroundScreenStack.cs (`Push`), and osu-framework
/// osu.Framework/Screens/ScreenStack.cs (the new screen is current before
/// the old one suspends).
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_results(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, tex: Tex, viewport: HudViewport, pixel_ratio: f32,
    settings: &Settings, storyboard_replaces: bool, r: f64, update_hz: f64, layout: super::select::results::ResultsLayout,
) {
    use super::select::timeline::progress;
    let user = 1.0 - dim_level(settings, true, storyboard_replaces);
    // lazer source: osu.Game/Screens/RankingV2/SoloResultsScreenV2.cs
    // keeps the shared beatmap background without Ranking/ResultsScreen's extra fade and blur.
    let extra = if layout == super::select::results::ResultsLayout::Original { r } else { 0.0 };
    let screen = 1.0 - 0.5 * progress(extra, 250.0, Easing::None);
    let g = user * screen;
    let user_sigma = settings.blur_level as f32 * USER_BLUR_FACTOR;
    let sigma = user_sigma + super::select::results::BACKGROUND_BLUR * progress(extra, BACKGROUND_FADE_DURATION, Easing::OutQuint);
    let parallax = damped(PARALLAX_AMOUNT * settings.menu_parallax_scale as f32, 0.02 * settings.menu_parallax_scale as f32, r, update_hz);
    draw_image(canvas, layers, tex, viewport, pixel_ratio, sigma, parallax, [g, g, g, 1.0], BLUR_SLOT);
}

#[allow(clippy::too_many_arguments)]
fn draw_image(
    canvas: &mut Canvas<'_>, layers: &mut Vec<BlurLayer>, tex: Tex, viewport: HudViewport,
    pixel_ratio: f32, sigma: f32, parallax: f32, colour: [f32; 4], slot: u32,
) {
    // BackgroundScreen scales itself by 1 + 100 / width, the parallax
    // container by 1 + |amount|; both about the screen centre.
    let [w, h] = viewport.size;
    let scale = (1.0 + X_MOVEMENT_AMOUNT / w * 2.0) * (1.0 + parallax.abs());
    let around_centre = Affine { a: scale, b: 0.0, c: 0.0, d: scale, tx: w / 2.0 * (1.0 - scale), ty: h / 2.0 * (1.0 - scale) };
    let to_screen = viewport.to_screen.compose(&around_centre);
    let sprite = fill([w, h], tex);

    if sigma == 0.0 {
        canvas.sprite(to_screen, sprite, tex, colour, SpriteBlend::Normal);
        return;
    }
    // `Background.BlurTo`: the sprite moves into a buffered container
    // covering the background (not clipped to the screen), drawn at the
    // dim colour. Sigma is in framebuffer pixels: the screen's, scaled.
    let downscale = blur_downscale(sigma);
    let (x0, y0) = to_screen.apply(0.0, 0.0);
    let (x1, y1) = to_screen.apply(w, h);
    let rect = [x0, y0, x1 - x0, y1 - y0];
    let child = Quad::new(tex.slot, to_screen.compose(&Affine::rect(sprite[0], sprite[1], sprite[2], sprite[3])));
    layers.push(BlurLayer {
        rect,
        scale: downscale,
        sigma: [sigma * downscale * pixel_ratio; 2],
        rotation: 0.0,
        clear: [0.0; 4],
        quads: vec![child],
        slot,
    });
    canvas.push(Quad::new(slot, Affine::rect(rect[0], rect[1], rect[2], rect[3])).colour(colour));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dim_lightens_in_breaks_and_blacks_out_under_a_storyboard() {
        let mut s = Settings { dim_level: 1.0, ..Settings::default() };
        assert_eq!(dim_level(&s, false, false), 1.0);
        assert!((dim_level(&s, true, false) - 0.7).abs() < 1e-6);
        assert_eq!(dim_level(&s, true, true), 1.0);
        s.dim_level = 0.2;
        assert_eq!(dim_level(&s, true, false), 0.0);
        s.lighten_during_breaks = false;
        assert!((dim_level(&s, true, false) - 0.2).abs() < 1e-6);
    }

    #[test]
    fn blur_downscale_steps_in_fifths() {
        assert_eq!(blur_downscale(1.0), 1.0);
        // -0.18 ln(0.1) = 0.414 → 0.4.
        assert!((blur_downscale(25.0) - 0.4).abs() < 1e-6);
        // -0.18 ln(0.016) = 0.744 → 0.8.
        assert!((blur_downscale(4.0) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn results_continue_the_post_completion_background_and_grey_to_half() {
        let tex = Tex { slot: 0, width: 1024.0, height: 768.0 };
        let viewport = HudViewport::new([1920.0, 1080.0]);
        let settings = Settings { dim_level: 1.0, ..Settings::default() };
        let breaks = BreakTracker::new(&[], 0.0);
        let completed = 8000.0;
        let play_at = |now| {
            let (mut out, mut layers) = (Vec::new(), Vec::new());
            draw(&mut Canvas::new(&mut out, 0), &mut layers, tex, viewport, 1.0,
                &settings, &breaks, false, 0.0, now, Some(completed), &|t| t, None);
            out.last().unwrap().colours[0][0]
        };
        assert_eq!(play_at(completed), 0.0);
        assert!((play_at(completed + BACKGROUND_FADE_DURATION) - 0.3).abs() < 1e-6);
        let push = super::super::select::results::RESULTS_DISPLAY_DELAY + super::super::select::results::PREPARE_REPEAT;
        use super::super::select::results::ResultsLayout;
        let results_for = |settings: &Settings, r: f64, layout| {
            let (mut out, mut layers) = (Vec::new(), Vec::new());
            draw_results(&mut Canvas::new(&mut out, 0), &mut layers, tex, viewport, 1.0, settings, false, r, 60.0, layout);
            (out.last().unwrap().colours[0][0], layers.last().map(|l: &BlurLayer| l.sigma[0]))
        };
        let results_at = |s: &Settings, r| results_for(s, r, ResultsLayout::Original);
        for layout in [ResultsLayout::Argon, ResultsLayout::Legacy] {
            assert_eq!(results_for(&settings, 800.0, layout), results_at(&settings, 0.0));
        }
        let (grey, _) = results_at(&settings, 0.0);
        assert!((grey - 0.3).abs() < 1e-6);
        assert_eq!(grey, play_at(completed + push - 1.0));
        let (grey, sigma) = results_at(&settings, 250.0);
        assert!((grey - 0.15).abs() < 1e-6);
        assert!(sigma.is_some_and(|s| s > 0.0 && s < 10.0));
        assert_eq!(results_at(&settings, 800.0).1, Some(10.0 * blur_downscale(10.0)));
        let settings = Settings { lighten_during_breaks: false, ..settings };
        assert_eq!(results_at(&settings, 0.0).0, 0.0);
    }

    #[test]
    fn fill_covers_and_centres() {
        let tex = Tex { slot: 0, width: 1024.0, height: 768.0 };
        // 4:3 under a 16:9 screen: full width, 1365 × 3/4 tall, centred.
        assert_eq!(fill([1365.0, 768.0], tex), [0.0, -127.875, 1365.0, 1023.75]);
    }
}
