//! B4 acceptance: parse the three real mania charts committed as fixtures
//! (YAVSRG repo, MIT) and spot-check known values (AGENTS.md §6 解析层:
//! 谱面解析对照已知谱抽查). Ground truth was established with an independent
//! Python probe before the parser was written.

use osr_reply_loader::osu::{Beatmap, ObjectKind, TimingPoint};

const HEHEHE: &str = "tests/fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu";
const DONUT: &str = "tests/fixtures/Hachi - DONUT HOLE (Raveille) [Filling].osu";
const BACKBEAT: &str = "tests/fixtures/Camellia - Backbeat Maniac (Evening) [Rewind VIP].osu";

fn load(relative: &str) -> Beatmap {
    let text = std::fs::read_to_string(relative)
        .unwrap_or_else(|e| panic!("cannot read {relative}: {e} (run tests from the crate root)"));
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    Beatmap::parse(text).unwrap_or_else(|e| panic!("parse failed for {relative}: {e}"))
}

fn kind_counts(map: &Beatmap) -> (usize, usize, usize, usize) {
    let mut circle = 0;
    let mut slider = 0;
    let mut spinner = 0;
    let mut hold = 0;
    for o in &map.hit_objects {
        match o.kind {
            ObjectKind::Circle { .. } => circle += 1,
            ObjectKind::Slider { .. } => slider += 1,
            ObjectKind::Spinner { .. } => spinner += 1,
            ObjectKind::Hold { .. } => hold += 1,
        }
    }
    (circle, slider, spinner, hold)
}

#[test]
fn hehehe_difficulty_and_counts() {
    let m = load(HEHEHE);
    assert_eq!(m.mode, 3);
    assert_eq!(m.circle_size, 4.0);
    assert_eq!(m.overall_difficulty, 8.0);
    assert_eq!(m.hp_drain, 8.0);
    assert_eq!(m.approach_rate, 5.0);
    assert_eq!(m.audio_filename, "audio.mp3");
    assert_eq!(m.title, "He He He");
    assert_eq!(m.version, "SPEEEDDD!!!");
    assert_eq!(m.hit_objects.len(), 2393);
    assert_eq!(kind_counts(&m), (2341, 0, 0, 52));
}

#[test]
fn hehehe_timing_and_first_object() {
    let m = load(HEHEHE);
    assert_eq!(m.timing_points.len(), 1);
    assert_eq!(
        m.timing_points[0],
        TimingPoint::Uninherited {
            time_ms: 3794.0,
            beat_length: 237.154_150_197_628,
            meter: 4,
            sample_set: 2,
            sample_index: 0,
            volume: 100,
            effects: 0,
        }
    );
    // First object sits BEFORE the timing red line (3793 < 3794) — this is
    // why the parser must not assume objects follow timing.
    let first = &m.hit_objects[0];
    assert_eq!(first.time_ms, 3793);
    assert_eq!(first.x, 64);
    assert!(matches!(first.kind, ObjectKind::Circle { .. }));
    assert_eq!(m.column_of(first), 0);
}

#[test]
fn donut_hole_ln_heavy() {
    let m = load(DONUT);
    assert_eq!(m.overall_difficulty, 6.0);
    assert_eq!(m.hp_drain, 7.0);
    assert_eq!(m.hit_objects.len(), 2136);
    assert_eq!(kind_counts(&m), (500, 0, 0, 1636));
    assert_eq!(m.timing_points.len(), 17);
    // One red line carries a near-infinite beat length (9999999999999);
    // it must survive parsing untouched.
    assert!(m.timing_points.iter().any(|tp| matches!(
        tp,
        TimingPoint::Uninherited { time_ms: 160579.0, beat_length, .. } if *beat_length == 9_999_999_999_999.0
    )));
    for o in &m.hit_objects {
        if let ObjectKind::Hold { end_ms, .. } = &o.kind {
            assert!(*end_ms >= o.time_ms, "hold end before head at {}", o.time_ms);
        }
    }
}

#[test]
fn backbeat_survives_sv_storm() {
    // 11962 timing points (scroll-velocity heavy) — parser stress test.
    let m = load(BACKBEAT);
    assert_eq!(m.hp_drain, 8.5, "decimal HP must parse as float");
    assert_eq!(m.hit_objects.len(), 2311);
    assert_eq!(kind_counts(&m), (2041, 0, 0, 270));
    assert_eq!(m.timing_points.len(), 11_962);
}

#[test]
fn columns_stay_within_key_count_and_times_sorted() {
    for name in [HEHEHE, DONUT, BACKBEAT] {
        let m = load(name);
        for o in &m.hit_objects {
            assert!(m.column_of(o) < 4, "column out of 4K range in {name}");
        }
        assert!(
            m.hit_objects
                .windows(2)
                .all(|w| w[0].time_ms <= w[1].time_ms),
            "objects not time-sorted in {name}"
        );
        assert!(
            m.timing_points
                .windows(2)
                .all(|w| w[0].time_ms() <= w[1].time_ms()),
            "timing points not time-sorted in {name}"
        );
    }
}

#[test]
fn error_cases() {
    // Negative object time is rejected (prelude RejectOutOfRange(0, inf)).
    assert!(Beatmap::parse("[HitObjects]\n64,192,-1,1,0,0:0:0:0:\n").is_err());
    // Timing point with exactly 3 fields is rejected (osu! rule).
    assert!(Beatmap::parse("[TimingPoints]\n100,500,4\n").is_err());
    // Hold without an end-time field is rejected.
    assert!(Beatmap::parse("[HitObjects]\n64,192,100,128,0\n").is_err());
    // Defaults apply instead of errors: no Mode → 0, no difficulty → 5.0.
    let empty = Beatmap::parse("[General]\nAudioFilename: a.mp3\n").unwrap();
    assert_eq!(empty.mode, 0);
    assert_eq!(empty.overall_difficulty, 5.0);
    assert_eq!(empty.hit_objects.len(), 0);
}
