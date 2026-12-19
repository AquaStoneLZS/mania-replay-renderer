//! lazer's skip button, over the intro and (while a displayed storyboard
//! outlasts the score) over the outro
//! (lazer 源码: osu.Game/Screens/Play/SkipOverlay.cs, osu.Game/Screens/Play/Player.cs,
//! osu.Game/Screens/Play/GameplayClockContainer.cs, osu.Game/Screens/Play/DimmableStoryboard.cs,
//! osu.Game/Storyboards/Drawables/DrawableStoryboard.cs, osu.Game/Screens/Ranking/AspectContainer.cs,
//! osu.Game/Graphics/OsuColour.cs; osu-framework osu.Framework/Graphics/Containers/VisibilityContainer.cs,
//! osu.Framework/Graphics/Sprites/SpriteIcon.cs, osu.Framework/Utils/Interpolation.cs,
//! osu.Framework/Graphics/Drawable.cs).
//!
//! The overlay is a child of `GameplayClockContainer`'s content, which
//! keeps the game clock: its fades take real ms and only its progress
//! reads the gameplay clock. With the cursor resting at the screen centre
//! (above the button's strip) it is never hovered and no mouse move shows
//! it again, so it fades out a second after it is shown. A skip is a key
//! press (`GlobalAction.SkipCutscene` → `TriggerClick`): the click effects
//! play, the mouse-down/up scaling does not.

use std::f64::consts::LN_2;

use crate::framework::{easing::Easing, text::TextStyle, transforms::{Rgba, Track}};
use crate::gpu::{quad::{Affine, Container}, triangles::TrianglesV2, SpriteBlend};
use crate::intro::Skip;

use super::{assets::{Assets, FontUsage}, hud::HudViewport, settings::Settings, stage::{Canvas, multiply},
    storyboard::StoryboardTimes};

/// `SkipOverlay.fade_time`: the button container's fades.
const FADE_TIME: f64 = 300.0;
/// `FadeContainer.TriggerShow`: hidden this long after being shown.
const HIDE_DELAY: f64 = 1000.0;
/// `FadeContainer` hidden: `FadeOut(1000, OutExpo)`.
const FADE_OUT: f64 = 1000.0;
/// `RemainingTimeBox`: `DampContinuously(…, 40, …)`.
const BAR_HALF_TIME: f64 = 40.0;
/// `Button.sampleConfirm`, from lazer's samples.
pub const CONFIRM_SAMPLE: &str = "UI/submit-select";
/// `MasterGameplayClockContainer.MINIMUM_SKIP_TIME`.
const MINIMUM_SKIP_TIME: f64 = 1000.0;
/// `OsuColour.Orange3` (`#cca633`).
const ORANGE3: [f32; 4] = [204.0 / 255.0, 166.0 / 255.0, 51.0 / 255.0, 1.0];
/// The overlay: full width, 100 high, centred at 70 % of the height.
const HEIGHT: f32 = 100.0;
const Y: f32 = 0.7;
/// The `AspectContainer`: 0.6 of the height, square, corner radius 15.
const BUTTON: f32 = 0.6 * HEIGHT;
const CORNER_RADIUS: f32 = 15.0;
const ICON: f32 = 15.0;
/// `SpriteIcon` shadow defaults.
const ICON_SHADOW: [f32; 4] = [0.0, 0.0, 0.0, 0.2];
const ICON_SHADOW_OFFSET: f32 = 2.0;
const TEXT_SIZE: f32 = 12.0;
const BAR_HEIGHT: f32 = 5.0;

/// The gameplay clock against the real ms since play started, with the
/// intro skip's jump (`MasterGameplayClockContainer.Skip` seeks).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayClock {
    pub start: f64,
    pub rate: f64,
    pub skip: Option<Skip>,
}

impl PlayClock {
    /// Real ms at chart `time`; times inside the cut map to the click.
    pub fn real(&self, time: f64) -> f64 {
        Skip::video_elapsed(self.skip, time, self.start, self.rate)
    }

    /// Chart ms at real ms `real` (the landing side at the click).
    pub fn chart(&self, real: f64) -> f64 {
        match self.jump() {
            Some((click, land)) if real >= self.real(click) => land + (real - self.real(click)) * self.rate,
            _ => self.start + real * self.rate,
        }
    }

    fn jump(&self) -> Option<(f64, f64)> {
        self.skip.and_then(|s| s.jump)
    }
}

/// One `SkipOverlay`'s timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkipOverlay {
    /// `displayTime`: the gameplay clock when it loaded (play start).
    display: f64,
    /// `fadeOutBeginTime`: its start time − `MINIMUM_SKIP_TIME`.
    fade_out_begin: f64,
    /// Real ms it was shown and first updated.
    shown: f64,
    /// Real ms of the skip press.
    click: Option<f64>,
}

impl SkipOverlay {
    /// The intro overlay, from play start to `GameplayStartTime − 1000`;
    /// expired at load when nothing lies between.
    pub fn intro(start: f64, gameplay_start: f64, clock: &PlayClock) -> Option<Self> {
        let fade_out_begin = gameplay_start - MINIMUM_SKIP_TIME;
        (fade_out_begin > start).then(|| SkipOverlay {
            display: start,
            fade_out_begin,
            shown: 0.0,
            click: clock.jump().map(|(click, _)| clock.real(click)),
        })
    }

    /// The outro overlay (`Storyboard.LatestEventTime`), loaded at play
    /// start with alpha 0 and shown when the score completes while the
    /// storyboard is displayed and still running. A hidden drawable does
    /// not update, so its bar and button container start from their load
    /// state then. Nobody presses it: results wait for the storyboard.
    pub fn outro(
        storyboard: &StoryboardTimes, settings: &Settings, start: f64, completed: Option<f64>, clock: &PlayClock,
    ) -> Option<Self> {
        let latest = storyboard.latest_event?;
        let completed = completed?;
        // `DimmableStoryboard.ContentDisplayed` and `HasStoryboardEnded`,
        // read when `HasCompleted` fires: the break tracker (which counts
        // completion as break time) updates after the ruleset in that
        // frame, so the dim is still the gameplay one.
        let displayed = settings.show_storyboard && (settings.dim_level < 1.0 || storyboard.always_present);
        let fade_out_begin = latest - MINIMUM_SKIP_TIME;
        (displayed && completed < latest && fade_out_begin > start).then(|| SkipOverlay {
            display: start,
            fade_out_begin,
            shown: clock.real(completed),
            click: None,
        })
    }

    fn progress(&self, chart: f64) -> f64 {
        (1.0 - (chart - self.display) / (self.fade_out_begin - self.display)).max(0.0)
    }

    /// Real ms the progress reaches zero (`inSkipPeriod` turns false).
    fn zero(&self, clock: &PlayClock) -> f64 {
        clock.real(self.fade_out_begin)
    }

    /// `ButtonContainer`: hidden at load (`PopOut` finished), then visible
    /// while in the skip period, fading 300 ms each way.
    pub fn button_alpha(&self, clock: &PlayClock, real: f64) -> f32 {
        let mut track = Track::new(0.0f32);
        let zero = self.zero(clock);
        if zero > self.shown {
            track.push(self.shown, FADE_TIME, 1.0, Easing::None);
            track.push(zero, FADE_TIME, 0.0, Easing::None);
        }
        track.value(real)
    }

    /// `FadeContainer`: visible when shown, hidden a second later.
    pub fn content_alpha(&self, real: f64) -> f32 {
        let mut track = Track::new(1.0f32);
        track.push(self.shown + HIDE_DELAY, FADE_OUT, 0.0, Easing::OutExpo);
        track.value(real)
    }

    /// `RemainingTimeBox.Width`: 1 from load, damped towards the progress
    /// with a 40 ms half-life each frame; taken to its continuous limit
    /// (y' = (p − y)/τ, τ = 40/ln 2) over the piecewise-linear progress.
    pub fn bar(&self, clock: &PlayClock, real: f64) -> f32 {
        if real <= self.shown {
            return 1.0;
        }
        let tau = BAR_HALF_TIME / LN_2;
        let zero = self.zero(clock);
        let mut knots: Vec<f64> = [self.click, Some(zero)]
            .into_iter()
            .flatten()
            .filter(|&k| k > self.shown && k < real)
            .collect();
        knots.sort_by(f64::total_cmp);
        knots.push(real);
        let slope = -clock.rate / (self.fade_out_begin - self.display);
        let (mut a, mut y) = (self.shown, 1.0);
        for b in knots {
            let (p, s) = if a >= zero { (0.0, 0.0) } else { (self.progress(clock.chart(a)), slope) };
            let dt = b - a;
            y = p + s * dt - s * tau + (y - p + s * tau) * (-dt / tau).exp();
            a = b;
        }
        y.clamp(0.0, 1.0) as f32
    }

    /// `Button.OnClick`: the box flashes white over 500 ms (OutQuint).
    pub fn box_colour(&self, real: f64) -> [f32; 4] {
        let mut track = Track::new(Rgba(ORANGE3));
        if let Some(click) = self.click {
            track.push(click, 0.0, Rgba([1.0; 4]), Easing::None);
            track.push(click, 500.0, Rgba(ORANGE3), Easing::OutQuint);
        }
        track.value(real).0
    }

    /// `Button.OnClick`: the aspect container scales to 1.2 over 2 s.
    pub fn scale(&self, real: f64) -> f32 {
        let mut track = Track::new(1.0f32);
        if let Some(click) = self.click {
            track.push(click, 2000.0, 1.2, Easing::OutQuint);
        }
        track.value(real)
    }

    /// Draws the overlay at real ms `real`.
    pub fn draw(&self, canvas: &mut Canvas<'_>, viewport: HudViewport, assets: &Assets, clock: &PlayClock, real: f64) {
        if real < self.shown {
            return;
        }
        let alpha = self.button_alpha(clock, real) * self.content_alpha(real);
        if alpha <= 0.0 {
            return;
        }
        let [width, height] = viewport.size;
        let strip = viewport.to_screen.compose(&Affine::rect(0.0, Y * height - HEIGHT / 2.0, 1.0, 1.0));
        let white = canvas.white;
        canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            // `Button.background`.
            canvas.rect(strip, [0.0, 0.0, width, HEIGHT], [0.0, 0.0, 0.0, 0.2], SpriteBlend::Normal);

            let scale = self.scale(real);
            let size = BUTTON * scale;
            let aspect = strip.compose(&Affine::rect((width - size) / 2.0, (HEIGHT - size) / 2.0, scale, scale));
            let mut mask = Container::new([0.0, 0.0, BUTTON, BUTTON], aspect);
            mask.corner_radius = CORNER_RADIUS;
            canvas.masked_rect(&mask, [0.0, 0.0, BUTTON, BUTTON], self.box_colour(real), SpriteBlend::Normal);
            // `TrianglesV2`, coloured `GradientVertical(Orange3.Lighten(0.2), Orange3)`.
            let (top, bottom) = (multiply(ORANGE3, 1.2), ORANGE3);
            let triangles = TrianglesV2::default().quads(white, [BUTTON, BUTTON], aspect, [top, bottom, top, bottom], real);
            for quad in triangles {
                canvas.push(quad.masked(mask.mask()));
            }

            // Three 15 px chevrons, centred at 40 % of the button.
            if let Some(font) = &assets.awesome_solid {
                let glyph = font.font.glyph(super::hud::bar_error::CHEVRON_RIGHT);
                let page = glyph.and_then(|g| font.pages.get(usize::from(g.page)).copied().flatten());
                if let (Some(glyph), Some(tex)) = (glyph, page) {
                    let (w, h) = (f32::from(glyph.width), f32::from(glyph.height));
                    let fit = (ICON / w).min(ICON / h);
                    let (dw, dh) = (w * fit, h * fit);
                    let uv = [
                        f32::from(glyph.x) / tex.width, f32::from(glyph.y) / tex.height,
                        (f32::from(glyph.x) + w) / tex.width, (f32::from(glyph.y) + h) / tex.height,
                    ];
                    let left = BUTTON / 2.0 - 1.5 * ICON;
                    let top = 0.4 * BUTTON - ICON / 2.0;
                    for i in 0..3 {
                        let x = left + i as f32 * ICON + (ICON - dw) / 2.0;
                        let y = top + (ICON - dh) / 2.0;
                        for (offset, colour) in [(ICON_SHADOW_OFFSET, ICON_SHADOW), (0.0, [1.0; 4])] {
                            let q = crate::gpu::quad::Quad::new(tex.slot, aspect.compose(&Affine::rect(x, y + offset, dw, dh)));
                            canvas.push(crate::gpu::quad::Quad { uv, ..q.colour(colour).masked(mask.mask()) });
                        }
                    }
                }
            }

            // "SKIP", Torus Bold 12, centred at 70 % (OsuSpriteText's shadow).
            let usage = FontUsage::torus("Bold");
            let style = TextStyle { size: TEXT_SIZE, ..Default::default() };
            let [tw, th] = assets.layout_text(usage, "SKIP", style).bounds;
            let at = aspect.compose(&Affine::rect(BUTTON / 2.0 - tw / 2.0, 0.7 * BUTTON - th / 2.0, 1.0, 1.0));
            let mut text = Vec::new();
            let mut layer = Canvas::new(&mut text, white);
            let shadow = at.compose(&Affine::rect(0.0, 0.06 * TEXT_SIZE, 1.0, 1.0));
            assets.draw_lazer_text(&mut layer, usage, shadow, "SKIP", style, [0.0, 0.0, 0.0, 0.2], SpriteBlend::Normal);
            assets.draw_lazer_text(&mut layer, usage, at, "SKIP", style, [1.0; 4], SpriteBlend::Normal);
            for quad in text {
                canvas.push(quad.masked(mask.mask()));
            }

            // `RemainingTimeBox`: a circle 5 high, bottom-centred.
            let bar = self.bar(clock, real) * width;
            if bar > 0.0 {
                let mut circle = Container::new([0.0, 0.0, bar, BAR_HEIGHT],
                    strip.compose(&Affine::rect((width - bar) / 2.0, HEIGHT - BAR_HEIGHT, 1.0, 1.0)));
                circle.corner_radius = bar.min(BAR_HEIGHT) / 2.0;
                canvas.masked_rect(&circle, [0.0, 0.0, bar, BAR_HEIGHT], ORANGE3, SpriteBlend::Normal);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(jump: Option<(f64, f64)>) -> PlayClock {
        PlayClock { start: 0.0, rate: 1.0, skip: Some(Skip { target_ms: 27_000.0, jump }) }
    }

    #[test]
    fn button_fades_in_then_out_a_second_after_showing() {
        let clock = clock(None);
        let overlay = SkipOverlay::intro(0.0, 28_000.0, &clock).unwrap();
        assert_eq!(overlay.button_alpha(&clock, 0.0), 0.0);
        assert_eq!(overlay.button_alpha(&clock, 150.0), 0.5);
        assert_eq!(overlay.button_alpha(&clock, 300.0), 1.0);
        assert_eq!(overlay.content_alpha(1000.0), 1.0);
        // OutExpo: 1 − 2^(−10 t); half way after a tenth.
        assert!((overlay.content_alpha(1100.0) - 0.5).abs() < 1e-3);
        assert_eq!(overlay.content_alpha(2000.0), 0.0);
        // The button container fades once the target is reached.
        assert_eq!(overlay.button_alpha(&clock, 27_150.0), 0.5);
    }

    #[test]
    fn bar_lags_the_progress_and_decays_after_a_skip() {
        let plain = clock(None);
        let overlay = SkipOverlay::intro(0.0, 28_000.0, &plain).unwrap();
        // Steady lag of slope × τ behind 1 − t / 27 000.
        let tau = 40.0 / LN_2;
        let expected = 1.0 - (13_500.0 - tau) / 27_000.0;
        assert!((f64::from(overlay.bar(&plain, 13_500.0)) - expected).abs() < 1e-6);
        let skipped = clock(Some((1000.0, 27_000.0)));
        let overlay = SkipOverlay::intro(0.0, 28_000.0, &skipped).unwrap();
        let at_click = f64::from(overlay.bar(&skipped, 1000.0));
        // Half-life 40 ms towards zero after the jump.
        assert!((f64::from(overlay.bar(&skipped, 1040.0)) - at_click / 2.0).abs() < 1e-5);
        assert_eq!(overlay.button_alpha(&skipped, 1150.0), 0.5);
        assert_eq!(overlay.box_colour(1000.0), [1.0; 4]);
        assert_eq!(overlay.box_colour(1500.0), ORANGE3);
        assert!((overlay.scale(3000.0) - 1.2).abs() < 1e-6);
    }

    #[test]
    fn nothing_to_skip_expires_at_load() {
        assert_eq!(SkipOverlay::intro(0.0, 1000.0, &clock(None)), None);
    }

    #[test]
    fn outro_shows_only_for_a_displayed_running_storyboard() {
        let mut settings = Settings::default();
        settings.show_storyboard = true;
        settings.dim_level = 1.0;
        let clock = PlayClock { start: 0.0, rate: 1.0, skip: None };
        let mut sb = StoryboardTimes { latest_event: Some(90_000.0), ..StoryboardTimes::default() };
        // Fully dimmed and nothing that must stay present: not displayed.
        assert_eq!(SkipOverlay::outro(&sb, &settings, 0.0, Some(60_000.0), &clock), None);
        sb.always_present = true;
        let overlay = SkipOverlay::outro(&sb, &settings, 0.0, Some(60_000.0), &clock).unwrap();
        // Shown at completion; the bar starts from its load width.
        assert_eq!(overlay.bar(&clock, 60_000.0), 1.0);
        assert_eq!(overlay.button_alpha(&clock, 60_150.0), 0.5);
        // The storyboard already ended: no overlay.
        assert_eq!(SkipOverlay::outro(&sb, &settings, 0.0, Some(95_000.0), &clock), None);
    }
}
