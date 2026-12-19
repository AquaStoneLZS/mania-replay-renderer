//! B3 acceptance: real-fixture parsing + round-trip (AGENTS.md §6).
//!
//! Fixtures are real osu!stable mania replays copied from the YAVSRG repo
//! (MIT) `prelude/tests/Data/` — attribution in docs/reference/sources.md.
//! Header expectations below were verified byte-level with an independent
//! Python probe before the parser was written, and the two replays are the
//! same ones prelude's parity tests use.

use osr_reply_loader::osr::Replay;

const HEHEHE: &str = "tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr";
const DONUT: &str = "tests/fixtures/Percyqaz - Hachi - DONUT HOLE [Filling] (2024-09-30) OsuMania.osr";

fn load(relative: &str) -> Vec<u8> {
    std::fs::read(relative)
        .unwrap_or_else(|e| panic!("cannot read {relative}: {e} (run tests from the crate root)"))
}

#[test]
fn parse_hehehe_header() {
    let r = Replay::parse(&load(HEHEHE)).unwrap();
    assert_eq!(r.mode, 3);
    assert_eq!(r.osu_version, 20230814);
    assert_eq!(r.player_name, "Lylcaruis");
    assert_eq!(r.mods, 0);
    assert_eq!(
        (
            r.count_300,
            r.count_100,
            r.count_50,
            r.count_geki,
            r.count_katu,
            r.count_miss
        ),
        (735, 69, 21, 1263, 271, 34)
    );
    assert_eq!(r.total_score, 725_496);
    assert_eq!(r.max_combo, 679);
    assert!(!r.full_combo);
    assert!(r.score_id > 0);
    assert!(r.score_info_json.is_none(), "stable replays have no ScoreInfo");
}

#[test]
fn parse_donut_header() {
    let r = Replay::parse(&load(DONUT)).unwrap();
    assert_eq!(r.mode, 3);
    assert_eq!(r.player_name, "Percyqaz");
    assert_eq!(r.mods, 0x40, "DT = 1<<6");
    assert_eq!(
        (
            r.count_300,
            r.count_100,
            r.count_50,
            r.count_geki,
            r.count_katu,
            r.count_miss
        ),
        (772, 3, 1, 1315, 40, 5)
    );
    assert_eq!(r.total_score, 949_009);
    assert_eq!(r.max_combo, 1459);
}

#[test]
fn parse_hehehe_frames() {
    let r = Replay::parse(&load(HEHEHE)).unwrap();
    // 11639 comma segments in the raw text, last one empty.
    assert_eq!(r.frames.len(), 11_638);
    // Leading dummy cursor frames, then gameplay; trailing mania marker.
    assert_eq!(r.frames[0].delta_ms, 0);
    assert_eq!(r.frames[0].x, 256.0);
    assert_eq!(r.frames[0].y, -500.0);
    let last = r.frames.last().unwrap();
    assert_eq!(last.delta_ms, -12345, "mania terminator frame");
    assert_eq!(last.buttons, 3_523_118, "RNG seed rides in the buttons slot");
    assert_eq!(r.mania_rng_seed(), Some(3_523_118));
}

#[test]
fn mania_keymask_lives_in_x_field() {
    // The decisive stable-mania quirk: during play the x field carries the
    // pressed-column bitmask (prelude decodes it from there), y is cursor
    // noise, buttons stay 0 outside the terminator.
    let r = Replay::parse(&load(DONUT)).unwrap();
    let mid = &r.frames[1000..1010];
    let keymasks: Vec<i32> = mid.iter().map(|f| f.x as i32).collect();
    assert!(
        keymasks.iter().any(|m| *m > 0 && *m < 256),
        "expected 4K keymasks mid-replay, got {keymasks:?}"
    );
    for f in &r.frames[..r.frames.len() - 1] {
        assert_eq!(f.buttons, 0, "non-terminator frames must have buttons == 0");
    }
}

#[test]
fn round_trip_fixtures() {
    for name in [HEHEHE, DONUT] {
        let a = Replay::parse(&load(name)).unwrap();
        let bytes = a.write().unwrap();
        let b = Replay::parse(&bytes).unwrap();
        assert_eq!(a, b, "semantic round-trip failed for {name}");
    }
}

#[test]
fn round_trip_synthetic_with_score_info() {
    // Covers paths the stable fixtures don't: empty strings, an empty-frame
    // replay, and the lazer ScoreInfo block.
    let original = Replay {
        mode: 3,
        osu_version: 20240820,
        beatmap_md5: String::new(),
        player_name: "tester".into(),
        replay_md5: "deadbeef".into(),
        count_300: 1,
        count_100: 2,
        count_50: 3,
        count_geki: 4,
        count_katu: 5,
        count_miss: 6,
        total_score: 1_000_000,
        max_combo: 727,
        full_combo: true,
        mods: 0x40 | 0x100, // DT | NC-style bits, raw value round-trips
        lifebar_raw: "3806|1,5928|1".into(),
        timestamp_ticks: 638_633_036_680_344_870,
        frames: vec![],
        score_id: 0,
        score_info_json: Some(r#"{"mods":[{"acronym":"DT"}]}"#.into()),
    };
    let bytes = original.write().unwrap();
    let parsed = Replay::parse(&bytes).unwrap();
    assert_eq!(original, parsed);
}
