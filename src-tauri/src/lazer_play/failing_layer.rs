//! lazer's failing layer: red gradients at the screen's sides as health
//! falls under 20 %
//! (lazer 源码: osu.Game/Screens/Play/HUD/FailingLayer.cs, osu.Game/Screens/Play/HUD/HealthDisplay.cs,
//! osu.Game/Screens/Play/HUDOverlay.cs, osu.Game/Rulesets/Mods/ModNoFail.cs, osu.Game/Graphics/OsuColour.cs).
//!
//! It is the first child of `HUDOverlay` (under the HUD components, not
//! one of the hidden targets) and runs on the game clock: each frame the
//! boxes' alpha moves `ElapsedFrameTime × 0.01` of the way to its target,
//! taken here to its continuous limit (time constant 100 real ms). Mania's
//! health changes only on judgements (`ManiaHealthProcessor` drains
//! nothing), and `PlayInitialIncreaseAnimation` is off, so the target is
//! the health right after the last judgement.

use crate::gpu::SpriteBlend;

use super::{
    hud::{health::event_health, legacy::Frame, HudViewport},
    settings::Settings,
    stage::Canvas,
};

const MAX_ALPHA: f64 = 0.4;
const GRADIENT_SIZE: f32 = 0.2;
const LOW_HEALTH_THRESHOLD: f64 = 0.2;
/// `Lerp(alpha, target, elapsed × 0.01)`: e^(−0.01 t) in the limit.
const RATE: f64 = 0.01;
/// History outside the window carries a weight of e^(−15) or less: it
/// does not move the alpha.
const WINDOW: f64 = 1500.0;
/// `OsuColour.Red` (`#ed1121`).
const RED: [f32; 3] = [237.0 / 255.0, 17.0 / 255.0, 33.0 / 255.0];

fn target(health: f64) -> f64 {
    (MAX_ALPHA * (1.0 - health / LOW_HEALTH_THRESHOLD)).clamp(0.0, MAX_ALPHA)
}

/// The boxes' alpha at real ms `real` from health steps `(real ms, health)`
/// in time order, starting at full health with the boxes hidden.
pub fn alpha(steps: &[(f64, f64)], real: f64) -> f64 {
    let health_at = |r: f64| steps.iter().take_while(|&&(t, _)| t <= r).last().map_or(1.0, |&(_, h)| h);
    let from = (real - WINDOW).max(0.0);
    let mut a = if from > 0.0 { target(health_at(from)) } else { 0.0 };
    let (mut t, mut health) = (from, health_at(from));
    for &(at, next) in steps.iter().filter(|&&(at, _)| at > from && at <= real) {
        a += (target(health) - a) * (1.0 - (-RATE * (at - t)).exp());
        (t, health) = (at, next);
    }
    a + (target(health) - a) * (1.0 - (-RATE * (real - t)).exp())
}

/// Draws the layer; `no_fail` hides it unless the health display is kept.
pub fn draw(canvas: &mut Canvas<'_>, viewport: HudViewport, settings: &Settings, frame: Frame<'_>) {
    // `HealthProcessor is DrainingHealthProcessor` (mania's is), the
    // setting, and `ShowHealthBar`.
    if !settings.fade_playfield_when_health_low || (frame.no_fail && !settings.show_health_display_when_cant_fail) {
        return;
    }
    let mut hp = 1.0;
    let steps: Vec<(f64, f64)> = frame
        .events
        .iter()
        .take_while(|event| f64::from(event.time) <= frame.now)
        .map(|event| {
            hp = event_health(frame, event, hp).0;
            (frame.clock.real(f64::from(event.time)), hp)
        })
        .collect();
    let a = alpha(&steps, frame.clock.real(frame.now)) as f32;
    if a <= 0.0 {
        return;
    }
    let [w, h] = viewport.size;
    let red = [RED[0], RED[1], RED[2], a];
    let clear = [RED[0], RED[1], RED[2], 0.0];
    let width = GRADIENT_SIZE * w;
    canvas.horizontal(viewport.to_screen, [0.0, 0.0, width, h], red, clear, SpriteBlend::Additive);
    canvas.horizontal(viewport.to_screen, [w - width, 0.0, width, h], clear, red, SpriteBlend::Additive);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_eases_towards_the_low_health_target() {
        assert_eq!(target(0.5), 0.0);
        assert!((target(0.1) - 0.2).abs() < 1e-12);
        assert_eq!(target(0.0), 0.4);
        // Health drops to 10 % at 1 s: 100 ms later the alpha is 1 − 1/e
        // of the way to 0.2.
        let steps = [(1000.0, 0.1)];
        assert_eq!(alpha(&steps, 900.0), 0.0);
        assert!((alpha(&steps, 1100.0) - 0.2 * (1.0 - (-1.0f64).exp())).abs() < 1e-9);
        assert!((alpha(&steps, 5000.0) - 0.2).abs() < 1e-6);
    }
}
