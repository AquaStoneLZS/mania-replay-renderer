//! Lazer source: osu.Game/Screens/Play/HUD/ArgonHealthDisplay.cs and
//! ArgonHealthDisplayParts/ArgonHealthDisplay{Bar,Background}.cs.
//! Path coverage is authored locally in gpu/quad.rs.

use serde_json::{Map, Value};

use crate::{
    framework::{easing::Easing, transforms::{Rgba, Track}},
    gpu::{SpriteBlend, quad::{Affine, Quad, Shape}},
    lazer_play::stage::{self, Canvas},
};

use super::{HudViewport, Placement, health, legacy::{Frame, Roll}};

const MAIN_COLOUR: [f32; 4] = [1.0; 4];
const GLOW_COLOUR: [f32; 4] = [126.0 / 255.0, 215.0 / 255.0, 253.0 / 255.0, 0.5];
const DAMAGE_START: [f32; 4] = [1.0, 147.0 / 255.0, 147.0 / 255.0, 1.0];
const DAMAGE_END: [f32; 4] = [1.0, 93.0 / 255.0, 93.0 / 255.0, 1.0];

struct State {
    main: f64,
    glow: f64,
    main_alpha: f64,
    glow_alpha: f64,
    bar_colour: Track<Rgba>,
    glow_colour: Track<Rgba>,
}

impl State {
    fn change_colours(&mut self, time: f64) {
        self.bar_colour = Track::new(self.bar_colour.value(time));
        self.glow_colour = Track::new(self.glow_colour.value(time));
    }
}

/// Lazer source: osu.Framework/Utils/Interpolation.cs, DampContinuously.
fn damp(value: f64, target: f64, retention: f64) -> f64 {
    target + (value - target) * retention
}

/// Re-run the source's update and scheduler on the approved fixed
/// reference clock. dt is converted from real milliseconds to chart
/// milliseconds because HealthDisplay is under GameplayClockContainer.
fn sample(frame: Frame<'_>) -> State {
    let mut state = State {
        main: 0.0, glow: 0.0, main_alpha: 1.0, glow_alpha: 1.0,
        bar_colour: Track::new(Rgba(MAIN_COLOUR)), glow_colour: Track::new(Rgba(GLOW_COLOUR)),
    };
    let step = 1000.0 / 60.0 * f64::from(frame.rate);
    let steps = ((frame.now - frame.play_start) / step).floor().max(0.0) as usize;
    let value_retention = 0.5_f64.powf(step / 50.0);
    let alpha_retention = 0.5_f64.powf(step / 40.0);
    let mut events = frame.events.iter().peekable();
    let mut hp = 1.0;
    let mut last_hp = 0.0;
    let mut startup = true;
    let mut startup_pulse = 1;
    let mut pending_damage = false;
    let mut miss_until: Option<f64> = None;
    let mut main_motion: Option<(f64, Roll)> = None;
    let mut glow_motion: Option<(f64, Roll)> = None;
    for tick in 0..=steps {
        let elapsed = tick as f64 * step;
        let time = frame.play_start + elapsed;
        let mut flash = false;
        while let Some(event) = events.peek().filter(|event| f64::from(event.time) <= time) {
            let (next, hit) = health::event_health(frame, event, hp);
            pending_damage |= next < hp && !hit;
            hp = next;
            flash |= hit;
            events.next();
        }
        if startup && elapsed >= f64::from(startup_pulse) * 150.0 {
            startup_pulse += 1;
            flash = true;
        }
        if startup && (hp != 1.0 || startup_pulse > 20) {
            main_motion = Some((time + 500.0, Roll::between(time, 500.0, state.main, hp)));
            glow_motion = Some((time + 250.0, Roll::between(time, 250.0, state.glow, hp)));
            startup = false;
        }
        let value = if startup { ((elapsed - 150.0) * (0.05 / 150.0)).clamp(0.0, 1.0) } else { hp };
        if let Some((end, roll)) = main_motion {
            state.main = roll.at(time, Easing::OutQuint);
            if time >= end {
                main_motion = None;
            }
        }
        if let Some((end, roll)) = glow_motion {
            state.glow = roll.at(time, Easing::OutQuint);
            if time >= end {
                glow_motion = None;
            }
        }

        let health_changed = (last_hp - value).abs() >= 0.001;
        if miss_until.is_some_and(|end| time >= end) || (health_changed && value >= state.glow && miss_until.is_some()) {
            if miss_until.is_some_and(|end| time >= end) {
                glow_motion = Some((time + 300.0, Roll::between(time, 300.0, state.glow, value)));
            }
            miss_until = None;
            if value > 0.0 {
                state.change_colours(time);
                state.bar_colour.push(time, 300.0, Rgba(MAIN_COLOUR), Easing::In);
                state.glow_colour.push(time, 300.0, Rgba(GLOW_COLOUR), Easing::In);
            }
        }
        if health_changed {
            last_hp = value;
            if pending_damage {
                miss_until = Some(time + 500.0);
                pending_damage = false;
                state.change_colours(time);
                state.bar_colour.push(time, 100.0, Rgba(DAMAGE_START), Easing::OutQuint);
                state.bar_colour.then(800.0, Rgba(DAMAGE_END), Easing::OutQuint);
                let damage_glow = [253.0 / 255.0, 0.0, 0.0, 1.0];
                state.glow_colour.push(time, 0.0, Rgba(stage::lighten(damage_glow, 0.2)), Easing::None);
                state.glow_colour.push(time, 800.0, Rgba(damage_glow), Easing::OutQuint);
            }
        }
        if flash && miss_until.is_none() {
            state.glow_colour = Track::new(state.glow_colour.value(time));
            state.glow_colour.push(time, 30.0, Rgba(MAIN_COLOUR), Easing::OutQuint);
            state.glow_colour.then(300.0, Rgba(GLOW_COLOUR), Easing::OutQuint);
        }
        if tick > 0 {
            state.main = damp(state.main, value, value_retention);
            if miss_until.is_none() {
                state.glow = damp(state.glow, value, value_retention);
            }
            state.main_alpha = damp(state.main_alpha, if value > 0.0 { 1.0 } else { 0.0 }, alpha_retention);
            state.glow_alpha = damp(state.glow_alpha, if state.glow > 0.0 { 1.0 } else { 0.0 }, alpha_retention);
        }
    }
    state
}

pub(super) fn draw(
    canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement,
    frame: Frame<'_>, settings: Option<&Map<String, Value>>,
) {
    let value = |name| settings.and_then(|settings| settings.get(name));
    let is_relative = value("UseRelativeSize").and_then(Value::as_bool).unwrap_or(settings.is_some());
    let raw_width = placement.width.filter(|&w| w != 0.0).unwrap_or(0.98);
    let width = (if is_relative { raw_width * viewport.size[0] } else { raw_width }).max(20.0);
    let height = 20.0 + value("BarHeight").and_then(Value::as_f64)
        .unwrap_or(if settings.is_some() { 20.0 } else { 30.0 }).clamp(0.0, 64.0).round() as f32;
    let size = [width, height];
    let placement = placement.closest_anchor_origin(viewport.size, size);
    let transform = viewport.to_screen.compose(&placement.transform(viewport.size, size));
    let state = sample(frame);
    let ranges = [
        [0.0, 1.0],
        [state.main as f32, state.main.max(state.glow) as f32],
        [0.0, state.main as f32],
    ];
    let colours = [
        [0.08, 0.13, 0.16, 0.8],
        stage::fade(state.bar_colour.value(frame.now).0, state.glow_alpha as f32),
        stage::fade(MAIN_COLOUR, state.main_alpha as f32),
    ];
    let glows = [
        [0.1, 0.21, 0.26, 0.26],
        stage::fade(state.glow_colour.value(frame.now).0, state.glow_alpha as f32),
        stage::fade(GLOW_COLOUR, state.main_alpha as f32),
    ];
    let pixel = 0.5 / transform.scale().1;
    for i in 0..3 {
        let padding = if i == 1 { 30.0 } else { 0.0 };
        let quad = Affine::rect(-padding, -padding, width + padding * 2.0, height + padding * 2.0);
        let shape = Shape::ArgonBar {
            size, range: ranges[i], radius: 10.0 + padding, padding, antialias: pixel, glow: glows[i],
            inner_radius: if i == 0 { 8.0 } else { 4.0 },
        };
        let blend = if i == 0 { SpriteBlend::Normal } else { SpriteBlend::Additive };
        let draw = Quad::new(canvas.white, transform.compose(&quad)).colour(colours[i]);
        canvas.push(Quad { shape, blend, ..draw });
    }
}

#[cfg(test)]
mod tests {
    use super::damp;

    #[test]
    fn source_damping_reaches_half_after_one_half_time() {
        let retention = 0.5_f64.powf(25.0 / 50.0);
        let first = damp(0.0, 1.0, retention);
        assert!((damp(first, 1.0, retention) - 0.5).abs() < 1e-12);
    }
}
