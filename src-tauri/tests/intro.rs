use std::collections::HashMap;

use osr_reply_loader::{
    gpu::{SLOT_WHITE, score_meter::Mode, songselect_draw::c},
    intro::{ACTION_END_MS, Action, Audition, Selection},
    session::{RenderSession, SceneFrame},
};

#[test]
fn recorded_intro_replays_after_seek_and_returns_to_matched_difficulty() {
    let actions = [
        Action { time_ms: 500.0, row: 2, expanded: false },
        Action { time_ms: 1_800.0, row: 7, expanded: true },
    ];
    let collapsed = Selection::at(1_500.0, 2, &actions);
    assert!(!collapsed.expanded && collapsed.reveal < 0.01);
    let browsed = Selection::at(2_800.0, 2, &actions);
    assert_eq!(browsed.row, 7);
    assert!(browsed.scroll > 350.0);
    let confirmed = Selection::at(ACTION_END_MS + 350.0, 2, &actions);
    assert_eq!(confirmed.row, 2);
    // Back on the matched row, scrolled (nearly) to centre it on screen.
    assert!(confirmed.expanded && (confirmed.scroll - 2.0 * c::PITCH_AFTER_DIFF).abs() < 30.0);
    let seek = Selection::at(1_500.0, 2, &actions);
    assert_eq!((seek.row, seek.reveal), (collapsed.row, collapsed.reveal));
}

#[test]
fn audition_respects_preview_time_fallback_and_short_tracks() {
    let full = Audition::new(12_000, 30_000.0, f64::from(c::CONFIRM_MS) / 1.5);
    assert_eq!(full.source_ms, 12_000.0);
    assert_eq!(full.end_ms, 2800.0);
    assert_eq!(full.gain(full.fade_in_ms / 2.0), 0.5);
    assert!((full.gain(full.end_ms - 20.0) - 0.2).abs() < 1e-5);
    let short = Audition::new(-1, 120.0, 5_000.0);
    assert_eq!((short.source_ms, short.end_ms), (48.0, 72.0));
    assert_eq!(short.gain(72.0), 0.0);
}

#[test]
fn real_replay_meter_modes_draw_distinct_bottom_overlays() {
    let replay = include_bytes!(
        "fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr"
    );
    let chart = include_str!("fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu");
    let mut session = RenderSession::from_replay(replay, chart, HashMap::new(), "").unwrap();
    let now = session.first_hit_ms() + 1_500.0;
    let mut frame = |mode, at| {
        session.set_score_meter(mode, 1.0);
        session.prepare_gpu(SceneFrame::Play(at));
        session.gpu_frame().unwrap().sprites.iter()
            .filter(|p| p.tex == SLOT_WHITE && p.dst[1] > 1_020.0)
            .map(|p| (p.dst, p.tint)).collect::<Vec<_>>()
    };
    let off = frame(Mode::Off, now);
    let ur = frame(Mode::Error, now);
    let colour = frame(Mode::Colour, now);
    assert!(ur.len() > off.len());
    assert!(colour.len() > off.len());
    assert_ne!(ur, colour);
    let mut close_marks = ur.iter()
        .filter(|(dst, _)| dst[2] == 1.875 * 1080.0 / 480.0 && (940.0..980.0).contains(&dst[0]))
        .map(|(dst, _)| dst[0]).collect::<Vec<_>>();
    close_marks.sort_by(f32::total_cmp);
    close_marks.dedup();
    assert!(close_marks.len() >= 3, "timing marks should retain their positions near zero");
    frame(Mode::Error, now + 2_000.0);
    assert_eq!(frame(Mode::Error, now), ur);
}
