//! Frame selection — the single source of truth shared by the CPU renderer
//! and the GPU draw list (pitfall §10: one behaviour, two implementations
//! drift; both call [`frame_index`]).

/// Per-element animation timing, resolved once at skin load.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimTiming {
    pub frame_length_ms: f32,
    pub looping: bool,
}

impl AnimTiming {
    /// Note family (note/head/tail/key — lazer LegacyNotePiece requests the
    /// skin-config framerate): a positive `[General] AnimationFramerate`
    /// wins, otherwise all frames play within one second (the `-1`
    /// default). Loops continuously.
    pub fn note_family(frame_count: usize, animation_framerate: Option<i32>) -> Self {
        let fps = match animation_framerate {
            Some(r) if r > 0 => r as f32,
            _ => frame_count.max(1) as f32,
        };
        Self { frame_length_ms: 1000.0 / fps, looping: true }
    }

    /// LN body: fixed 30 ms/frame (lazer LegacyBodyPiece `frameLength: 30`),
    /// plays only while the hold is down — the DRAW SITE gates playback by
    /// passing the hold-elapsed time and clamping to 0 otherwise.
    pub fn hold_body() -> Self {
        Self { frame_length_ms: 30.0, looping: true }
    }

    /// Hit/hold lighting (lazer LegacyHitExplosion / LegacyBodyPiece light):
    /// 60 fps floor with the whole cycle stretched to ~170 ms. One-shot for
    /// the hit explosion (`lightingN`, last frame persists), looping for the
    /// hold glow (`lightingL`).
    pub fn light(frame_count: usize, looping: bool) -> Self {
        Self {
            frame_length_ms: (1000.0f32 / 60.0).max(170.0 / frame_count.max(1) as f32),
            looping,
        }
    }

    /// Stage light: `[Mania] LightFramePerSecond` fps (lazer
    /// LegacyColumnBackground), loops.
    pub fn stage_light(light_frame_per_second: i32) -> Self {
        Self { frame_length_ms: 1000.0 / light_frame_per_second.max(1) as f32, looping: true }
    }
}

/// Element-class timing rule — the ONE place mapping an `ElementKind` to
/// its piece semantics, shared by the CPU renderer and the GPU skin build
/// (pitfall §10: never derive the same rule twice). **逐变体显式臂**（无
/// `_ =>` 通配——新增 ElementKind 时此处在编译期报漏，重构 P2-1）。
pub fn timing_for(
    kind: &crate::skin::ElementKind,
    frame_count: usize,
    layout: &crate::skin::ManiaLayout,
) -> AnimTiming {
    use crate::skin::ElementKind as K;
    match kind {
        K::NoteBody { .. } => AnimTiming::hold_body(),
        // 判定显示（mania-hit*）：固定 20fps 循环（lazer GetAnimation
        // frameLength: 1000/20 逐字——不走 AnimationFramerate）。
        K::Hit0 | K::Hit50 | K::Hit100 | K::Hit200 | K::Hit300 | K::Hit300g => {
            AnimTiming { frame_length_ms: 50.0, looping: true }
        }
        // 血条填充：AnimationFramerate 正值优先/否则全帧一秒（lazer
        // LegacyHealthDisplay applyConfigFrameRate:true + getFrameLength），
        // 恰与 note_family 同式——显式钉死防通配漂移。
        K::ScorebarColour => AnimTiming::note_family(
            frame_count,
            layout.animation_framerate,
        ),
        K::StageLight => AnimTiming::stage_light(layout.light_frame_per_second),
        K::LightingN => AnimTiming::light(frame_count, false),
        K::LightingL => AnimTiming::light(frame_count, true),
        // note_family 默认族：注音键/物件/轨道静态/字体图字/场景静态——
        // 它们即便出现动画帧也按 lazer LegacyNotePiece 的节奏播。
        K::Key { .. }
        | K::KeyDown { .. }
        | K::Note { .. }
        | K::NoteHead { .. }
        | K::NoteTail { .. }
        | K::StageLeft
        | K::StageRight
        | K::StageBottom
        | K::StageHint
        | K::WarningArrow
        | K::ScoreDigit { .. }
        | K::ScoreComma
        | K::ScoreDot
        | K::ScorePercent
        | K::ScoreX
        | K::ComboDigit { .. }
        | K::ScorebarBg
        | K::RankingPanel
        | K::RankingTitle
        | K::RankingGraph
        | K::RankingHit { .. }
        | K::RankingMaxCombo
        | K::RankingAccuracy
        | K::RankingPerfect
        | K::RankingBackgroundOverlay
        | K::RankingGrade { .. }
        | K::RankingRetry
        | K::RankingReplay
        | K::RankingBack
        | K::SongselectTop
        | K::SongselectBottom
        | K::MenuButtonBackground
        | K::SelectionNorecords
        | K::SelectionMode
        | K::SelectionMods
        | K::SelectionRandom
        | K::SelectionOptions
        | K::Star
        | K::ModeManiaSmall
        | K::ModeMania
        | K::Countdown(_)
        | K::PlaySkip
        | K::ScoreEntryGlyph(_)
        | K::ScoreboardExplosion(_)
        | K::EditorRateArrow
        | K::ModIcon(_)
        | K::SelectionTab
        | K::Cursor
        | K::MenuBack
        | K::RankingGradeSmall { .. } => {
            AnimTiming::note_family(frame_count, layout.animation_framerate)
        }
    }
}

/// Deterministic frame pick: pure f(elapsed). Looping wraps (lazer
/// AnimationClockComposite: `current %= Duration`); one-shot clamps so the
/// last frame persists. Negative time clamps to frame 0.
pub fn frame_index(count: usize, timing: AnimTiming, elapsed_ms: f32) -> usize {
    if count == 0 || timing.frame_length_ms <= 0.0 {
        return 0;
    }
    let step = (elapsed_ms / timing.frame_length_ms).floor();
    if step < 0.0 {
        return 0;
    }
    if timing.looping {
        (step as usize) % count
    } else {
        (step as usize).min(count - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOP: AnimTiming = AnimTiming { frame_length_ms: 100.0, looping: true };
    const ONCE: AnimTiming = AnimTiming { frame_length_ms: 100.0, looping: false };

    #[test]
    fn looping_wraps_one_shot_clamps() {
        assert_eq!(frame_index(3, LOOP, 0.0), 0);
        assert_eq!(frame_index(3, LOOP, 250.0), 2, "step floor(2.5)=2");
        assert_eq!(frame_index(3, LOOP, 300.0), 0, "step 3 wraps");
        assert_eq!(frame_index(3, ONCE, 250.0), 2);
        assert_eq!(frame_index(3, ONCE, 900.0), 2, "one-shot persists on the last frame");
        assert_eq!(frame_index(3, LOOP, -50.0), 0, "negative time clamps to frame 0");
        assert_eq!(frame_index(0, LOOP, 100.0), 0, "no frames → 0");
    }

    #[test]
    fn timing_rules_match_lazer_pieces() {
        // Note family: positive AnimationFramerate wins; otherwise all
        // frames within one second.
        assert_eq!(
            AnimTiming::note_family(8, Some(40)),
            AnimTiming { frame_length_ms: 25.0, looping: true }
        );
        assert_eq!(
            AnimTiming::note_family(2, None).frame_length_ms,
            500.0,
            "unset → 2 frames in 1s"
        );
        // LN body: fixed 30ms.
        assert_eq!(AnimTiming::hold_body(), AnimTiming { frame_length_ms: 30.0, looping: true });
        // Lights: 60fps floor, whole cycle ≈170ms; 2 frames → 85ms each.
        assert_eq!(AnimTiming::light(2, false).frame_length_ms, 85.0);
        assert_eq!(AnimTiming::light(20, true).frame_length_ms, 1000.0 / 60.0, "60fps floor");
        assert!(!AnimTiming::light(2, false).looping, "lightingN plays once");
        // Stage light: LightFramePerSecond fps.
        assert_eq!(
            AnimTiming::stage_light(40),
            AnimTiming { frame_length_ms: 25.0, looping: true }
        );
    }

    /// 对拍 v6 通配时代的 timing_for 映射：六个特例规则 + 其余全 note_family。
    #[test]
    fn timing_for_explicit_arms_match_legacy_wildcard() {
        use crate::skin::ElementKind as K;
        let layout = crate::skin::ManiaLayout::default_for(4);
        let family = AnimTiming::note_family(3, layout.animation_framerate);
        for k in crate::skin::all_kinds() {
            let expect = match &k {
                K::NoteBody { .. } => AnimTiming::hold_body(),
                K::Hit0 | K::Hit50 | K::Hit100 | K::Hit200 | K::Hit300 | K::Hit300g => {
                    AnimTiming { frame_length_ms: 50.0, looping: true }
                }
                K::ScorebarColour => AnimTiming::note_family(3, layout.animation_framerate),
                K::StageLight => AnimTiming::stage_light(layout.light_frame_per_second),
                K::LightingN => AnimTiming::light(3, false),
                K::LightingL => AnimTiming::light(3, true),
                _ => family.clone(),
            };
            assert_eq!(timing_for(&k, 3, &layout), expect, "{k:?}");
        }
    }
}
