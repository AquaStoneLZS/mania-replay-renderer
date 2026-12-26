//! Lazer source (2026.1223.1-lazer): osu.Game/Screens/Play/HUD/
//! {FlowKeyCounterDisplay,FlowKeyCounter,KeyCounterDisplay,KeyCounterActionTrigger,
//! InputTrigger}.cs, osu.Game/Screens/Play/ArgonKeyCounter.cs,
//! osu.Game/Graphics/{OsuColour,Containers/UprightAspectMaintainingContainer}.cs
//! osu.Game/Screens/Play/HUDOverlay.cs and osu.Game/Skinning/SerialisedDrawableInfo.cs.
//!
//! InputTrigger fires on both edges even outside the score-counting interval.
//! Flow shows the trigger name and its bars.

use serde_json::{Map, Value};

use crate::{
    framework::{
        easing::{Easing, value_at},
        text::TextStyle,
        transforms::mix,
    },
    gpu::quad::{Affine, Container, Quad},
    lazer_play::{
        assets::{Font, draw_osu_text, measure},
        skip_overlay::PlayClock,
        stage::{Canvas, fade},
    },
};

use super::{HudViewport, Placement};

const WIDTH: f32 = 52.5;
const GAP: f32 = 2.0;
const BLUE_0: [f32; 4] = [0.6, 221.0 / 255.0, 1.0, 1.0];

struct Settings {
    labels: bool,
    duration: f64,
    accent: [f32; 4],
}

impl Settings {
    fn read(settings: &Map<String, Value>) -> Option<Self> {
        let labels = match settings.get("show_trigger_name") {
            None => true,
            Some(Value::Bool(b)) => *b,
            Some(v) => v.as_str()?.trim().to_ascii_lowercase().parse().ok()?,
        };
        let duration = match settings.get("flow_duration") {
            None => 500.0,
            Some(v) => v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())?,
        };
        if !duration.is_finite() {
            return None;
        }
        let accent = match settings.get("accent_colour") {
            None => [1.0; 4],
            Some(v) => super::hex_colour(v)?,
        };
        Some(Self {
            labels,
            duration: duration.clamp(250.0, 4000.0).round_ties_even(),
            accent,
        })
    }
}

// Evaluate interrupted label fades backwards. Once a transform has finished,
// earlier events cannot affect the result. No per-frame history buffer.
fn label_mix(events: &[(f64, bool)], mut now: f64) -> f32 {
    let mut white = 0.0;
    let mut weight = 1.0;
    for &(time, down) in events.iter().rev() {
        let (duration, easing) = if down {
            (10.0, Easing::OutQuint)
        } else {
            (200.0, Easing::OutQuart)
        };
        let t = value_at(now, 0.0, 1.0, time, time + duration, easing);
        if down {
            white += weight * t;
        }
        weight *= 1.0 - t;
        if weight <= f64::EPSILON {
            break;
        }
        now = time;
    }
    white as f32
}

// The moving bar keeps its original corner mask while the top 60 units
// fade out. Clip in local coordinates before rotating the component.
fn bar(canvas: &mut Canvas<'_>, at: Affine, rect: [f32; 4], tint: [f32; 4]) {
    let [x, y, w, h] = rect;
    let bottom = y + h;
    if h <= 0.0 || bottom <= 0.0 {
        return;
    }
    let mut shape = Container::new(rect, at);
    shape.corner_radius = 3.0;
    let mask = shape.mask();
    let mut top = y.max(0.0);
    for end in [bottom.min(60.0), bottom] {
        if end <= top {
            continue;
        }
        let colour = |p: f32| fade(tint, (p / 60.0).min(1.0));
        let transform = at.compose(&Affine::rect(x, top, w, end - top));
        canvas.push(
            Quad::new(canvas.white, transform)
                .gradient_vertical(colour(top), colour(end))
                .masked(mask),
        );
        top = end;
    }
}

/// Input transitions alternate down/up. Round the first visible index down
/// to a pair boundary to retain keys held from before the visible span.
fn visible_bars(
    history: &[(f64, bool)],
    clock: PlayClock,
    real: f64,
    duration: f64,
) -> impl Iterator<Item = (f64, f64)> + '_ {
    let start = history.partition_point(|&(time, _)| clock.real(time) <= real - duration);
    history[start & !1..].chunks(2).map(move |press| {
        let down = clock.real(press[0].0);
        let release = press.get(1).map_or(real, |&(time, _)| clock.real(time));
        (release - down, real - release)
    })
}

fn draw_label(
    canvas: &mut Canvas<'_>,
    font: &Font,
    at: Affine,
    column: usize,
    [x, height]: [f32; 2],
    tint: [f32; 4],
) {
    let text = format!("B{}", column + 1);
    let style = TextStyle {
        size: 15.0,
        ..Default::default()
    };
    let [w, h] = measure(font, &text, style);
    let (cx, cy) = at.apply(x + WIDTH / 2.0, height - h / 2.0);
    let scale = at.scale().1;
    let upright = Affine::rect(cx - w * scale / 2.0, cy - h * scale / 2.0, scale, scale);
    draw_osu_text(canvas, font, upright, &text, style, tint);
}

pub(super) fn draw(
    canvas: &mut Canvas<'_>,
    viewport: HudViewport,
    placement: Placement,
    settings: Option<&Map<String, Value>>,
    font: Option<&Font>,
    now: f64,
    clock: PlayClock,
    presses: &[Vec<(f64, bool)>],
) -> Option<f32> {
    let Settings {
        labels,
        duration,
        accent,
    } = Settings::read(settings?)?;
    let size = placement.size(
        [(WIDTH + GAP) * presses.len() as f32 - GAP, 200.0],
        [true, false],
    );
    if size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    let placement = placement.closest_anchor_origin(viewport.size, size);
    let layout = placement.transform(viewport.size, size);
    let at = viewport.to_screen.compose(&layout);
    let elapsed = now - clock.start;
    let visible = (elapsed / 100.0).clamp(0.0, 1.0) as f32;
    let transition = value_at(elapsed, 0.0, 1.0, 0.0, 200.0, Easing::OutQuint) as f32;
    let height = size[1] - 14.0 * if labels { 1.0 } else { 1.0 - transition };
    // The bars and their buffered parent each receive the accent tint.
    let colour = fade(accent.map(|v| v * v), visible);
    let real = clock.real(now);
    for (column, events) in presses.iter().enumerate() {
        let x = (WIDTH + GAP) * column as f32;
        let history = &events[..events.partition_point(|&(time, _)| time <= now)];
        for (held, age) in visible_bars(history, clock, real, duration) {
            let h = height * (held / duration).clamp(0.0, 1.0) as f32;
            let bottom = height * (1.0 - age / duration) as f32;
            let opacity = value_at(age, 1.0, 0.8, 0.0, 250.0, Easing::OutQuart);
            bar(
                canvas,
                at,
                [x, bottom - h, WIDTH, h],
                fade(colour, opacity as f32),
            );
        }

        if let Some(font) = font.filter(|_| labels) {
            let label = mix(BLUE_0, [1.0; 4], label_mix(history, now));
            draw_label(
                canvas,
                font,
                at,
                column,
                [x, size[1]],
                fade(label, visible * transition),
            );
        }
    }
    // HUDOverlay.Update places mods below the full component even between key presses.
    (placement.anchor & super::TOP_RIGHT == super::TOP_RIGHT).then(|| {
        super::points(layout, size)
            .into_iter()
            .map(|(_, y)| y)
            .fold(f32::NEG_INFINITY, f32::max)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(events: &[(f64, bool)], now: f64, rate: f64, settings: Value) -> Vec<Quad> {
        let mut quads = Vec::new();
        draw(
            &mut Canvas::new(&mut quads, 1),
            HudViewport::new([1024.0, 768.0]),
            Placement {
                width: Some(99.0),
                uses_fixed_anchor: true,
                ..Default::default()
            },
            settings.as_object(),
            None,
            now,
            PlayClock {
                start: 0.0,
                rate,
                skip: None,
            },
            &[vec![], events.to_vec()],
        );
        quads
    }

    #[test]
    fn flow_respects_serialised_settings_and_automatic_width() {
        let settings =
            json!({"show_trigger_name": false, "flow_duration": 100, "accent_colour": "#FF0080"});
        let q = at(&[(1000.0, true)], 1125.0, 1.0, settings);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].xform, Affine::rect(54.5, 100.0, WIDTH, 100.0));
        assert_eq!(q[0].colours[0], [1.0, 0.0, (128.0f32 / 255.0).powi(2), 1.0]);
        for (input, expected) in [(4001.0, 4000.0), (511.5, 512.0), (512.5, 512.0)] {
            let settings = json!({"flow_duration": input});
            assert_eq!(
                Settings::read(settings.as_object().unwrap())
                    .unwrap()
                    .duration,
                expected
            );
        }
        assert!(
            at(
                &[(1000.0, true)],
                1125.0,
                1.0,
                json!({"accent_colour":"invalid"})
            )
            .is_empty()
        );
    }

    #[test]
    fn flow_grows_then_moves_at_real_time_and_rewinds_without_history() {
        let events = [(1000.0, true), (1375.0, false), (1480.0, true)];
        let frame = |now| at(&events, now, 1.5, json!({}));
        assert!(frame(1000.0).is_empty());
        let held = frame(1187.5);
        assert_eq!(held[0].xform, Affine::rect(54.5, 139.5, WIDTH, 46.5));
        assert_eq!(
            frame(1375.0)[0].xform,
            Affine::rect(54.5, 93.0, WIDTH, 93.0)
        );
        let released = frame(1750.0);
        assert_eq!(released.len(), 3);
        assert_eq!(released[0].mask.unwrap(), released[1].mask.unwrap());
        assert_eq!(released[0].colours[0][3], 0.0);
        assert_eq!(released[1].colours[1][3], 0.8);
        assert_eq!(released[1].xform, Affine::rect(54.5, 60.0, WIDTH, 33.0));
        assert_eq!(frame(2125.0), at(&events[2..], 2125.0, 1.5, json!({})));
        assert_eq!(frame(1187.5), held);
    }

    #[test]
    fn flow_includes_old_held_keys_and_clips_the_released_tail_in_local_space() {
        let events = [
            (200.0, true),
            (240.0, false),
            (500.0, true),
            (20000.0, false),
        ];
        let held = at(&events, 18000.0, 1.0, json!({}));
        assert_eq!(held.len(), 2);
        assert_eq!(held[0].mask.unwrap().rect, [54.5, 0.0, 107.0, 186.0]);
        let mut quads = Vec::new();
        let placement = Placement {
            rotation: 45.0,
            height: Some(214.0),
            uses_fixed_anchor: true,
            ..Default::default()
        };
        draw(
            &mut Canvas::new(&mut quads, 1),
            HudViewport::new([1024.0, 768.0]),
            placement,
            Some(&Map::new()),
            None,
            20250.0,
            PlayClock {
                start: 0.0,
                rate: 1.0,
                skip: None,
            },
            &[events.to_vec()],
        );
        assert_eq!(quads.len(), 2);
        assert_eq!(quads[0].xform.apply(0.0, 0.0), (0.0, 0.0));
        assert_eq!(quads[0].mask.unwrap().rect, [0.0, -100.0, WIDTH, 100.0]);
        assert_eq!(quads[0].colours[0][3], 0.0);
        assert!(at(&events, 20500.0, 1.0, json!({})).is_empty());
    }

    #[test]
    fn flow_keeps_the_mod_display_clear_when_no_labels_or_bars_are_visible() {
        let mut quads = Vec::new();
        let placement = Placement {
            anchor: super::super::TOP_RIGHT,
            origin: super::super::TOP_RIGHT,
            uses_fixed_anchor: true,
            position: [-10.0, 20.0],
            ..Default::default()
        };
        let bottom = draw(
            &mut Canvas::new(&mut quads, 1),
            HudViewport::new([1920.0, 1080.0]),
            placement,
            json!({"show_trigger_name":false}).as_object(),
            None,
            2000.0,
            PlayClock {
                start: 0.0,
                rate: 1.0,
                skip: None,
            },
            &[vec![]],
        );
        assert_eq!(bottom, Some(220.0));
        assert!(quads.is_empty());
    }

    #[test]
    fn flow_label_fades_continue_from_the_interrupted_colour() {
        let events = [(100.0, true), (105.0, false)];
        assert_eq!(label_mix(&events[..1], 100.0), 0.0);
        assert_eq!(label_mix(&events[..1], 110.0), 1.0);
        assert_eq!(label_mix(&events, 105.0), 31.0 / 32.0);
        assert_eq!(label_mix(&events, 205.0), 31.0 / 512.0);
        assert_eq!(label_mix(&events, 305.0), 0.0);
    }
}
