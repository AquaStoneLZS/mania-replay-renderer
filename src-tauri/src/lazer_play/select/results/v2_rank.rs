//! lazer 源码 (2026.1223.1-lazer, MIT): osu.Game/Skinning/{ArgonSkin,
//! TrianglesSkin,IAnimatableSkinnable}.cs, osu.Game/Screens/RankingV2/Argon/
//! {ArgonScoreRankDisplay,GradedCirclesV2,ArgonTotalScorePanel}.cs,
//! osu.Game/Graphics/OsuColour.cs and osu.Game/Screens/Footer/ScreenFooter.cs.

use super::{Final, Pen, ResultsSpec, accuracy::rotation, place, progress, style};
use crate::{
    framework::{easing::Easing, transforms::mix},
    gpu::{
        SpriteBlend,
        quad::{Affine, BlurLayer, Container, EdgeEffect, EdgeEffectKind, Quad, Shape},
    },
    lazer_play::{
        assets::{Assets, FontUsage, Tex},
        replay_overlay::glyph_extent,
        select::{
            colours::{BLUE_SCHEME, Colour, WHITE, hex, opacity},
            panels::{rank_colour, rank_letter},
            wedges::sheared,
        },
        stage::Canvas,
    },
};

// Each group starts 380 ms before the preceding 500 ms panel finishes.
pub(in crate::lazer_play::select) const PLAYER_START: f64 = 500.0 - 380.0;
pub(in crate::lazer_play::select) const SCORE_START: f64 = 2.0 * PLAYER_START;
pub(in crate::lazer_play::select) const ROLLING_DURATION: f64 = 3000.0;
pub(in crate::lazer_play::select) const FILL_START: f64 = SCORE_START + 50.0;
pub(in crate::lazer_play::select) const FILL_DURATION: f64 = ROLLING_DURATION - 50.0;
pub(in crate::lazer_play::select) const IMPACT: f64 = SCORE_START + ROLLING_DURATION - 500.0;
pub(super) const PANEL_WIDTH: f32 = 540.0;
const DIAMETER: f32 = PANEL_WIDTH - 2.0 * 40.0;
const FONT: FontUsage = FontUsage {
    family: "Venera",
    weight: "Bold",
};

pub(super) fn texts() -> Vec<(FontUsage, String)> {
    vec![(FONT, "SABCDm".into())]
}

pub(in crate::lazer_play::select) fn target(fin: &Final) -> f64 {
    if fin.rank >= 6 {
        1.0
    } else {
        fin.accuracy.min(0.99)
    }
}

fn reveal(fin: &Final, r: f64) -> f64 {
    let at = |time: f64| {
        target(fin) * Easing::OutPow10.apply(((time - FILL_START) / FILL_DURATION).clamp(0.0, 1.0))
    };
    // A miss can deny S even above its accuracy cutoff. The ring recoils
    // from the animated value at the flash, not the eventual target.
    let adjust = IMPACT + 50.0;
    if fin.rank == 3 && target(fin) > 0.95 && r >= adjust {
        let from = at(adjust);
        return from
            + (0.95 - from) * Easing::OutQuint.apply(((r - adjust) / 500.0).clamp(0.0, 1.0));
    }
    at(r)
}

fn rings(canvas: &mut Canvas<'_>, centre: Affine, reveal: f64) {
    // Split D so that each rounded cap covers the next one, including SS.
    for (start, end, grade) in [
        (0.0, 0.35, "D"),
        (0.99, 1.0, "X"),
        (0.95, 0.99, "S"),
        (0.9, 0.95, "A"),
        (0.8, 0.9, "B"),
        (0.7, 0.8, "C"),
        (0.35, 0.7, "D"),
    ] {
        let progress = reveal.clamp(start, end) - start;
        if progress <= 0.0 {
            continue;
        }
        let at = centre
            .compose(&rotation(start as f32 * 360.0))
            .compose(&Affine::rect(
                -DIAMETER / 2.0,
                -DIAMETER / 2.0,
                DIAMETER,
                DIAMETER,
            ));
        let shape = Shape::CircularProgress {
            progress: progress as f32,
            inner_radius: 0.1,
            rounded_caps: true,
            texel_size: 1.5 / (DIAMETER * centre.scale().0),
        };
        canvas.push(Quad {
            shape,
            ..Quad::new(canvas.white, at).colour(rank_colour(grade))
        });
    }
}

fn backdrop(canvas: &mut Canvas<'_>, centre: Affine, glow: Colour) {
    let at = place(sheared(place(centre, -270.0, 0.0)), 0.0, -270.0);
    let mut panel = Container::new([0.0, 0.0, 540.0 * 1.2, 540.0], at);
    panel.corner_radius = 7.0 * 4.0;
    let shadow = EdgeEffect {
        kind: EdgeEffectKind::Shadow,
        colour: [0.0, 0.0, 0.0, 0.24],
        radius: 10.0,
        roundness: 0.0,
        offset: [0.0; 2],
        hollow: true,
    };
    canvas.edge(&panel, &shadow, 1.0);
    canvas.masked_rect(
        &panel,
        panel.rect,
        opacity(BLUE_SCHEME.background5(), 0.96),
        SpriteBlend::Normal,
    );
    let left = opacity(glow, 0.0);
    let transform = at.compose(&Affine::rect(0.0, 0.0, panel.rect[2], panel.rect[3]));
    canvas.push(Quad {
        colours: [left, left, glow, glow],
        blend: SpriteBlend::Additive,
        ..Quad::new(canvas.white, transform).masked(panel.mask())
    });
}

fn grade_glow(rank: usize, elapsed: f64, correction: Option<f32>) -> Colour {
    // OsuColour.ForRankClassic is distinct from the graded ring palette.
    let base = hex([
        0xdd0011, 0xc017df, 0x0367ee, 0x66d80c, 0xff7930, 0x848484, 0xffac12, 0xb6b6b6,
    ][rank]);
    if let Some(p) = correction {
        return mix(hex(0xff0000), opacity(base, 0.4), p);
    }
    if rank <= 1 {
        return opacity(base, 0.4 * progress(elapsed, 500.0, Easing::OutQuint));
    }
    if elapsed < 50.0 {
        return opacity(base, 0.0);
    }
    let (peak, duration) = if rank >= 4 {
        (1.0, 3000.0)
    } else {
        (0.7, 1000.0)
    };
    opacity(
        base,
        peak + (0.4 - peak) * progress(elapsed - 50.0, duration, Easing::OutSine),
    )
}

#[allow(clippy::too_many_arguments)]
fn grade(
    canvas: &mut Canvas<'_>,
    assets: &Assets,
    tex: Option<Tex>,
    centre: Affine,
    fin: &Final,
    elapsed: f64,
    correction: Option<f32>,
) {
    let high = fin.rank >= 4;
    let tint = correction.map_or(WHITE, |p| mix(hex(0xff0000), WHITE, p));
    let mut draw = |scale: f32, alpha: f32, blend| {
        let size = DIAMETER * 0.66 * scale;
        if let Some(tex) = tex {
            let fit = size / tex.width.max(tex.height);
            let (w, h) = (tex.width * fit, tex.height * fit);
            canvas.sprite(
                centre,
                [-w / 2.0, -h / 2.0, w, h],
                tex,
                opacity(tint, alpha),
                blend,
            );
            return;
        }
        // A partial local installation may lack the Classic rank texture.
        let label = rank_letter(fin.rank_name()).0;
        let style = style(size * if label == "SS" { 0.55 } else { 0.85 });
        let layout = assets.layout_text(FONT, label, style);
        let Some([top, bottom]) = glyph_extent(&layout) else {
            return;
        };
        let at = place(centre, -layout.bounds[0] / 2.0, -(top + bottom) / 2.0);
        assets.draw_lazer_text(canvas, FONT, at, label, style, opacity(tint, alpha), blend);
    };
    if fin.rank <= 1 {
        draw(
            1.0,
            progress(elapsed, 300.0, Easing::OutQuint),
            SpriteBlend::Normal,
        );
        return;
    }
    let (duration, growth) = if high { (1400.0, 0.2) } else { (800.0, 0.1) };
    let scale = 0.9 + growth * progress(elapsed, duration, Easing::OutElasticHalf);
    draw(
        scale,
        progress(elapsed, 200.0, Easing::None),
        SpriteBlend::Normal,
    );
    let (duration, growth, easing) = if high {
        (2500.0, 0.8, Easing::OutPow10)
    } else {
        (1500.0, 0.2, Easing::OutQuint)
    };
    let t = elapsed - 50.0;
    if (0.0..duration).contains(&t) {
        draw(
            1.0 + growth * progress(t, duration, Easing::OutQuint),
            1.0 - progress(t, duration, easing),
            SpriteBlend::Additive,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    pen: &mut Pen<'_, '_>,
    _layers: &mut Vec<BlurLayer>,
    ui: Affine,
    [width, height]: [f32; 2],
    _pixel_ratio: f32,
    results: &ResultsSpec,
    fin: &Final,
    r: f64,
) {
    let enter = progress(r - SCORE_START - 80.0, 1000.0, Easing::OutPow10);
    if enter <= 0.0 {
        return;
    }
    let x = width - PANEL_WIDTH / 2.0 + 30.0 * (1.0 - enter);
    let top = super::toolbar_state(r).0 + super::TOOLBAR_HEIGHT;
    let centre = place(ui, x, (height + top - 50.0) / 2.0);
    let rank = fin.rank.min(7);
    let elapsed = r - IMPACT;
    let correction = (rank == 3 && target(fin) > 0.95 && elapsed >= 50.0)
        .then(|| progress(elapsed - 50.0, 2000.0, Easing::Out));
    let assets = pen.assets;
    pen.canvas.tinted(opacity(WHITE, enter), |canvas| {
        backdrop(canvas, centre, grade_glow(rank, elapsed, correction));
        rings(canvas, centre, reveal(fin, r));
        if elapsed >= 0.0 {
            let tex = results.ranks[rank].and_then(|slot| assets.get(slot));
            grade(canvas, assets, tex, centre, fin, elapsed, correction);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::SLOT_WHITE;

    #[test]
    fn miss_corrects_the_animated_a_but_s_stays_out_of_the_ss_region() {
        let mut fin = Final {
            rank: 3,
            accuracy: 0.983,
            ..Default::default()
        };
        assert_eq!(reveal(&fin, FILL_START), 0.0);
        assert!((reveal(&fin, IMPACT + 50.0) - fin.accuracy).abs() < 1e-6);
        assert_eq!(reveal(&fin, IMPACT + 550.0), 0.95);
        fin.accuracy = 0.999;
        fin.rank = 5;
        assert_eq!(reveal(&fin, 6000.0), 0.99);
        fin.rank = 7;
        assert_eq!(reveal(&fin, 6000.0), 1.0);
    }

    #[test]
    fn ss_ring_and_classic_sprite_use_the_right_panel_and_separate_flash() {
        let mut assets = Assets::default();
        assets.textures.push(Some(Tex {
            slot: 7,
            width: 300.0,
            height: 150.0,
        }));
        let mut spec = ResultsSpec::default();
        spec.ranks[7] = Some(0);
        let fin = Final {
            rank: 7,
            accuracy: 1.0,
            ..Default::default()
        };
        let frame = |r| {
            let mut quads = vec![];
            let mut canvas = Canvas::new(&mut quads, SLOT_WHITE);
            let mut pen = Pen {
                canvas: &mut canvas,
                assets: &assets,
                white: SLOT_WHITE,
            };
            draw(
                &mut pen,
                &mut vec![],
                Affine::IDENTITY,
                [1366.0, 768.0],
                1.0,
                &spec,
                &fin,
                r,
            );
            quads
        };
        assert!(frame(320.0).is_empty());
        assert!(frame(IMPACT - 1.0).iter().all(|q| q.tex != 7));
        let flashing = frame(IMPACT + 60.0);
        assert!(
            flashing
                .iter()
                .any(|q| q.tex == 7 && q.blend == SpriteBlend::Additive)
        );
        let final_frame = frame(6000.0);
        let arcs: Vec<_> = final_frame
            .iter()
            .filter(|q| {
                matches!(
                    q.shape,
                    Shape::CircularProgress {
                        rounded_caps: true,
                        ..
                    }
                )
            })
            .collect();
        assert_eq!(arcs.len(), 7);
        assert_eq!(arcs[0].colours[0], rank_colour("D"));
        assert_eq!(arcs[1].colours[0], rank_colour("X"));
        assert_eq!(arcs[6].colours[0], rank_colour("D"));
        let sprite = final_frame.iter().find(|q| q.tex == 7).unwrap();
        let (x, y) = sprite.xform.apply(0.5, 0.5);
        assert!((x - 1096.0).abs() < 0.001 && (y - 379.0).abs() < 0.001);
        assert!((sprite.xform.a - 2.0 * sprite.xform.d).abs() < 0.001);
    }
}
