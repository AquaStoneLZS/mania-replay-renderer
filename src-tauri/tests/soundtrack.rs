//! Export soundtrack across the results segment:
//! the song keeps playing, ducking linearly to 0.7× over the first 300ms of
//! results, then holds until the video ends. A constant (DC) "song" makes
//! the gain readable sample by sample.

use std::{collections::HashMap, sync::atomic::AtomicBool};

use osr_reply_loader::{
    audio::DecodedAudio,
    export::{Timeline, soundtrack},
    session::RenderSession,
    shell::volumes::Volumes,
};

const UNITY: Volumes = Volumes { master: 1.0, music: 1.0, effect: 1.0 };

const OSR: &str =
    "tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr";
const OSU: &str = "tests/fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu";

#[test]
fn song_ducks_to_seventy_percent_through_results() {
    let root = env!("CARGO_MANIFEST_DIR");
    let osr = std::fs::read(format!("{root}/{OSR}")).unwrap();
    let chart = std::fs::read_to_string(format!("{root}/{OSU}")).unwrap()
        .replace("AudioLeadIn: 0", "AudioLeadIn: 1200");
    let images = HashMap::from([("skin.ini".to_string(), b"[Mania]\nKeys: 4\n".to_vec())]);
    let mut session = RenderSession::from_replay(&osr, &chart, images, "").unwrap();
    assert_eq!(session.rate(), 1.0, "NM fixture: samples pass through unstretched");

    // 1 kHz keeps one sample per millisecond; the song outlasts the video.
    let song_ms = f64::from(session.duration_ms()) + 30_000.0;
    session.set_song_ms(song_ms as f32);
    let frames = song_ms as usize;
    let song = DecodedAudio { sample_rate: 1000, channels: 2, frames, samples: vec![0.5; frames * 2] };
    let timeline = Timeline::new(&session, song_ms, false, 60);

    let path = std::env::temp_dir().join(format!("osr-soundtrack-{}.f32le", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let hit = DecodedAudio { sample_rate: 1000, channels: 2, frames: 20, samples: vec![0.25; 40] };
    let confirm = timeline.confirm_ms();
    soundtrack::write_pcm(&timeline, &song, 1.0, 0.0, -1, Some(&hit), &[(confirm, &hit, [1.0; 2], 1.0)], &[], UNITY, &path, &AtomicBool::new(false)).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let left: Vec<f32> = bytes
        .chunks_exact(8)
        .map(|b| f32::from_le_bytes(b[..4].try_into().unwrap()))
        .collect();

    let (confirm, song_start, results_start) = (
        confirm as usize,
        timeline.video_ms(0.0) as usize,
        timeline.results_ms().round() as usize,
    );
    let near = |i: usize, want: f32| {
        assert!((left[i] - want).abs() < 2e-3, "sample {i}: {} ≠ {want}", left[i]);
    };
    near(0, 0.0);
    near(417, 0.25); // audition fade-in
    near(1_000, 0.5);
    near(confirm - 10, 0.05);
    near(confirm, 0.25); // confirmation cue plays during the negative lead-in
    near(confirm + 20, 0.0);
    near(song_start - 1, 0.0);
    near(song_start, 0.5);
    near(results_start - 10, 0.5); // full volume through play
    near(results_start + 150, 0.5 * (1.0 - 0.3 * 0.5)); // halfway down the ramp
    near(results_start + 336, 0.35);
    near(results_start + 337, 0.35 + 0.125);
    near(results_start + 400, 0.35);
    near(left.len() - 1, 0.35); // still playing when the video ends

    let cue = [(timeline.video_ms(1.0), &hit, [0.7; 2], 1.0)];
    for (music, effect, master) in [(1.0, 0.25, 0.5), (0.0, 1.0, 1.0), (1.0, 0.0, 1.0), (1.0, 1.0, 0.0)] {
        soundtrack::write_pcm(
            &timeline, &song, 1.0, 0.0, -1, Some(&hit),
            &[(confirm as f64, &hit, [1.0; 2], 1.0)], &cue,
            Volumes { master, music, effect }, &path, &AtomicBool::new(false),
        ).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let sample = |n: usize| f32::from_le_bytes(bytes[n * 8..n * 8 + 4].try_into().unwrap());
        assert_eq!(sample(1000), master * music * 0.5);
        assert_eq!(sample(confirm), master * effect * 0.25);
        assert_eq!(sample(song_start + 1), master * (music * 0.5 + effect * 0.175));
        assert_eq!(sample(results_start + 337), master * (music * 0.35 + effect * 0.125));
    }
}

#[test]
fn negative_click_starts_music_at_the_offset_landing_sample() {
    use osr_reply_loader::intro::SkipMode;
    let root = env!("CARGO_MANIFEST_DIR");
    let chart = std::fs::read_to_string(format!("{root}/{OSU}")).unwrap()
        .replace("AudioLeadIn: 0", "AudioLeadIn: 6000");
    let mut session = RenderSession::from_auto(&chart, HashMap::new(), 1.0, "").unwrap();
    session.set_skip_mode(SkipMode::At(0.0));
    // The skip replaces the simultaneous confirmation, not two menu hits.
    assert_eq!(session.opening_cues(true).len(), 1);
    session.set_skip_mode(SkipMode::At(5800.0));
    let timeline = Timeline::new(&session, 12_000.0, false, 30);
    let (land, click_video) = timeline.jump().unwrap();
    assert_eq!(click_video, timeline.confirm_ms() + 5800.0);
    assert!(land > 1000.0);
    let at = click_video as usize;
    let samples = (0..12_000).map(|i| i as f32 / 12_000.0).collect();
    let song = DecodedAudio { sample_rate: 1000, channels: 1, frames: 12_000, samples };
    for offset in [-350.0, 0.0, 180.0] {
        let path = std::env::temp_dir().join(format!("osr-jump-{}-{offset}.f32le", std::process::id()));
        soundtrack::write_pcm(&timeline, &song, 1.0, offset, -1, None, &[], &[], UNITY, &path, &AtomicBool::new(false)).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let sample = |n: usize| f32::from_le_bytes(bytes[n * 8..n * 8 + 4].try_into().unwrap());
        assert_eq!(sample(at - 1), song.samples[(-201.0 - offset).max(0.0) as usize]);
        for n in [0, 1, 1000] {
            assert_eq!(sample(at + n), song.samples[(land - offset) as usize + n]);
        }
    }
}

/// The `.osr` header's mod mask offset (mode, version, three strings,
/// six counts, score, combo, perfect).
fn mods_offset(osr: &[u8]) -> usize {
    let mut i = 5;
    for _ in 0..3 {
        if osr[i] == 0x0b {
            i += 1;
            let (mut len, mut shift) = (0usize, 0);
            loop {
                let b = osr[i];
                i += 1;
                len |= usize::from(b & 0x7f) << shift;
                shift += 7;
                if b < 0x80 { break; }
            }
            i += len;
        } else {
            i += 1;
        }
    }
    i + 12 + 4 + 2 + 1
}

/// Stable-style NC: the whole rate resamples (osu
/// wiki: NC is DT with a higher pitch) and Nightcore's beat plays from the
/// skin's `nightcore-*` samples; plain DT keeps stretching with no beat.
#[test]
fn stable_nightcore_resamples_and_beats() {
    use osr_reply_loader::mods::bits::{DOUBLE_TIME, NIGHTCORE};
    let root = env!("CARGO_MANIFEST_DIR");
    let mut osr = std::fs::read(format!("{root}/{OSR}")).unwrap();
    let chart = std::fs::read_to_string(format!("{root}/{OSU}")).unwrap();
    let at = mods_offset(&osr);
    let session = |osr: &[u8]| {
        let images = HashMap::from([("skin.ini".to_string(), b"[Mania]\nKeys: 4\n".to_vec())]);
        RenderSession::from_replay(osr, &chart, images, "").unwrap()
    };

    osr[at..at + 4].copy_from_slice(&(DOUBLE_TIME as i32).to_le_bytes());
    let dt = session(&osr);
    assert_eq!(dt.rate(), 1.5);
    assert_eq!(dt.music_frequency(), 1.0, "DT stretches");
    let hits = dt.gameplay_audio();
    assert!(!hits.cues.is_empty());
    assert!(hits.sounds.iter().all(|name| name.starts_with("hit:")), "DT has no NC beat");

    osr[at..at + 4].copy_from_slice(&((DOUBLE_TIME | NIGHTCORE) as i32).to_le_bytes());
    let nc = session(&osr);
    assert_eq!(nc.rate(), 1.5);
    assert_eq!(nc.music_frequency(), 1.5, "NC resamples the whole rate");
    let audio = nc.gameplay_audio();
    assert_eq!(&audio.sounds[..4], ["nightcore-hat", "nightcore-clap", "nightcore-kick", "nightcore-finish"]);
    assert_eq!(&audio.sounds[4..], hits.sounds);
    assert_eq!(audio.cues.iter().filter(|c| c.sound >= 4).count(), hits.cues.len());
    let (start, end) = (f64::from(nc.play_start_ms()), f64::from(nc.duration_ms()));
    assert!(audio.cues.iter().filter(|c| c.sound < 4).all(|c| c.time >= start && c.time < end && c.rate == 1.0));
    assert!(audio.cues.iter().any(|c| c.sound == 2), "kicks sound");
}
