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
    for (height, size, scale) in [
        (720, (1280, 720), 2.0 / 3.0),
        (1080, (1920, 1080), 1.0),
        (1440, (2560, 1440), 4.0 / 3.0),
        (2160, (3840, 2160), 2.0),
    ] {
        let video = VideoSettings::new(height, 240, 200).unwrap();
        assert_eq!((video.size(), video.render_scale()), (size, scale));
    }
    for height in [240, 900, 1200, 4320] {
        assert!(VideoSettings::new(height, 60, 12).is_err(), "{height}p is not offered");
    }
    assert!(VideoSettings::new(1080, 0, 12).is_err());
    assert!(VideoSettings::new(1080, 241, 12).is_err());
    assert!(VideoSettings::new(1080, 60, 0).is_err());
    assert!(VideoSettings::new(1080, 60, 201).is_err());
}

#[test]
fn monitor_resolutions_choose_their_own_canvas() {
    for (canvas, sizes) in [
        (1440, [(1024, 768), (1280, 960), (1440, 1080), (1600, 1200), (1920, 1440), (2048, 1536)]),
        (1728, [(1280, 800), (1440, 900), (1680, 1050), (1920, 1200), (2560, 1600), (3840, 2400)]),
    ] {
        for (w, h) in sizes {
            let video = VideoSettings::from_size(w, h, 60, 8).unwrap();
            assert_eq!(video.size(), (w, h));
            assert_eq!(video.aspect.width(), canvas);
            assert_eq!((video.render_scale() * canvas as f32).round() as u32, w);
        }
    }
    for (w, h) in [(0, 0), (1600, 1080), (800, 600), (1920, 1199), (u32::MAX, u32::MAX)] {
        assert!(VideoSettings::from_size(w, h, 60, 8).is_err());
    }
}

#[test]
fn every_preset_has_a_native_target_and_can_pack_nv12() {
    let presets: HashMap<osr_reply_loader::render::AspectRatio, Vec<u32>> =
        serde_json::from_str(include_str!("../../src/video-presets.json")).unwrap();
    for (aspect, heights) in presets {
        for height in heights {
            let mut video = VideoSettings::for_aspect(aspect, height, 60, 8).unwrap();
            let output = video.size();
            for supersample in [false, true] {
                video.supersample = supersample;
                let scale = video.render_scale();
                let [w, h] = aspect.canvas().map(|v| (v * scale).round() as u32);
                let expected = if supersample && height < 1080 { (aspect.width(), 1080) } else { output };
                assert_eq!((w, h), expected);
                assert_eq!(video.size(), output);
                // Each full-power NV12 kernel invocation packs a 4x2 tile.
                assert_eq!((w % 4, h % 2), (0, 0));
            }
        }
    }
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
