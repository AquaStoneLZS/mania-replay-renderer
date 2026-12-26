//! Lazer source (MIT, 2026.1117.0-lazer):
//! osu.Game/Screens/Play/HUD/JudgementCounter/{JudgementCountController,
//! JudgementCounterDisplay,JudgementCounter}.cs and
//! osu.Game/Skinning/Components/{ArgonJudgementCounterDisplay,ArgonJudgementCounter}.cs.

use serde_json::{Map, Value};

use super::{HudViewport, Placement, argon, legacy::Frame};
use crate::{
    framework::{easing::Easing, text::TextStyle},
    gpu::quad::Affine,
    lazer_play::{
        assets::{Assets, Font, draw_osu_text, measure},
        judgement::{TEXTS, colour},
        stage::Canvas,
    },
};

// osu.Game/Rulesets/{Ruleset,Scoring/HitResult}.cs and
// osu.Game.Rulesets.Mania/ManiaRuleset.cs. Only the six basic results
// survive GetHitResultsForDisplay, in the same order as HubSnapshot.counts.
const NAMES: [&str; 6] = ["Perfect", "Great", "Good", "OK", "Meh", "Miss"];
const COUNT: TextStyle<'static> = TextStyle {
    size: 16.0,
    spacing: 0.0,
    fixed_width: Some(&[]),
};
const NAME: TextStyle<'static> = TextStyle {
    size: 8.0,
    spacing: 0.0,
    fixed_width: None,
};

struct Display {
    first: usize,
    vertical: bool,
    label: bool,
    opacity: f32,
}

impl Display {
    // osu.Game/Skinning/SerialisedDrawableInfo.cs uses snake_case.
    // Direction (osu.Framework/Graphics/Drawable.cs) starts at Horizontal.
    fn read(settings: &Map<String, Value>, argon: bool) -> Self {
        let is = |key: &str, name: &str, index: u64| match settings.get(key) {
            Some(Value::String(s)) => s.eq_ignore_ascii_case(name) || s.parse().ok() == Some(index),
            Some(v) => v.as_u64() == Some(index),
            None => false,
        };
        let flag = |key: &str| match settings.get(key) {
            Some(Value::Bool(value)) => *value,
            Some(Value::String(s)) => !s.eq_ignore_ascii_case("false"),
            _ => true,
        };
        // Simple, Normal and All coincide for mania.
        let first = if is("mode", "MissesOnly", 3) {
            5
        } else {
            usize::from(!flag("show_max_judgement"))
        };
        let opacity = match settings.get("wireframe_opacity") {
            Some(Value::String(s)) => s.parse::<f64>().ok(),
            Some(v) => v.as_f64(),
            None => None,
        }
        .filter(|v| v.is_finite())
        .unwrap_or(0.25)
        .clamp(0.0, 1.0);
        Self {
            first,
            vertical: is("flow_direction", "Vertical", 1),
            label: flag(if argon {
                "show_label"
            } else {
                "show_judgement_names"
            }),
            opacity: ((opacity * 100.0).round_ties_even() / 100.0) as f32,
        }
    }

    fn place(
        &self,
        viewport: HudViewport,
        placement: Placement,
        sizes: &[[f32; 2]; 6],
        gap: f32,
    ) -> [Affine; 6] {
        let axis = usize::from(self.vertical);
        let cross = 1 - axis;
        let mut size = [0.0f32; 2];
        let offsets = std::array::from_fn::<_, 6, _>(|i| {
            if i > self.first {
                size[axis] += gap;
            }
            let offset = size[axis];
            size[axis] += sizes[i][axis];
            size[cross] = size[cross].max(sizes[i][cross]);
            offset
        });
        let base = viewport.to_screen.compose(
            &placement
                .closest_anchor_origin(viewport.size, size)
                .transform(viewport.size, size),
        );
        offsets.map(|offset| {
            let mut pos = [0.0; 2];
            pos[axis] = offset;
            base.compose(&Affine::rect(pos[0], pos[1], 1.0, 1.0))
        })
    }
}

pub(super) fn draw(
    canvas: &mut Canvas<'_>,
    viewport: HudViewport,
    placement: Placement,
    assets: &Assets,
    skin: Option<&argon::ArgonAssets>,
    frame: Frame<'_>,
    settings: Option<&Map<String, Value>>,
) {
    let Some(settings) = settings else { return };
    let display = Display::read(settings, skin.is_some());
    // RollingCounter<int> has zero duration (osu.Game/Graphics/UserInterface/RollingCounter.cs).
    // The snapshot includes same-frame hits and rewinds.
    let counts = frame.snapshot.map_or([0; 6], |s| s.counts);
    let alpha =
        Easing::OutQuint.apply(((frame.now - frame.play_start) / 250.0).clamp(0.0, 1.0)) as f32;
    canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
        if let Some(skin) = skin {
            draw_argon(canvas, viewport, placement, assets, skin, &display, counts);
        } else if let Some(font) = &assets.venera_bold {
            draw_plain(canvas, viewport, placement, font, &display, counts, alpha);
        }
    });
}

fn draw_plain(
    canvas: &mut Canvas<'_>,
    viewport: HudViewport,
    placement: Placement,
    font: &Font,
    display: &Display,
    counts: [u32; 6],
    alpha: f32,
) {
    let mut sizes = [[0.0; 2]; 6];
    let mut offsets = [[0.0; 2]; 6];
    let numbers = counts.map(|n| n.to_string());
    for i in display.first..6 {
        let [w, h] = measure(font, &numbers[i], COUNT);
        let [nw, nh] = if display.label {
            measure(font, NAMES[i], NAME)
        } else {
            [0.0; 2]
        };
        // Horizontal names share the bottom edge. Vertical names sit below their count.
        (sizes[i], offsets[i]) = if display.vertical {
            ([w.max(nw), h + nh], [0.0, h])
        } else {
            ([w + nw, h], [w, h - nh])
        };
    }
    let positions = display.place(viewport, placement, &sizes, 10.0);
    for i in display.first..6 {
        let at = positions[i];
        let tint = colour(5 - i);
        draw_osu_text(canvas, font, at, &numbers[i], COUNT, tint);
        if display.label {
            let [x, y] = offsets[i];
            let name = at.compose(&Affine::rect(x, y, 1.0, 1.0));
            // ResultName fades in independently of its parent counter.
            draw_osu_text(
                canvas,
                font,
                name,
                NAMES[i],
                NAME,
                [tint[0], tint[1], tint[2], alpha],
            );
        }
    }
}

fn draw_argon(
    canvas: &mut Canvas<'_>,
    viewport: HudViewport,
    placement: Placement,
    assets: &Assets,
    skin: &argon::ArgonAssets,
    display: &Display,
    counts: [u32; 6],
) {
    let widest = counts[display.first..].iter().max().copied().unwrap_or(0);
    let mut sizes = [[0.0; 2]; 6];
    let counters = std::array::from_fn::<_, 6, _>(|i| {
        if i < display.first {
            return None;
        }
        let n = if display.vertical { widest } else { counts[i] };
        let digits = (n.max(10).ilog10() + 1) as usize;
        let wire = if display.opacity > 0.0 {
            &"##########"[..digits]
        } else {
            ""
        };
        let label = if display.label { TEXTS[5 - i] } else { "" };
        let item = argon::Counter::new(assets, skin, &counts[i].to_string(), wire, label);
        sizes[i] = item.size();
        Some(item)
    });
    let positions = display.place(viewport, placement, &sizes, 16.0);
    for (i, item) in counters.iter().enumerate() {
        if let Some(counter) = item {
            counter.draw_judgement(canvas, assets, positions[i], display.opacity, colour(5 - i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer_play::{
        assets::Tex,
        hud::{HudDrawable, HudLayer, HudLayout, HudSkin, defaults},
    };
    use serde_json::json;

    #[test]
    fn both_classes_are_custom_only_and_do_not_enable_score_history() {
        let layer = |kind: &str| {
            HudLayer::Custom(vec![HudDrawable {
                kind: kind.into(),
                placement: Placement::default(),
                settings: Some(Map::new()),
                children: Vec::new(),
            }])
        };
        let mut hud = HudLayout {
            global: layer(defaults::JUDGEMENT_COUNTER),
            mania: layer(defaults::ARGON_JUDGEMENT_COUNTER),
            ..Default::default()
        };
        hud.collect_unsupported();
        assert!(hud.unsupported.is_empty());
        assert!(!hud.uses_pp() && !hud.uses_argon() && !hud.uses_modern());
        for kind in [
            defaults::JUDGEMENT_COUNTER,
            defaults::ARGON_JUDGEMENT_COUNTER,
        ] {
            assert!(hud.has_custom(kind));
            for skin in [HudSkin::Legacy, HudSkin::Triangles, HudSkin::Argon] {
                assert!(!skin.default_components(true).contains(&kind));
                assert!(!skin.default_components(false).contains(&kind));
            }
        }
    }

    #[test]
    fn both_layouts_use_visible_mania_results_and_auto_size() {
        for mode in [
            json!("Simple"),
            json!("Normal"),
            json!("All"),
            json!(0),
            json!(1),
            json!(2),
        ] {
            let display = Display::read(json!({"mode":mode}).as_object().unwrap(), false);
            assert_eq!(display.first, 0);
            assert!(display.label && !display.vertical);
        }
        let options =
            json!({"show_max_judgement":false,"show_judgement_names":false,"flow_direction":1});
        let display = Display::read(options.as_object().unwrap(), false);
        assert_eq!(display.first, 1);
        assert!(display.vertical && !display.label);
        let viewport = HudViewport::new([1024.0, 768.0]);
        let placement = Placement {
            anchor: 36,
            origin: 36,
            width: Some(100.0),
            ..Default::default()
        };
        let mut sizes = [[16.0, 16.0]; 6];
        sizes[0] = [0.0; 2];
        let at = display.place(viewport, placement, &sizes, 10.0);
        assert_eq!(at[1].apply(0.0, 0.0), (1008.0, 648.0));
        assert_eq!(at[5].apply(16.0, 16.0), (1024.0, 768.0));
        for mode in [json!("MissesOnly"), json!(3)] {
            let display = Display::read(json!({"mode":mode}).as_object().unwrap(), true);
            assert_eq!(display.first, 5);
        }
    }

    #[test]
    fn argon_uses_visible_digits_only_and_restores_smaller_counts_after_rewind() {
        let skin = argon::ArgonAssets {
            numbers: std::array::from_fn(Some),
        };
        let assets = Assets {
            textures: (0..14)
                .map(|slot| {
                    Some(Tex {
                        slot,
                        width: 8.0,
                        height: 12.0,
                    })
                })
                .collect(),
            ..Default::default()
        };
        let draw = |counts, settings: Value| {
            let mut out = Vec::new();
            let mut canvas = Canvas::new(&mut out, 99);
            let display = Display::read(settings.as_object().unwrap(), true);
            draw_argon(
                &mut canvas,
                HudViewport::new([1024.0, 768.0]),
                Placement::default(),
                &assets,
                &skin,
                &display,
                counts,
            );
            out
        };
        let settings = json!({"flow_direction":"Vertical","show_max_judgement":false,"show_label":false,"wireframe_opacity":0.37});
        let before = [10000, 9, 2, 3, 4, 0];
        let after = [11000, 123, 2, 3, 4, 1];
        let initial = draw(before, settings.clone());
        let later = draw(after, settings.clone());
        assert_eq!(initial.iter().filter(|q| q.tex == 13).count(), 5 * 2);
        assert_eq!(later.iter().filter(|q| q.tex == 13).count(), 5 * 3);
        assert_eq!(
            later
                .iter()
                .filter(|q| q.tex != 13)
                .map(|q| q.tex)
                .collect::<Vec<_>>(),
            [1, 2, 3, 2, 3, 4, 1]
        );
        assert_eq!(later[0].colours[0][3], 0.37);
        assert_eq!(later[3].colours[0], colour(4));
        assert_eq!(later.last().unwrap().colours[0], colour(0));
        assert_eq!(
            later.last().unwrap().xform.apply(0.0, 0.0),
            (12.0, 4.0 * 28.0)
        );
        assert_eq!(initial, draw(before, settings));
        let horizontal = draw(after, json!({}));
        assert_eq!(
            horizontal.iter().filter(|q| q.tex == 13).count(),
            5 + 3 + 4 * 2
        );
        assert_eq!(horizontal[5].colours[0], [1.0; 4]);
        let misses = draw(after, json!({"mode":3,"wireframe_opacity":0.0}));
        assert_eq!(misses.len(), 1);
        assert_eq!(misses[0].tex, 1);
    }
}
