//! The play window keeps the song's opening and ends after the last
//! visible note. Real replay fixture (AGENTS.md §6).

use std::collections::HashMap;

use osr_reply_loader::session::{RenderSession, SceneFrame};

const OSR: &str =
    "tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr";
const OSU: &str = "tests/fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu";

fn session() -> RenderSession {
    session_with_lead_in(0)
}

fn session_with_lead_in(lead_in_ms: u32) -> RenderSession {
    session_with_opening(lead_in_ms, 0, 0)
}

fn session_with_opening(lead_in_ms: u32, countdown: i32, offset: i32) -> RenderSession {
    let root = env!("CARGO_MANIFEST_DIR");
    let osr = std::fs::read(format!("{root}/{OSR}")).unwrap();
    let chart = std::fs::read_to_string(format!("{root}/{OSU}")).unwrap();
    let images = HashMap::from([("skin.ini".to_string(), b"[Mania]\nKeys: 4\n".to_vec())]);
    let chart = chart.replace("AudioLeadIn: 0", &format!("AudioLeadIn: {lead_in_ms}"))
        .replace("Countdown: 0", &format!("Countdown: {countdown}\nCountdownOffset: {offset}"));
    RenderSession::from_replay(&osr, &chart, images, "").unwrap()
}

#[test]
fn countdown_cues_depend_on_the_chart_flag_and_remaining_beats() {
    assert!(session().opening_cues(false).is_empty());
    let enabled = session_with_opening(0, 1, 0).opening_cues(false);
    assert_eq!(enabled.last().unwrap().sample, "gos");
    assert!(enabled.windows(2).all(|pair| pair[0].time_ms < pair[1].time_ms));
    assert!(session_with_opening(0, 1, 10).opening_cues(false).is_empty());
}

#[test]
fn play_window_brackets_the_notes_on_screen() {
    let mut s = session();
    let first = s.first_hit_ms();
    let last = s.last_hit_ms();
    assert_eq!(first, 3793.0, "fixture's first object");

    assert_eq!(s.play_start_ms(), 0.0, "the opening stays intact");

    // The last note leaves around its hit (or by the tail fade, +500ms);
    // the window ends 1s after that.
    let end = s.duration_ms();
    let tail = end - last;
    assert!((850.0..=1520.0).contains(&tail), "end − last = {tail}");

    // Audio cap: ample audio keeps the full 1s; a song ending inside the
    // 1s keeps up to the song's end; a song ending before the last note
    // leaves never cuts the note (silent pad).
    let notes_gone = end - 1000.0;
    assert_eq!(s.set_song_ms(end + 60_000.0), end);
    assert_eq!(s.set_song_ms(notes_gone + 400.0), notes_gone + 400.0);
    assert_eq!(s.set_song_ms(notes_gone - 2000.0), notes_gone);
    assert_eq!(s.set_song_ms(f32::NAN), notes_gone, "non-finite length ignored");
}

#[test]
fn seeking_back_across_a_hit_matches_forward_play_even_within_one_ms() {
    for mode in ["v1", "v2", "lazer"] {
        let mut s = session();
        s.set_score_mode(mode).unwrap();
        s.prepare_gpu(SceneFrame::Play(15_000.0));
        let hit = s.first_hit_ms() + s.render_state()["judgements"][0][0].as_f64().unwrap() as f32;
        for delta in [0.5, 1.0, 1.5, 2.0] {
            s.prepare_gpu(SceneFrame::Play(0.0));
            s.prepare_gpu(SceneFrame::Play(hit - delta));
            let before = s.render_state();
            assert!(before["judgements"].as_array().unwrap().is_empty(), "{mode}");
            s.prepare_gpu(SceneFrame::Play(hit));
            let at_hit = s.render_state();
            assert!(!at_hit["judgements"].as_array().unwrap().is_empty(), "{mode}");
            s.prepare_gpu(SceneFrame::Play(hit - delta));
            assert_eq!(s.render_state(), before, "{mode} rewind {delta} ms");
            s.prepare_gpu(SceneFrame::Play(hit));
            assert_eq!(s.render_state(), at_hit, "{mode} replay {delta} ms");
        }
    }
}

#[test]
fn lazer_hud_history_rebuilds_after_a_backward_seek() {
    use osr_reply_loader::{
        lazer_play::{SceneSpec, Settings, spec::StageSpec},
        session::{RenderMode, SceneFrame},
    };

    let mut session = session();
    // Switching from a previously advanced stable session must recover
    // the entire lazer HUD prefix as well.
    let early = 15_000.0;
    session.prepare_gpu(SceneFrame::Play(early));
    assert!(session.lazer_hud_events().is_empty());
    session.set_render_mode(RenderMode::Lazer);
    session.set_lazer_scene(SceneSpec::new(StageSpec::unskinned(4), Settings::default())).unwrap();
    session.prepare_gpu(SceneFrame::Play(early));
    let first: Vec<_> = session.lazer_hud_events().iter()
        .map(|entry| (entry.time, entry.values.clone(), entry.pp))
        .collect();
    assert!(!first.is_empty());
    assert!(first.iter().any(|(_, _, pp)| pp.is_some_and(|pp| pp > 0)));
    assert!(first.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    session.prepare_gpu(SceneFrame::Play(45_000.0));
    assert!(session.lazer_hud_events().len() > first.len());
    session.prepare_gpu(SceneFrame::Play(early));
    let rebuilt: Vec<_> = session.lazer_hud_events().iter()
        .map(|entry| (entry.time, entry.values.clone(), entry.pp))
        .collect();
    assert_eq!(rebuilt, first);
}

#[test]
fn lazer_scroll_override_survives_scene_loading_and_resets_to_its_default() {
    use osr_reply_loader::{
        lazer_play::{SceneSpec, Settings, spec::StageSpec},
        session::{RenderMode, SceneFrame},
    };

    let mut session = session();
    session.set_render_mode(RenderMode::Lazer);
    let spec = SceneSpec::new(StageSpec::unskinned(4), Settings { scroll_speed: 23.5, ..Settings::default() });
    let now = session.first_hit_ms() - 200.0;
    let quads = |session: &mut RenderSession| {
        session.prepare_gpu(SceneFrame::Play(now));
        session.gpu_frame().unwrap().quads.to_vec()
    };

    session.set_scroll_setting(Some(16.0)).unwrap();
    session.set_lazer_scene(spec.clone()).unwrap();
    let slow = quads(&mut session);
    session.set_scroll_setting(Some(32.0)).unwrap();
    let integer = quads(&mut session);
    session.set_scroll_setting(Some(32.1)).unwrap();
    let fast = quads(&mut session);
    assert_ne!(fast, slow);
    assert_ne!(fast, integer);
    session.set_lazer_scene(spec).unwrap();
    assert_eq!(quads(&mut session), fast);
    session.set_scroll_setting(None).unwrap();
    let default = quads(&mut session);
    assert_ne!(default, fast);
    session.set_scroll_setting(Some(23.5)).unwrap();
    assert_eq!(quads(&mut session), default);
}

#[test]
fn lazer_track_fills_end_at_score_completion_and_return_after_rewind() {
    use osr_reply_loader::{
        gpu::{SLOT_WHITE, SpriteBlend},
        lazer_play::{SceneSpec, Settings, spec::{Piece, StageSpec}},
        session::{RenderMode, SceneFrame},
    };

    for piece in [Piece::Default, Piece::Argon] {
        let mut session = session();
        session.set_render_mode(RenderMode::Lazer);
        let mut stage = StageSpec::unskinned(4);
        stage.pieces.stage_background = piece;
        stage.pieces.column_background = piece;
        session.set_lazer_scene(SceneSpec::new(stage, Settings::default())).unwrap();
        let during_play = session.first_hit_ms();
        let after_completion = session.last_hit_ms() + 2000.0;
        let fills = |session: &mut RenderSession, now| {
            session.prepare_gpu(SceneFrame::Play(now));
            session.gpu_frame().unwrap().quads.iter().filter(|quad| {
                quad.tex == SLOT_WHITE && quad.blend == SpriteBlend::Normal && (quad.xform.d.abs() - 1080.0).abs() < 0.01
            }).count()
        };
        let original = fills(&mut session, during_play);
        assert!(original >= 4, "{piece:?} needs visible track fills during play");
        assert_eq!(fills(&mut session, after_completion), 0, "{piece:?} retains a track fill");
        assert_eq!(fills(&mut session, during_play), original);
    }
}

#[test]
fn chart_lead_in_and_select_layer_share_the_play_clock() {
    use osr_reply_loader::{
        export::Timeline,
        gpu::{SLOT_STATIC, songselect_draw::c},
        session::SceneFrame,
    };

    let mut session = session_with_lead_in(2400);
    assert_eq!(session.play_start_ms(), -2400.0);
    let timeline = Timeline::new(&session, f64::from(session.duration_ms()), true, 60);
    assert_eq!(timeline.confirm_ms(), 4200.0);
    assert_eq!(timeline.video_ms(0.0), 6600.0);
    assert!(matches!(timeline.frame(252), SceneFrame::Play(ms) if ms == -2400.0));
    session.prepare_gpu(timeline.frame(252));
    let sprites = session.gpu_frame().unwrap().sprites;
    assert_eq!(sprites[2].tex, SLOT_STATIC);
    assert_eq!(sprites[2].tint, [0.0; 4], "select pixels survive confirmation");
    session.prepare_gpu(SceneFrame::Play(-2400.0 + c::TRANSITION_MS / 2.0));
    let layer = &session.gpu_frame().unwrap().sprites[2];
    assert_eq!(layer.tex, SLOT_STATIC);
    assert!((0.8..1.0).contains(&layer.tint[3]), "background settles gradually");
    session.prepare_gpu(SceneFrame::Play(-2400.0 + c::TRANSITION_MS));
    let layer = &session.gpu_frame().unwrap().sprites[0];
    assert_eq!(layer.tex, SLOT_STATIC);
    assert_eq!(layer.tint, [1.0; 4]);
}

/// The Auto play an export renders (no replay): the generated presses score
/// a perfect play at the given rate.
#[test]
fn auto_session_plays_a_chart_perfectly() {
    let root = env!("CARGO_MANIFEST_DIR");
    let chart = std::fs::read_to_string(format!("{root}/{OSU}")).unwrap();
    let images = HashMap::from([("skin.ini".to_string(), b"[Mania]\nKeys: 4\n".to_vec())]);
    let mut s = RenderSession::from_auto(&chart, images, 1.5, "").unwrap();
    assert_eq!(s.rate(), 1.5);
    s.prepare_gpu(SceneFrame::Play(s.duration_ms() - 1.0));
    let state = s.render_state();
    let counts: Vec<u64> = state["counts"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap()).collect();
    assert!(counts[0] > 1000 && counts[1..].iter().all(|&n| n == 0), "{counts:?}");
    assert_eq!(state["score"], 1_000_000);
}

/// Presses are a 16-bit mask, so Auto refuses a chart it cannot press.
#[test]
fn auto_session_refuses_more_keys_than_a_press_mask_holds() {
    let root = env!("CARGO_MANIFEST_DIR");
    let chart = std::fs::read_to_string(format!("{root}/{OSU}")).unwrap();
    let with_keys = |keys: u32| {
        let chart = chart.replace("CircleSize:4", &format!("CircleSize:{keys}"));
        assert!(chart.contains(&format!("CircleSize:{keys}")));
        RenderSession::from_auto(&chart, HashMap::new(), 1.0, "").map(|_| ())
    };
    assert_eq!(with_keys(16), Ok(()));
    assert_eq!(with_keys(17).unwrap_err(), "notes: unsupported key count: 17K (at most 16K)");
    assert!(with_keys(100_000_000).is_err(), "refused before anything is sized by it");
}
