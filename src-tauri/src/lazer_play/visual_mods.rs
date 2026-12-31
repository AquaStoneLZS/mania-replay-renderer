//! The visual mods of lazer's mania gameplay: Hidden, Fade In and Cover
//! (a cover over each column's hit objects) and Flashlight (a band of
//! visibility over the whole playfield)
//! (lazer 源码: osu.Game.Rulesets.Mania/Mods/{ManiaModHidden,ManiaModFadeIn,ManiaModCover,
//! ManiaModWithPlayfieldCover,ManiaModFlashlight}.cs, osu.Game.Rulesets.Mania/UI/PlayfieldCoveringWrapper.cs,
//! osu.Game/Rulesets/Mods/ModFlashlight.cs, osu.Game/Screens/Play/BreakTracker.cs,
//! osu.Game/Online/API/APIMod.cs (settings), osu-framework osu.Framework/Utils/Interpolation.cs
//! (`DampContinuously`), osu.Framework/Bindables/BindableNumber.cs (precision)).
//!
//! Both run on the gameplay (chart) clock: the covers live in the columns,
//! the flashlight in `DrawableRuleset.Overlays`, inside the frame-stable
//! container.

use serde::{Deserialize, Serialize};

use super::beatmap::{BreakTracker, BREAK_FADE_DURATION};
use super::hud::HudEvent;
use super::stage::{clip_quad, Canvas};
use crate::gpu::quad::{Affine, Quad, Shape};

/// `CoverExpandDirection`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoverDirection {
    AlongScroll,
    AgainstScroll,
}

/// A `ManiaModWithPlayfieldCover`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum CoverMod {
    /// `ManiaModHidden`: combo-driven coverage against the scroll.
    Hidden,
    /// `ManiaModFadeIn`: Hidden's coverage along the scroll.
    FadeIn,
    /// `ManiaModCover`: its Coverage and Direction settings.
    Cover { coverage: f32, direction: CoverDirection },
}

/// `ManiaModFlashlight`'s settings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlashlightMod {
    pub size_multiplier: f32,
    pub combo_based_size: bool,
}

/// The replay's visual mods, resolved on the native side.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisualMods {
    pub covers: Vec<CoverMod>,
    pub flashlight: Option<FlashlightMod>,
}

/// `BindableNumber.setValue`: clamped, then rounded to the precision
/// (`Math.Round` on decimals: ties to even).
fn bindable(value: f64, min: f64, max: f64, precision: f64) -> f32 {
    ((value.clamp(min, max) / precision).round_ties_even() * precision) as f32
}

impl VisualMods {
    /// From the replay's mods (`replay_overlay::replay_mods`) and, for a
    /// lazer replay, the settings in its score info (`APIMod`: snake-case
    /// names, only values that differ from the defaults; enums as numbers).
    pub fn new(acronyms: &[&str], score_info: Option<&str>) -> Self {
        let info = score_info.and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok());
        let setting = |acronym: &str, name: &str| -> Option<serde_json::Value> {
            let mods = info.as_ref()?.get("mods")?.as_array()?;
            let entry = mods.iter().find(|m| m.get("acronym").and_then(|a| a.as_str()) == Some(acronym))?;
            entry.get("settings")?.get(name).cloned()
        };
        let mut mods = VisualMods::default();
        for &acronym in acronyms {
            match acronym {
                "HD" => mods.covers.push(CoverMod::Hidden),
                "FI" => mods.covers.push(CoverMod::FadeIn),
                "CO" => {
                    // Coverage: 0.5 in 0.2..=0.8, precision 0.1; Direction:
                    // the enum's default, AlongScroll.
                    let coverage = setting("CO", "coverage").and_then(|v| v.as_f64()).map_or(0.5, |v| bindable(v, 0.2, 0.8, 0.1));
                    let direction = match setting("CO", "direction").and_then(|v| v.as_i64()) {
                        Some(1) => CoverDirection::AgainstScroll,
                        _ => CoverDirection::AlongScroll,
                    };
                    mods.covers.push(CoverMod::Cover { coverage, direction });
                }
                "FL" => {
                    // SizeMultiplier: 1 in 0.5..=3, precision 0.1;
                    // ComboBasedSize: false.
                    let size_multiplier =
                        setting("FL", "size_multiplier").and_then(|v| v.as_f64()).map_or(1.0, |v| bindable(v, 0.5, 3.0, 0.1));
                    let combo_based_size = setting("FL", "combo_based_size").and_then(|v| v.as_bool()).unwrap_or(false);
                    mods.flashlight = Some(FlashlightMod { size_multiplier, combo_based_size });
                }
                _ => {}
            }
        }
        mods
    }
}

/// `Interpolation.DampContinuously`.
fn damp(current: f64, target: f64, half_time: f64, elapsed: f64) -> f64 {
    current + (target - current) * (1.0 - 0.5f64.powf(elapsed / half_time))
}

/// What the gameplay state the mods read looks like over time.
pub struct Gameplay<'a> {
    /// Judgement events (`ScoreProcessor.Combo` after each), by time.
    pub events: &'a [HudEvent],
    pub breaks: &'a BreakTracker,
    pub completed: Option<f64>,
    /// When the player's clock starts (the mods' `LoadComplete`).
    pub start: f64,
}

impl Gameplay<'_> {
    fn combo(&self, time: f64) -> i32 {
        let n = self.events.partition_point(|e| f64::from(e.time) <= time);
        n.checked_sub(1).map_or(0, |i| self.events[i].values.combo)
    }

    fn is_break_time(&self, time: f64) -> bool {
        self.breaks.is_break_time(time, self.completed)
    }

    /// The times in (start, now] at which the combo changes.
    fn combo_changes(&self, now: f64) -> Vec<f64> {
        let mut last = 0;
        let mut out = Vec::new();
        for e in self.events.iter().take_while(|e| f64::from(e.time) <= now) {
            let t = f64::from(e.time);
            if e.values.combo != last && t > self.start {
                out.push(t);
            }
            last = e.values.combo;
        }
        out
    }
}

/// A cover at one frame: `filled.Height` (`GetHeight` of the damped
/// coverage, relative to the column's hit object area) and the
/// gradient's alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverState {
    pub height: f32,
    pub gradient_alpha: f32,
    pub direction: CoverDirection,
}

/// `ManiaModHidden`: osu!stable's 768 px reference, 160..=400 px growing
/// by 0.5 per combo, none during breaks.
const REFERENCE_PLAYFIELD_HEIGHT: f64 = 768.0;
const MIN_COVERAGE: f64 = 160.0;
const MAX_COVERAGE: f64 = 400.0;
const COVERAGE_INCREASE_PER_COMBO: f64 = 0.5;
/// `PlayfieldCoveringWrapper.updateCoverSize`'s damping half-time.
const COVER_HALF_TIME: f64 = 25.0;
/// `PlayfieldCoveringWrapper`: the gradient's relative height.
const GRADIENT_HEIGHT: f32 = 0.25;

impl CoverMod {
    /// `ManiaModHidden.Update`'s coverage at `time`.
    fn hidden_target(gameplay: &Gameplay<'_>, time: f64) -> f64 {
        if gameplay.is_break_time(time) {
            0.0
        } else {
            MAX_COVERAGE.min(MIN_COVERAGE + f64::from(gameplay.combo(time)) * COVERAGE_INCREASE_PER_COMBO) / REFERENCE_PLAYFIELD_HEIGHT
        }
    }

    /// The cover at `now`; `hit_position` is the skin's `HitPosition`
    /// (`LegacyPlayfieldCover.GetHeight`).
    pub fn state(&self, gameplay: &Gameplay<'_>, hit_position: f32, now: f64) -> CoverState {
        let (coverage, alpha, direction) = match *self {
            CoverMod::Cover { coverage, direction } => {
                // Constant: damping towards the value it starts at.
                (f64::from(coverage), if coverage > 0.0 { 1.0 } else { 0.0 }, direction)
            }
            CoverMod::Hidden | CoverMod::FadeIn => {
                let direction = if *self == CoverMod::Hidden { CoverDirection::AgainstScroll } else { CoverDirection::AlongScroll };
                // The mod's update precedes the wrapper's first update
                // (`LoadComplete`, instant): both start at the target.
                let start = gameplay.start;
                let mut target = Self::hidden_target(gameplay, start);
                let alpha_of = |coverage: f64| if coverage > 0.0 { 1.0 } else { 0.0 };
                let (mut coverage, mut alpha) = (target, alpha_of(target));
                let mut changes = gameplay.combo_changes(now);
                changes.extend(gameplay.breaks.changes(start, now, gameplay.completed).1.into_iter().map(|(t, _)| t));
                changes.sort_by(f64::total_cmp);
                let mut previous = start;
                for t in changes.into_iter().chain(std::iter::once(now)).filter(|&t| t >= start) {
                    let elapsed = t - previous;
                    coverage = damp(coverage, target, COVER_HALF_TIME, elapsed);
                    alpha = damp(alpha, alpha_of(target), COVER_HALF_TIME, elapsed);
                    target = Self::hidden_target(gameplay, t);
                    previous = t;
                }
                let available = (REFERENCE_PLAYFIELD_HEIGHT as f32 - hit_position).abs();
                let scale = if available == 0.0 { 1.0 } else { REFERENCE_PLAYFIELD_HEIGHT as f32 / available };
                return CoverState { height: coverage as f32 * scale, gradient_alpha: alpha as f32, direction };
            }
        };
        CoverState { height: coverage as f32, gradient_alpha: alpha as f32, direction }
    }
}

impl CoverState {
    /// The cover's alpha at `s`, the distance from the covered edge
    /// relative to the area: the filled part, then the gradient fading to
    /// nothing over 0.25.
    fn alpha(&self, region: usize, s: f32) -> f32 {
        match region {
            0 => 1.0,
            1 => self.gradient_alpha * (1.0 - (s - self.height) / GRADIENT_HEIGHT),
            _ => 0.0,
        }
    }

    fn region(&self, s: f32) -> usize {
        if s < self.height {
            0
        } else if s < self.height + GRADIENT_HEIGHT {
            1
        } else {
            2
        }
    }

    /// Applies the cover to the hit object quads `out[from..]`, drawn in
    /// a column's hit object area (stage-local `y` 0..`length`, scroll
    /// down; `to_screen` mirrors scrolling up). The cover subtracts its
    /// alpha from the area's buffer: each quad is cut where the cover's
    /// alpha bends, and its corners lose that alpha.
    pub fn apply(&self, out: &mut Vec<Quad>, from: usize, to_screen: Affine, length: f32) {
        let to_local = to_screen.inverse();
        let s_of = |screen_y: f32| {
            let y = to_local.apply(0.0, screen_y).1;
            match self.direction {
                // Along the scroll: from where objects enter (the top).
                CoverDirection::AlongScroll => y / length,
                CoverDirection::AgainstScroll => (length - y) / length,
            }
        };
        let screen_y = |s: f32| {
            let y = match self.direction {
                CoverDirection::AlongScroll => s * length,
                CoverDirection::AgainstScroll => length - s * length,
            };
            to_screen.apply(0.0, y).1
        };
        let cuts = [screen_y(self.height), screen_y(self.height + GRADIENT_HEIGHT)];
        let quads: Vec<Quad> = out.drain(from..).collect();
        for q in quads {
            let x = q.xform;
            if x.b != 0.0 || x.c != 0.0 {
                let s = s_of(x.apply(0.5, 0.5).1);
                let keep = 1.0 - self.alpha(self.region(s), s);
                let mut q = q;
                q.colours.iter_mut().for_each(|c| c[3] *= keep);
                out.push(q);
                continue;
            }
            let (top, bottom) = (x.ty.min(x.ty + x.d), x.ty.max(x.ty + x.d));
            let mut edges = vec![top];
            edges.extend(cuts.iter().copied().filter(|&c| c > top && c < bottom));
            edges.push(bottom);
            edges.sort_by(f32::total_cmp);
            for band in edges.windows(2) {
                let Some(mut piece) = clip_quad(&q, [f32::NEG_INFINITY, band[0], f32::INFINITY, band[1]]) else { continue };
                let region = self.region(s_of((band[0] + band[1]) / 2.0));
                // Top-left and top-right sit at `ty`, the others at `ty + d`.
                let (y0, y1) = (piece.xform.ty, piece.xform.ty + piece.xform.d);
                let (keep0, keep1) = (1.0 - self.alpha(region, s_of(y0)), 1.0 - self.alpha(region, s_of(y1)));
                if keep0 <= 0.0 && keep1 <= 0.0 {
                    continue;
                }
                for (i, c) in piece.colours.iter_mut().enumerate() {
                    c[3] *= if i % 2 == 0 { keep0 } else { keep1 };
                }
                out.push(piece);
            }
        }
    }
}

/// `ManiaModWithPlayfieldCover.ApplyToDrawableRuleset`: each column's
/// hit object container (stage-local `area`, x, y, w, h, scrolling down)
/// is wrapped in a `PlayfieldCoveringWrapper`, whose `BufferedContainer`
/// also cuts the hit objects `out[from..]` to the area.
pub fn cover_objects(out: &mut Vec<Quad>, from: usize, covers: &[CoverState], to_screen: Affine, area: [f32; 4]) {
    let [x, y, w, h] = area;
    let (l, t) = to_screen.apply(x, y);
    let (r, b) = to_screen.apply(x + w, y + h);
    let rect = [l.min(r), t.min(b), l.max(r), t.max(b)];
    let quads: Vec<Quad> = out.drain(from..).collect();
    out.extend(quads.iter().filter_map(|q| clip_quad(q, rect)));
    for cover in covers {
        cover.apply(out, from, to_screen, h);
    }
}

/// `ModFlashlight.FLASHLIGHT_FADE_DURATION`.
const FLASHLIGHT_FADE_DURATION: f64 = 800.0;
/// `ManiaModFlashlight.DefaultFlashlightSize`.
const DEFAULT_FLASHLIGHT_SIZE: f32 = 50.0;
/// `Flashlight.BreakTimeScale`.
const BREAK_TIME_SCALE: f32 = 2.5;
/// `Flashlight.FlashlightSmoothness`.
const FLASHLIGHT_SMOOTHNESS: f32 = 1.1;

impl FlashlightMod {
    /// `Flashlight.GetComboScaleFor`.
    fn combo_scale(combo: i32) -> f32 {
        if combo >= 200 {
            0.625
        } else if combo >= 100 {
            0.8125
        } else {
            1.0
        }
    }

    /// `Flashlight.GetSize` at `time`.
    fn size(&self, gameplay: &Gameplay<'_>, time: f64) -> f32 {
        let size = DEFAULT_FLASHLIGHT_SIZE * self.size_multiplier;
        if gameplay.is_break_time(time) {
            size * BREAK_TIME_SCALE
        } else if self.combo_based_size {
            size * Self::combo_scale(gameplay.combo(time))
        } else {
            size
        }
    }

    /// `FlashlightSize` at `now`: the width as a fraction of the
    /// flashlight's `DrawWidth`, and the height in playfield units.
    ///
    /// `ManiaFlashlight` starts at (0, the size), its width read before
    /// it has a parent. `LoadComplete` then transforms it to the size
    /// over 800 ms (linear) from there, and the first update's width fix
    /// lands under that transform: the width grows from 0. Every combo
    /// change, and every break change (exits delayed by
    /// `BREAK_FADE_DURATION`), restarts the transform from the current
    /// value.
    pub fn flashlight_size(&self, gameplay: &Gameplay<'_>, now: f64) -> (f32, f32) {
        let start = gameplay.start;
        let mut transforms: Vec<f64> = vec![start];
        transforms.extend(gameplay.combo_changes(now));
        let (_, flips) = gameplay.breaks.changes(start, now, gameplay.completed);
        transforms.extend(flips.into_iter().map(|(t, breaking)| if breaking { t } else { t + BREAK_FADE_DURATION }));
        transforms.retain(|&t| t >= start && t <= now);
        transforms.sort_by(f64::total_cmp);
        let mut from = (0.0, DEFAULT_FLASHLIGHT_SIZE * self.size_multiplier);
        let mut current: Option<(f64, (f32, f32), (f32, f32))> = None;
        let value = |(began, from, to): (f64, (f32, f32), (f32, f32)), time: f64| {
            let p = ((time - began) / FLASHLIGHT_FADE_DURATION).clamp(0.0, 1.0) as f32;
            (from.0 + (to.0 - from.0) * p, from.1 + (to.1 - from.1) * p)
        };
        for t in transforms {
            if let Some(transform) = current {
                from = value(transform, t);
            }
            current = Some((t, from, (1.0, self.size(gameplay, t))));
        }
        current.map_or(from, |transform| value(transform, now))
    }

    /// The flashlight over the playfield at `now`: black, clear within
    /// `FlashlightSize` of the centre and opaque past 1.1 times it
    /// (`RectangularFlashlight`, per axis; local shading, not lazer's —
    /// see [`Shape::Flashlight`]). `scale` is the playfield's screen scale
    /// (`playfieldDrawInfo.Matrix.ExtractScale`); the flashlight fills the
    /// screen, 1 unit past each edge (`Padding = -1`).
    pub fn draw(&self, canvas: &mut Canvas<'_>, gameplay: &Gameplay<'_>, now: f64, screen: [f32; 2], scale: f32) {
        let (width, height) = self.flashlight_size(gameplay, now);
        let draw_width = screen[0] / scale + 2.0;
        let size = [width * draw_width * scale, height * scale];
        let mut q = Quad::new(canvas.white, Affine::rect(0.0, 0.0, screen[0], screen[1])).colour([0.0, 0.0, 0.0, 1.0]);
        q.shape = Shape::Flashlight {
            centre: [0.5, 0.5],
            size: [size[0] / screen[0], size[1] / screen[1]],
            smoothness: FLASHLIGHT_SMOOTHNESS,
        };
        canvas.push(q);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer_play::beatmap::BreakPeriod;

    fn event(time: f32, combo: i32) -> HudEvent {
        HudEvent {
            time,
            values: crate::hub::HubSnapshot { combo, ..Default::default() },
            accuracy_bounds: [0.0, 1.0],
            judgement: crate::judge::GameplayEvent {
                time,
                column: 0,
                object_row: None,
                inner: crate::judge::EventInner::Hit { delta: 0.0, missed: false, note_time: time },
            },
            pp: None,
        }
    }

    #[test]
    fn settings_come_from_the_score_info_or_default() {
        let mods = VisualMods::new(&["HD", "FL"], None);
        assert_eq!(mods.covers, [CoverMod::Hidden]);
        assert_eq!(mods.flashlight, Some(FlashlightMod { size_multiplier: 1.0, combo_based_size: false }));
        let json = r#"{"mods":[{"acronym":"CO","settings":{"coverage":0.74,"direction":1}},
            {"acronym":"FL","settings":{"size_multiplier":5.0,"combo_based_size":true}}]}"#;
        let mods = VisualMods::new(&["CO", "FL"], Some(json));
        assert_eq!(mods.covers, [CoverMod::Cover { coverage: 0.7, direction: CoverDirection::AgainstScroll }]);
        assert_eq!(mods.flashlight, Some(FlashlightMod { size_multiplier: 3.0, combo_based_size: true }));
        assert_eq!(VisualMods::new(&["CO"], None).covers, [CoverMod::Cover { coverage: 0.5, direction: CoverDirection::AlongScroll }]);
    }

    #[test]
    fn hidden_grows_with_combo_and_damps_with_a_25_ms_half_time() {
        let breaks = BreakTracker::new(&[], 0.0);
        let events = [event(1000.0, 1), event(2000.0, 600)];
        let gameplay = Gameplay { events: &events, breaks: &breaks, completed: None, start: -1000.0 };
        // Before gameplay starts it is break time: no cover.
        let s = CoverMod::Hidden.state(&gameplay, 110.0, -500.0);
        assert_eq!((s.height, s.gradient_alpha), (0.0, 0.0));
        // From 0 the target is 160 / 768; one half-time later, halfway.
        let scale = 768.0 / 658.0;
        let s = CoverMod::Hidden.state(&gameplay, 110.0, 25.0);
        assert!((s.height - 0.5 * 160.0 / 768.0 * scale).abs() < 1e-5);
        assert!((s.gradient_alpha - 0.5).abs() < 1e-6);
        assert_eq!(s.direction, CoverDirection::AgainstScroll);
        // Combo 1: 160.5 px; combo 600 caps at 400 px.
        let s = CoverMod::Hidden.state(&gameplay, 110.0, 1999.0);
        assert!((s.height - 160.5 / 768.0 * scale).abs() < 1e-5);
        let s = CoverMod::FadeIn.state(&gameplay, 110.0, 5000.0);
        assert!((s.height - 400.0 / 768.0 * scale).abs() < 1e-5);
        assert_eq!(s.direction, CoverDirection::AlongScroll);
    }

    #[test]
    fn hidden_clears_in_breaks_and_after_completion() {
        let breaks = BreakTracker::new(&[BreakPeriod { start: 2000.0, end: 6000.0 }], 0.0);
        let events = [event(1000.0, 10)];
        let gameplay = Gameplay { events: &events, breaks: &breaks, completed: Some(9000.0), start: 0.0 };
        assert!(CoverMod::Hidden.state(&gameplay, 110.0, 1999.0).height > 0.2);
        let s = CoverMod::Hidden.state(&gameplay, 110.0, 3000.0);
        assert!(s.height < 1e-6 && s.gradient_alpha < 1e-6);
        // The break period ends BREAK_FADE_DURATION (325 ms) early.
        assert!(CoverMod::Hidden.state(&gameplay, 110.0, 5674.0).height < 1e-6);
        assert!(CoverMod::Hidden.state(&gameplay, 110.0, 6000.0).height > 0.2);
        assert!(CoverMod::Hidden.state(&gameplay, 110.0, 10_000.0).height < 1e-6);
    }

    #[test]
    fn the_cover_cuts_quads_where_its_alpha_bends() {
        let state = CoverState { height: 0.5, gradient_alpha: 1.0, direction: CoverDirection::AlongScroll };
        // A 100-unit area at 1:1; a quad spanning all of it.
        let mut out = vec![Quad::new(0, Affine::rect(0.0, 0.0, 10.0, 100.0))];
        state.apply(&mut out, 0, Affine::IDENTITY, 100.0);
        // Covered to 50, fading to 75, clear below.
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].xform.ty, out[0].xform.d), (50.0, 25.0));
        assert_eq!((out[0].colours[0][3], out[0].colours[1][3]), (0.0, 1.0));
        assert_eq!((out[1].xform.ty, out[1].xform.d, out[1].colours[0][3]), (75.0, 25.0, 1.0));
        assert_eq!(out[1].uv, [0.0, 0.75, 1.0, 1.0]);
        // Against the scroll the hit position side is covered.
        let state = CoverState { direction: CoverDirection::AgainstScroll, gradient_alpha: 0.5, ..state };
        let mut out = vec![Quad::new(0, Affine::rect(0.0, 0.0, 10.0, 100.0))];
        state.apply(&mut out, 0, Affine::IDENTITY, 100.0);
        assert_eq!((out[1].xform.ty, out[1].xform.d), (25.0, 25.0));
        assert_eq!((out[1].colours[0][3], out[1].colours[1][3]), (1.0, 0.5));
    }

    #[test]
    fn the_flashlight_opens_from_zero_width_and_follows_breaks() {
        let breaks = BreakTracker::new(&[BreakPeriod { start: 5000.0, end: 10_000.0 }], 2000.0);
        let fl = FlashlightMod { size_multiplier: 1.0, combo_based_size: false };
        let gameplay = Gameplay { events: &[], breaks: &breaks, completed: None, start: 0.0 };
        // Break time before gameplay starts: 50 → 125 over 800 ms, width 0 → 1.
        assert_eq!(fl.flashlight_size(&gameplay, 400.0), (0.5, 87.5));
        assert_eq!(fl.flashlight_size(&gameplay, 1999.0), (1.0, 125.0));
        // Gameplay starts at 2000; the exit waits BREAK_FADE_DURATION (325 ms).
        assert_eq!(fl.flashlight_size(&gameplay, 2325.0), (1.0, 125.0));
        assert_eq!(fl.flashlight_size(&gameplay, 2725.0), (1.0, 87.5));
        // Entering the break expands at once.
        assert_eq!(fl.flashlight_size(&gameplay, 5400.0), (1.0, 87.5));
        // The break period ends at 9675, its transform starts at 10000.
        assert_eq!(fl.flashlight_size(&gameplay, 10_400.0), (1.0, 87.5));
    }

    #[test]
    fn combo_based_flashlight_restarts_on_every_combo_change() {
        let breaks = BreakTracker::new(&[], -10_000.0);
        let fl = FlashlightMod { size_multiplier: 1.0, combo_based_size: true };
        let events = [event(1000.0, 100), event(1400.0, 101)];
        let gameplay = Gameplay { events: &events, breaks: &breaks, completed: None, start: 0.0 };
        // 50 → 40.625 from 1000; restarted at 1400 from halfway.
        let half = 50.0 + (40.625 - 50.0) * 0.5;
        assert_eq!(fl.flashlight_size(&gameplay, 1400.0).1, half);
        assert_eq!(fl.flashlight_size(&gameplay, 1800.0).1, half + (40.625 - half) * 0.5);
    }
}
