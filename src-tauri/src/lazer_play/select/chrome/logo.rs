//! Lazer source: osu.Game/Screens/Menu/OsuLogo.cs,
//! LogoVisualisation.cs, MenuLogoVisualisation.cs and
//! osu.Game/Screens/Select/SongSelect.cs (LogoArriving).

use super::{Pen, easing, place, rounded};
use crate::{
    framework::easing::Easing,
    gpu::{SpriteBlend, quad::{Affine, Quad}, triangles::TrianglesV2},
    lazer_play::{hud::HudViewport, select::{SelectSpec, colours::{WHITE, hex, opacity}}},
};
use serde::{Deserialize, Serialize};

/// osu-framework Audio/Track/ChannelAmplitudes.cs.
pub const SPECTRUM_BINS: usize = 256;
pub const SPECTRUM_TICK: f64 = 50.0;
const BARS: usize = 200;
const ROUNDS: usize = 5;
const ADVANCE_BINS: usize = 5;
const BAR_LENGTH: f32 = 600.0;
const DECAY: f64 = 0.0024;
const SIZE_ADJUST: f32 = 0.94;
const EARLY: f64 = 60.0;
const ARRIVE: f64 = 240.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpectrumFrame {
    pub peak: f32,
    pub bins: Vec<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Logo {
    pub texture: Option<usize>,
    pub spectra: Vec<SpectrumFrame>,
    pub kiai: Vec<(f64, bool)>,
}

impl Logo {
    fn kiai_at(&self, time: f64) -> bool {
        self.kiai.iter().rev().find(|p| p.0 <= time).is_some_and(|p| p.1)
    }

    pub(in crate::lazer_play::select) fn peak(&self, t: f64) -> f32 {
        let index = (t.max(0.0) / SPECTRUM_TICK) as usize;
        self.spectra.get(index).or_else(|| self.spectra.last()).map_or(0.0, |f| f.peak)
    }

    fn bars(&self, spec: &SelectSpec, t: f64) -> [f32; BARS] {
        let mut bars = [0.0f32; BARS];
        // The repeating scheduler's first sample is at 50 ms. Evaluate
        // every previous sample at t, decaying at the existing 60 Hz
        // scene step; max distributes over the monotone decay.
        let step = super::super::carousel::STEP_MS;
        for (i, sample) in self.spectra.iter().enumerate().skip(1) {
            let elapsed = i as f64 * SPECTRUM_TICK;
            if elapsed > t {
                break;
            }
            let delta = t - elapsed;
            let full = (delta / step).floor();
            let remainder = delta - full * step;
            let decay = ((1.0 - DECAY * step).powf(full) * (1.0 - DECAY * remainder)) as f32;
            let kiai = if self.kiai_at(spec.track_time(elapsed)) { 1.0 } else { 0.5 };
            for (j, bar) in bars.iter_mut().enumerate() {
                let bin = (j + (i - 1) * ADVANCE_BINS) % BARS;
                let peak = sample.bins.get(bin).copied().unwrap_or_default() * kiai;
                *bar = bar.max(((peak + 0.03) * decay - 0.03).max(0.0));
            }
        }
        bars
    }

    fn beat_motion(&self, spec: &SelectSpec, t: f64) -> (f32, f32, f32, f32) {
        let (mut scale, mut flash, mut bars_alpha, mut velocity) = (1.0, 0.0, 0.5, 1.0);
        let mut previous: Option<(f64, f64, f32, bool)> = None;
        let mut source_scale = 1.0;
        let interpolate = |initial: f32, elapsed: f64, length: f64, strength: f32| {
            let target = 1.0 - 0.02 * strength;
            if elapsed < EARLY {
                initial + (target - initial) * easing(elapsed, EARLY, Easing::Out)
            } else {
                target + (1.0 - target) * easing(elapsed - EARLY, length * 2.0, Easing::OutQuint)
            }
        };
        for (i, &(time, beat_length, _)) in spec.timing.iter().enumerate() {
            if beat_length <= 0.0 || !beat_length.is_finite() {
                continue;
            }
            let end = spec.timing.get(i + 1).map_or(f64::INFINITY, |p| p.0);
            let start_track = spec.track_time(0.0);
            let mut beat = (((start_track + EARLY - time) / beat_length).floor() as i64).max(0);
            loop {
                let boundary = time + beat as f64 * beat_length;
                let trigger = ((boundary - EARLY - start_track) / spec.rate).max(0.0);
                if boundary >= end || trigger > t {
                    break;
                }
                if let Some((at, length, strength, _)) = previous {
                    source_scale = interpolate(source_scale, trigger - at, length, strength);
                }
                let strength = (0.4 + self.peak(trigger)).min(1.0);
                let kiai = self.kiai_at(boundary);
                let after = t - trigger - EARLY;
                if after >= 0.0 {
                    velocity += strength * if kiai { 6.0 } else { 3.0 } * 0.995_f32.powf(after as f32);
                }
                previous = Some((trigger, beat_length, strength, kiai));
                beat += 1;
            }
        }
        if let Some((now, period, strength, kiai)) = previous {
            let elapsed = t - now;
            scale = interpolate(source_scale, elapsed, period, strength);
            if kiai {
                let peak = easing(elapsed, EARLY, Easing::Out);
                let settle = 1.0 - easing(elapsed - EARLY, period, Easing::None);
                flash = 0.2 * strength * peak * settle;
                bars_alpha += (0.5 * 1.8 * strength - 0.5) * peak * settle;
            }
        }
        let amplitude = 1.0 - (self.peak(t) - 0.4).max(0.0) * 0.04;
        (scale * amplitude, flash, bars_alpha, velocity)
    }

    pub(super) fn draw(&self, pen: &mut Pen<'_, '_>, spec: &SelectSpec, viewport: HudViewport, footer_y: f32, t: f64) {
        let alpha = easing(t, ARRIVE, Easing::OutQuint);
        // ScreenFooter's LogoFacade is bottom-right at (-76, -36).
        let [width, height] = viewport.size;
        let centre = place(viewport.to_screen, width - super::LOGO_FACADE[0], height - super::LOGO_FACADE[1] + footer_y);
        self.draw_at(pen, spec, centre, 0.2 + (0.4 - 0.2) * alpha, alpha, t);
    }

    /// The logo centred at `centre` at `scale` (`OsuLogo.Scale`) and
    /// `alpha`; the beat motion and visualiser follow the track at `t`.
    pub(in crate::lazer_play::select) fn draw_at(
        &self, pen: &mut Pen<'_, '_>, spec: &SelectSpec, centre: Affine, scale: f32, alpha: f32, t: f64,
    ) {
        let Some(texture) = self.texture.and_then(|i| pen.assets.get(i)) else { return };
        if alpha <= 0.0 {
            return;
        }
        let (beat_scale, flash, bars_alpha, velocity) = self.beat_motion(spec, t);
        let scale = scale * beat_scale;
        let origin = centre.compose(&Affine::rect(0.0, 0.0, scale, scale));
        let radius = texture.width * SIZE_ADJUST / 2.0;
        let bar_half_width = radius * (2.0 * (1.0 - (std::f32::consts::TAU / BARS as f32).cos())).sqrt() / 2.0;
        let tint = opacity(WHITE, bars_alpha * alpha * 0.2);
        for (i, amplitude) in self.bars(spec, t).into_iter().enumerate() {
            if amplitude < 1.0 / BAR_LENGTH {
                continue;
            }
            let length = amplitude * BAR_LENGTH;
            for rotation in 0..ROUNDS {
                let angle = std::f32::consts::TAU * (i as f32 / BARS as f32 + rotation as f32 / ROUNDS as f32);
                let (s, c) = angle.sin_cos();
                let rect = Affine {
                    a: -s * 2.0 * bar_half_width, b: c * 2.0 * bar_half_width, c: c * length, d: s * length,
                    tx: radius * c + s * bar_half_width, ty: radius * s - c * bar_half_width,
                };
                let q = Quad::new(pen.white, origin.compose(&rect)).colour(tint);
                pen.canvas.push(Quad { blend: SpriteBlend::Additive, ..q });
            }
        }
        let circle = rounded(place(origin, -radius, -radius), radius * 2.0, radius * 2.0, radius);
        let base = Quad::new(pen.white, circle.to_screen.compose(&Affine::rect(0.0, 0.0, radius * 2.0, radius * 2.0)));
        pen.canvas.push(base.gradient_vertical(opacity(hex(0xff66ab), alpha), opacity(hex(0xcc5289), alpha)).masked(circle.mask()));
        let particles = TrianglesV2 { thickness: 0.009, scale_adjust: 3.0, spawn_ratio: 1.4, velocity, ..Default::default() };
        let (top, bottom) = (opacity(hex(0xff66ab), alpha), opacity(hex(0xb6346f), alpha));
        for q in particles.quads(pen.white, [radius * 2.0; 2], circle.to_screen, [top, bottom, top, bottom], t) {
            pen.canvas.push(q.masked(circle.mask()));
        }
        let flash_quad = base.colour(opacity(WHITE, alpha * flash)).masked(circle.mask());
        pen.canvas.push(Quad { blend: SpriteBlend::Additive, ..flash_quad });
        let logo = Quad::new(texture.slot, origin.compose(&Affine::rect(
            -texture.width / 2.0, -texture.height / 2.0, texture.width, texture.height,
        )));
        pen.canvas.push(logo.colour(opacity(WHITE, alpha)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amplitudes_rotate_five_bins_and_decay_outside_kiai() {
        let mut bins = vec![0.0; SPECTRUM_BINS];
        bins[5] = 1.0;
        let logo = Logo {
            spectra: vec![SpectrumFrame::default(), SpectrumFrame::default(), SpectrumFrame { peak: 1.0, bins }],
            ..Default::default()
        };
        let select = SelectSpec { rate: 1.0, ..Default::default() };
        assert_eq!(logo.bars(&select, 49.0)[0], 0.0);
        assert!((logo.bars(&select, 100.0)[0] - 0.5).abs() < 1e-6);
        assert!(logo.bars(&select, 150.0)[0] < 0.5);
        assert_eq!(easing(ARRIVE, ARRIVE, Easing::OutQuint), 1.0);
    }
}
