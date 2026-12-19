//! Export video settings (resolution / frame rate / bitrate): accepted
//! ranges, output size, and a frame count that follows the frame rate.

use std::collections::HashMap;

use osr_reply_loader::{
    export::{Timeline, VideoSettings},
    session::{RenderSession, SceneFrame},
};

#[test]
fn video_settings_validate_ranges_and_size() {
    assert!(!VideoSettings::default().full_power);
    assert_eq!(VideoSettings::default(), VideoSettings::new(1080, 60, 12).unwrap());
    assert_eq!(VideoSettings::new(1080, 60, 12).unwrap().size(), (1920, 1080));
    assert_eq!(VideoSettings::new(720, 30, 8).unwrap().size(), (1280, 720));
    assert!(VideoSettings::new(240, 240, 200).is_err(), "only 1080p/720p");
    assert!(VideoSettings::new(1080, 0, 12).is_err());
    assert!(VideoSettings::new(1080, 241, 12).is_err());
    assert!(VideoSettings::new(1080, 60, 0).is_err());
    assert!(VideoSettings::new(1080, 60, 201).is_err());
}

#[test]
fn timeline_frames_follow_the_frame_rate() {
    let root = env!("CARGO_MANIFEST_DIR");
    let osr = std::fs::read(format!(
        "{root}/tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr"
    ))
    .unwrap();
    let chart = std::fs::read_to_string(format!(
        "{root}/tests/fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu"
    ))
    .unwrap();
    let images = HashMap::from([("skin.ini".to_string(), b"[Mania]\nKeys: 4\n".to_vec())]);
    let session = RenderSession::from_replay(&osr, &chart, images, "").unwrap();
    let song_ms = f64::from(session.duration_ms()) + 10_000.0;
    let at60 = Timeline::new(&session, song_ms, false, 60);
    let at120 = Timeline::new(&session, song_ms, false, 120);
    assert_eq!(at120.fps(), 120);
    assert!(at120.frames().abs_diff(at60.frames() * 2) <= 1);
    // Frame 2k at 120fps shows the same instant as frame k at 60fps.
    let k = at60.frames() / 2;
    let instant = |f: SceneFrame| match f {
        SceneFrame::Select(t) => ("select", t),
        SceneFrame::Play(t) => ("play", t),
        SceneFrame::Results(t) => ("results", t),
    };
    assert_eq!(instant(at60.frame(k)), instant(at120.frame(2 * k)));
}
