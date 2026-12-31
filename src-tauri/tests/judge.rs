//! Stable mania judgement windows + the full judge pipeline.
//!
//! The decisive tests are the two parity cases: judge the real fixture
//! replays against their charts and require the produced judgement counts
//! to match the counts stored in each `.osr` header, 100% (AGENTS.md §6).
//! These are the same two replays prelude's own parity tests use — He He He
//! at 1.0x and DONUT HOLE at 1.5x (DT).

use md5::{Digest, Md5};
use osr_reply_loader::judge::{
    ScrollModel,
    decode_osr_key_events, note_data, ManiaJudge, Processor, WindowMode, DEFAULT_JUDGEMENT,
};
use osr_reply_loader::osr::Replay;
use osr_reply_loader::osu::Beatmap;

const HEHEHE_OSU: &str = "tests/fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu";
const HEHEHE_OSR: &str =
    "tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr";
const DONUT_OSU: &str = "tests/fixtures/Hachi - DONUT HOLE (Raveille) [Filling].osu";
const DONUT_OSR: &str =
    "tests/fixtures/Percyqaz - Hachi - DONUT HOLE [Filling] (2024-09-30) OsuMania.osr";

fn load_chart(path: &str) -> Beatmap {
    let text = std::fs::read_to_string(path).unwrap();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    Beatmap::parse(text).unwrap()
}

fn load_replay(path: &str) -> Replay {
    let bytes = std::fs::read(path).unwrap();
    Replay::parse(&bytes).unwrap()
}

#[test]
fn windows_at_od8() {
    let j = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    assert_eq!(j.od, 8.0);
    // stable 整数域链：w = (int)(公式 × mod × rate)；误差与窗口
    // 都是**整数 ms**（谱面轴），比较 `|err| <= w`。od8：300g=16、300=40、
    // 200=73、100=103、50=127、miss=164；note 界 = (miss 窗, w_ok−1)——
    // 晚侧"短 1ms"怪规则的减一落在**整数域**。
    assert_eq!(
        (j.note_windows().0, j.note_windows().1),
        (-164.0, 102.0),
        "note window = miss 窗 / w_ok−1（整数域减一）"
    );
    // Release before the early 50 boundary drops the hold.
    assert_eq!((j.release_windows().0, j.release_windows().1), (-127.0, 102.0));
    // 整数误差边界（NM、rate=1）：16 仍 300g、17 落 300；102 仍 100、
    // 103 落 miss。早侧 −meh..−ok 即 50 带（stable parity：hehehe 样本
    // 的 50×21 即落在该带）。
    assert_eq!(j.ms_to_judgement(16.0), 0);
    assert_eq!(j.ms_to_judgement(17.0), 1);
    assert_eq!(j.ms_to_judgement(-16.0), 0);
    assert_eq!(j.ms_to_judgement(40.0), 1);
    assert_eq!(j.ms_to_judgement(73.0), 2);
    assert_eq!(j.ms_to_judgement(102.0), 3);
    assert_eq!(j.ms_to_judgement(103.0), DEFAULT_JUDGEMENT);
    assert_eq!(j.ms_to_judgement(-127.0), 4);
    assert_eq!(j.ms_to_judgement(-165.0), DEFAULT_JUDGEMENT);
}

#[test]
fn v1_preserves_fractional_od_across_window_sets() {
    use osr_reply_loader::judge::WindowSet;
    for set in [WindowSet::ScoreV2, WindowSet::Lazer] {
        let other = ManiaJudge::create_with(0.021, WindowMode::NoMod, set).unwrap();
        let zero = ManiaJudge::create_with(0.0, WindowMode::NoMod, set).unwrap();
        assert_eq!(other.note_windows(), zero.note_windows());
        assert_eq!(other.release_windows(), zero.release_windows());
        let v1 = ManiaJudge::create(other.od, other.mode).unwrap();
        assert_eq!(v1.note_windows(), (-187.0, 125.0));
        assert_eq!(v1.release_windows().0, -150.0);
        assert_eq!(v1.ms_to_judgement(63.0), 1);
        assert_eq!(v1.ms_to_judgement(-64.0), 2);
    }
}

#[test]
fn windows_scale_ez_hr() {
    // 整数域链：EZ 16×1.4=22.4 → (int)22；HR 16/1.4≈11.43 → (int)11。
    let ez = ManiaJudge::create(8.0, WindowMode::Easy).unwrap();
    assert_eq!(ez.ms_to_judgement(22.0), 0, "EZ: (int)(16 × 1.4) = 22");
    assert_eq!(ez.ms_to_judgement(23.0), 1);
    let hr = ManiaJudge::create(8.0, WindowMode::HardRock).unwrap();
    assert_eq!(hr.ms_to_judgement(11.0), 0, "HR: (int)(16 / 1.4) = 11");
    assert_eq!(hr.ms_to_judgement(12.0), 1);
}

#[test]
fn ln_tail_grade_cases() {
    // stable 和制定点样本（OD8 NoMod rate=1：w300g=16、w300=40、w200=73、
    // w100=103、w50=127；档梯 = hd 界 ∧ 和界）。签名：
    // ln_tail_grade(head_ref_delta, release_delta, ln_len_minus_1, held, dropped)
    let j = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    // 头和尾都准：head_off=5、total_off=10 → 300g
    assert_eq!(j.ln_tail_grade(5.0, 5.0, 500.0, false, false), 0);
    // 头准尾偏（total_off=60 > 2.4×16 但 ≤ 2.2×40 → 300）
    assert_eq!(j.ln_tail_grade(0.0, 60.0, 500.0, false, false), 1);
    // 和进 200 带（head_off=50 ≤ 73、total_off=100 ≤ 146）
    assert_eq!(j.ln_tail_grade(50.0, 50.0, 500.0, false, false), 2);
    // 和进 100 带（head_off=90 ≤ 103、total_off=180 ≤ 206）
    assert_eq!(j.ln_tail_grade(90.0, 90.0, 500.0, false, false), 3);
    // 深早按（head_ref < −w50）：头参照钉到 tail−1 → 只可能 50（不 miss）
    assert_eq!(j.ln_tail_grade(-200.0, 5.0, 999.0, false, false), 4);
    // 晚松/早松超 w50（非 held，镜像折叠 |rd| > w50）→ miss
    assert_eq!(j.ln_tail_grade(5.0, 130.0, 500.0, false, false), 5);
    assert_eq!(j.ln_tail_grade(5.0, -130.0, 500.0, false, false), 5);
    // 掉落后到期（release 停在掉落帧）→ miss
    assert_eq!(j.ln_tail_grade(5.0, -800.0, 500.0, false, true), 5);
    // 未按过到期（pressTime=0、releaseTime=0）→ miss
    assert_eq!(j.ln_tail_grade(-500.0, -900.0, 399.0, false, false), 5);
    // 到期按住（held）：rel_ref = now，档梯照常——头准 → 200、头中 → 100、
    // 头偏 → 50（不 miss）
    assert_eq!(j.ln_tail_grade(5.0, 110.0, 500.0, true, false), 2);
    assert_eq!(j.ln_tail_grade(60.0, 110.0, 500.0, true, false), 3);
    assert_eq!(j.ln_tail_grade(110.0, 110.0, 500.0, true, false), 4);
    // 赎回线：曾掉落的 300g/300 压到 200；100 不受影响
    assert_eq!(j.ln_tail_grade(3.0, 2.0, 500.0, false, true), 2);
    assert_eq!(j.ln_tail_grade(0.0, 60.0, 500.0, false, true), 2);
    assert_eq!(j.ln_tail_grade(90.0, 90.0, 500.0, false, true), 3);
    // 深早按边界（开区间 hr < −w50）：恰 −w50 不钉——head_off = 127 > w100 → 50；
    // −128 钉 LN 长（ln_len_minus_1 = 50）→ head_off = 50 ≤ w200 → 200。
    assert_eq!(j.ln_tail_grade(-127.0, 0.0, 50.0, false, false), 4);
    assert_eq!(j.ln_tail_grade(-128.0, 0.0, 50.0, false, false), 2);
    // For a zero-length hold, the clamped head is 1 ms before the head.
    assert_eq!(j.ln_tail_grade(-128.0, 38.0, -1.0, false, false), 1);
    // 档梯边界的乘法口径（1.2 乘在整数化 w300g=16 上 → 界 19.2，非 19）：
    // head_off = 19 仍 300g、20 落 300。
    assert_eq!(j.ln_tail_grade(19.0, 0.0, 500.0, false, false), 0);
    assert_eq!(j.ln_tail_grade(20.0, 0.0, 500.0, false, false), 1);
    // rate 注入：DT 1.5 下 w300g = (int)(16×1.5) = 24，界 28.8（输入 real 轴）。
    let mut dt = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    dt.set_rate(1.5);
    assert_eq!(dt.ln_tail_grade(28.0 / 1.5, 0.0, 500.0, false, false), 0);
    assert_eq!(dt.ln_tail_grade(29.0 / 1.5, 0.0, 500.0, false, false), 1);
}

/// Judge one replay against its chart and return the six judgement counts
/// in [300g, 300, 200, 100, 50, miss] order.
fn judge_fixture(osu: &str, osr: &str, rate: f32) -> [usize; 6] {
    judge_columns(osu, osr, rate, None)
}

/// [`judge_fixture`] with the chart's columns moved to `order` first.
fn judge_columns(osu: &str, osr: &str, rate: f32, order: Option<&[usize]>) -> [usize; 6] {
    let chart = load_chart(osu);
    let replay = load_replay(osr);
    let md5: String = Md5::digest(std::fs::read(osu).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(md5, replay.beatmap_md5, "fixture bytes must pair with {osr}");
    let judge = ManiaJudge::create(chart.overall_difficulty, WindowMode::NoMod).unwrap();
    let mut notes = note_data(&chart).unwrap();
    if let Some(order) = order {
        notes.reorder_columns(order);
    }
    let key_events = decode_osr_key_events(&replay);
    let frames = osr_reply_loader::judge::decode_stable_frames(&replay);
    let mut processor = Processor::new_with_frames(judge, notes, rate, &key_events, &frames);
    processor.process_entire();

    if replay.mods == 0 || replay.mods == 64 {
        let params = osr_reply_loader::hub::HubParams::from_events(
            processor.judge(), &processor.events, chart.circle_size as usize, 8.0, 1.0,
        );
        let mut hub = params.calculator();
        for event in &processor.events {
            hub.apply(processor.judge(), event);
        }
        let state = hub.snapshot();
        assert_eq!(state.score.round() as i32, replay.total_score);
        assert_eq!(state.max_combo, i32::from(replay.max_combo));
    }

    let mut counts = [0usize; 6];
    for ev in &processor.events {
        if let Some(j) = processor.judge().judgement_of_event(ev) {
            counts[j] += 1;
        }
    }
    counts
}

/// The Aleph-0 and Gems replays are private scores and stay out
/// of the repository: they live in the gitignored `testdata/fixtures/`, and
/// these parity checks run only where those files exist.
fn private_fixtures_present(paths: &[&str]) -> bool {
    let missing: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|p| !std::path::Path::new(p).exists())
        .collect();
    if !missing.is_empty() {
        eprintln!("skipped: private fixture(s) not present: {missing:?}");
    }
    missing.is_empty()
}

#[test]
fn parity_hehehe_full_combo_of_counts() {
    // Header counts (geki/300/katu/100/50/miss = 1263/735/271/69/21/34).
    assert_eq!(judge_fixture(HEHEHE_OSU, HEHEHE_OSR, 1.0), [1263, 735, 271, 69, 21, 34]);
}

#[test]
fn parity_aleph0_ln_release() {
    const ALEPH_OSU: &str = "../testdata/fixtures/aleph-0.osu";
    const ALEPH_OSR: &str = "../testdata/fixtures/aleph-0.osr";
    if !private_fixtures_present(&[ALEPH_OSU, ALEPH_OSR]) {
        return;
    }
    assert_eq!(judge_fixture(ALEPH_OSU, ALEPH_OSR, 1.0), [607, 328, 49, 9, 3, 4]);
}

#[test]
fn parity_gems_ln_master() {
    const GEMS_OSU: &str = "../testdata/fixtures/gems-ln-master-5th.osu";
    const GEMS_OSR: &str = "../testdata/fixtures/gems-ln-master-5th.osr";
    if !private_fixtures_present(&[GEMS_OSU, GEMS_OSR]) {
        return;
    }
    let counts = judge_fixture(GEMS_OSU, GEMS_OSR, 1.0);
    assert_eq!(counts, [883, 626, 75, 9, 6, 14]);
}

/// Random（4K，单点谱）：按回放里的种子换列后，六档计数与 stable 头逐项
/// 一致；不换列就对不上。
#[test]
fn parity_random_restores_the_shuffled_columns() {
    const RANDOM_OSU: &str = "../testdata/fixtures/random-4k.osu";
    const RANDOM_OSR: &str = "../testdata/fixtures/random-4k.osr";
    if !private_fixtures_present(&[RANDOM_OSU, RANDOM_OSR]) {
        return;
    }
    let order = load_replay(RANDOM_OSR).column_order(4).unwrap();
    assert_eq!(order, [2, 0, 1, 3]);
    let header = [994, 524, 123, 17, 3, 13];
    assert_eq!(judge_columns(RANDOM_OSU, RANDOM_OSR, 1.0, Some(&order)), header);
    assert_ne!(judge_fixture(RANDOM_OSU, RANDOM_OSR, 1.0), header);
}

#[test]
fn parity_donut_hole_with_dt() {
    assert_eq!(judge_fixture(DONUT_OSU, DONUT_OSR, 1.5), [1315, 772, 40, 3, 1, 5]);
}

// ---------------------------------------------------------------------------
// Auto-play key-event generation (lazer ManiaAutoGenerator port)
// ---------------------------------------------------------------------------

use osr_reply_loader::judge::auto_key_events;

fn chart_from_objects(objects: &str, keys: usize) -> osr_reply_loader::judge::NoteData {
    let text = format!(
        "osu file format v14\n\n[General]\nMode: 3\n\n[Difficulty]\nCircleSize: {keys}\nOverallDifficulty: 8\n\n[HitObjects]\n{objects}\n"
    );
    let chart = Beatmap::parse(&text).unwrap();
    note_data(&chart).unwrap()
}

#[test]
fn overlapping_holds_keep_their_own_tails_across_column_remapping() {
    use osr_reply_loader::judge::NoteCell::{HoldHead, HoldTail, Normal};
    let mut notes = chart_from_objects(
        "64,192,1000,128,0,1200:0:0:0:\n\
         64,192,1050,128,0,1150:0:0:0:\n\
         64,192,1200,128,0,1200:0:0:0:\n\
         64,192,1200,1,0,0:0:0:0:", 4,
    );
    notes.reorder_columns(&[2, 0, 1, 3]);
    assert_eq!(notes.max_hold_ms, 200.0);
    let ids: Vec<_> = (0..notes.rows.len()).map(|i| notes.object_id(i, 2)).collect();
    assert_eq!(ids, [0, 1, 1, 0, 2, 2, 3]);
    let cells: Vec<_> = notes.rows.iter().enumerate()
        .map(|(i, row)| (row.time, row.cells[2], notes.tail_row[i][2])).collect();
    assert_eq!(cells, [
        (1000.0, HoldHead, 3),
        (1050.0, HoldHead, 2),
        (1150.0, HoldTail, -1),
        (1200.0, HoldTail, -1),
        (1200.0, HoldHead, 5),
        (1200.0, HoldTail, -1),
        (1200.0, Normal, -1),
    ]);
}

#[test]
fn reversed_hold_cannot_take_another_heads_tail() {
    let notes = chart_from_objects(
        "64,192,1000,128,0,1300:0:0:0:\n64,192,1200,128,0,1100:0:0:0:", 4,
    );
    assert_eq!(notes.tail_row[0][0], 3);
    assert_eq!(notes.tail_row[2][0], -1);
}

#[test]
fn stable_preserves_object_order_across_same_time_rows_after_mirror() {
    use osr_reply_loader::judge::WindowSet;
    let mut notes = chart_from_objects(
        "128,192,1000,1,0,0:0:0:0:\n\
         384,192,1000,1,0,0:0:0:0:\n\
         128,192,1000,1,0,0:0:0:0:", 2,
    );
    notes.reorder_columns(&[1, 0]);
    for set in [WindowSet::V1, WindowSet::ScoreV2] {
        let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, set).unwrap();
        let mut p = Processor::new(judge, notes.clone(), 1.0, &[]);
        p.process_entire();
        assert_eq!(p.events.iter().map(|e| e.column).collect::<Vec<_>>(), [1, 0, 1]);
        let ids: Vec<_> = p.events.iter().map(|e| notes.object_id(e.object_row.unwrap(), e.column)).collect();
        assert_eq!(ids, [0, 1, 2]);
    }
}

#[test]
fn same_column_tails_keep_their_head_row_when_they_share_a_time() {
    use osr_reply_loader::judge::{EventInner, WindowSet};
    let mut notes = chart_from_objects(
        "64,192,1000,128,0,2000:0:0:0:\n64,192,1400,128,0,2000:0:0:0:", 4,
    );
    notes.reorder_columns(&[3, 1, 0, 2]);
    for mode in [WindowSet::V1, WindowSet::ScoreV2, WindowSet::Lazer] {
        let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, mode).unwrap();
        let mut p = Processor::new(judge, notes.clone(), 1.0, &[]);
        p.process_entire();
        let mut tails: Vec<_> = p.events.iter().filter_map(|e| {
            if !matches!(e.inner, EventInner::Release { .. }) { return None }
            let head = e.object_row.unwrap();
            assert_eq!(e.column, 3);
            let tail = notes.tail_row[head][e.column] as usize;
            let id = notes.object_id(head, e.column);
            assert_eq!(notes.object_id(tail, e.column), id);
            Some(id)
        }).collect();
        tails.sort_unstable();
        assert_eq!(tails, [0, 1], "{mode:?}");
    }
}

#[test]
fn v1_held_tail_uses_actual_poll_and_ticks_ignore_render_cadence() {
    use osr_reply_loader::judge::EventInner;
    let frames = [
        (1010, 1), (1090, 1), (1110, 1), (1210, 1), (1310, 1), (1410, 1),
        (1610, 0), (1639, 0),
    ];
    for stepped in [false, true] {
        let notes = chart_from_objects("64,192,1000,128,0,1500:0:0:0:", 4);
        let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
        let mut p = Processor::new_with_frames(judge, notes, 1.0, &[], &frames);
        if stepped {
            for t in 0..639 {
                p.update(t as f32);
            }
            assert_eq!(p.events.len(), 5);
        }
        p.process_entire();
        let ticks: Vec<_> = p.events.iter().filter_map(|e| {
            matches!(e.inner, EventInner::HoldTick).then_some(e.time as i64)
        }).collect();
        assert_eq!(ticks, [110, 210, 310, 410]);
        assert!(p.events.iter().all(|e| e.object_row == Some(0)));
        let tail = p.events.last().unwrap();
        assert!(matches!(tail.inner, EventInner::Release { held: true, release_delta: 139.0, .. }));
        assert_eq!(p.judge().judgement_of_event(tail), Some(3));
    }
}

#[test]
fn v1_regrab_restarts_ticks_and_release_does_not_pay_a_tick() {
    use osr_reply_loader::judge::EventInner;
    let frames = [(1000, 1), (1100, 0), (1200, 1), (1390, 1), (1500, 0)];
    let notes = chart_from_objects("64,192,1000,128,0,1500:0:0:0:", 4);
    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    let mut p = Processor::new_with_frames(judge, notes, 1.0, &[], &frames);
    p.process_entire();
    assert!(matches!(p.events[1].inner, EventInner::DropHold));
    assert!(matches!(p.events[2].inner, EventInner::RegrabHold));
    let ticks: Vec<_> = p.events.iter().filter_map(|e| {
        matches!(e.inner, EventInner::HoldTick).then_some(e.time as i64)
    }).collect();
    assert_eq!(ticks, [390]);
    assert!(matches!(p.events.last().unwrap().inner, EventInner::Release { dropped: true, .. }));
}

#[test]
fn stable_dropped_hold_can_latch_between_recorded_frames() {
    use osr_reply_loader::judge::{EventInner, WindowSet};
    // OD 6: a dropped hold may dim at 1134..=1137, before tail polling.
    for set in [WindowSet::V1, WindowSet::ScoreV2] {
        for (prev, now, step, regrab) in [
            (1122, 1140, 3, true),
            (1133, 1139, 3, true),
            (1132, 1138, 3, false),
            (1101, 1138, 3, false),
            (1133, 1138, 5, false),
        ] {
            let mut frames: Vec<_> = (1..=30).rev().map(|i| (1000 - i * step, 0)).collect();
            frames.extend([(1000, 1), (prev, 0), (now, 0), (1203, 1), (1271, 0)]);
            for stepped in [false, true] {
                let notes = chart_from_objects("64,192,1000,128,0,1271:0:0:0:", 4);
                let judge = ManiaJudge::create_with(6.0, WindowMode::NoMod, set).unwrap();
                let mut p = Processor::new_with_frames(judge, notes, 1.0, &[], &frames);
                if stepped {
                    for t in -150..=300 {
                        p.update(t as f32);
                    }
                }
                p.process_entire();
                let found = p.events.iter().any(|e| matches!(e.inner, EventInner::RegrabHold));
                assert_eq!(found, regrab, "{set:?} {prev}..{now}");
                assert_eq!(p.events.iter().filter(|e| matches!(e.inner, EventInner::Release { .. })).count(), 1);
            }
        }
    }
}

#[test]
fn stable_inferred_break_precedes_another_columns_release() {
    use osr_reply_loader::judge::{EventInner, WindowSet};
    let notes = chart_from_objects(
        "64,192,1000,128,0,1140:0:0:0:\n192,192,1000,128,0,1271:0:0:0:", 4,
    );
    for set in [WindowSet::V1, WindowSet::ScoreV2] {
        for history in [0, 30] {
            let mut frames: Vec<_> = (1..=history).rev().map(|i| (1000 - i * 3, 0)).collect();
            frames.extend([(1000, 3), (1122, 1), (1122, 1), (1140, 0)]);
            let judge = ManiaJudge::create_with(6.0, WindowMode::NoMod, set).unwrap();
            let mut p = Processor::new_with_frames(judge, notes.clone(), 1.0, &[], &frames);
            p.update(140.0);
            let at_tail: Vec<_> = p.events.iter().filter(|e| e.time == 140.0).collect();
            assert_eq!(at_tail.len(), 2);
            let first = at_tail[0];
            if history == 0 {
                assert_eq!(first.column, 0);
                assert!(matches!(first.inner, EventInner::Release { .. }));
            } else {
                assert_eq!(first.column, 1);
                assert!(matches!(first.inner, EventInner::ComboBreak));
                assert!(matches!(at_tail[1].inner, EventInner::Release { .. }));
            }
        }
    }
}

#[test]
fn v1_missed_head_on_the_50_boundary_can_still_be_regrabbed() {
    use osr_reply_loader::judge::EventInner;
    let frames = [(1127, 0), (1140, 0), (1187, 1), (1267, 0)];
    let notes = chart_from_objects("64,192,1000,128,0,1267:0:0:0:", 4);
    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    let mut p = Processor::new_with_frames(judge, notes, 1.0, &[], &frames);
    p.process_entire();
    assert_eq!(p.events.len(), 3);
    assert!(matches!(p.events[0].inner, EventInner::Hold { missed: true, .. }));
    assert!(matches!(p.events[1].inner, EventInner::RegrabHold));
    assert_eq!(p.judge().judgement_of_event(&p.events[2]), Some(4));
}

#[test]
fn v1_only_skips_leading_clock_markers_before_column_nine() {
    let mut replay = load_replay(HEHEHE_OSR);
    replay.frames.truncate(4);
    for (frame, mask) in replay.frames.iter_mut().zip([256, 256, 0, 256]) {
        frame.delta_ms = 10;
        frame.x = mask as f32;
    }
    assert_eq!(osr_reply_loader::judge::decode_stable_frames(&replay), [(30, 0), (40, 256)]);
}

#[test]
fn v1_orders_objects_within_one_input_frame_only() {
    let events = |keys: &[(i64, u16)]| {
        let notes = chart_from_objects(
            "384,192,1000,1,0,0:0:0:0:\n128,192,1100,1,0,0:0:0:0:", 2,
        );
        let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
        let mut p = Processor::new(judge, notes, 1.0, keys);
        p.process_entire();
        p.events.iter().map(|e| (e.column, p.judge().judgement_of_event(e))).collect::<Vec<_>>()
    };
    assert_eq!(events(&[(967, 3)]), [(1, Some(1)), (0, Some(5))]);
    assert_eq!(events(&[(967, 1), (967, 3)]), [(0, Some(5)), (1, Some(1))]);
    assert_eq!(events(&[(1104, 1)]), [(1, Some(5)), (0, Some(0))]);
}

#[test]
fn v1_orders_simultaneous_releases_by_chart_order_even_after_mirror() {
    let mut notes = chart_from_objects(
        "128,192,1000,128,0,1600:0:0:0:\n384,192,1000,128,0,1550:0:0:0:", 2,
    );
    notes.reorder_columns(&[1, 0]);
    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    let mut p = Processor::new(judge, notes, 1.0, &[(1000, 3), (1550, 0)]);
    p.update(0.0);
    p.update(550.0);
    assert_eq!(p.events.iter().filter(|e| !matches!(e.inner, osr_reply_loader::judge::EventInner::HoldTick))
            .map(|e| e.column).collect::<Vec<_>>(), [1, 0, 1, 0]);
}

#[test]
fn barlines_follow_measures_per_timing_point() {
    // Two uninherited points: 4/4 @500ms/beat (bar 2000) from t=0, then
    // 3/4 @250ms/beat (bar 750) from t=4000 with OmitFirstBarLine (effects
    // bit 0b1000) — its first line must be dropped. Segment ends: next
    // timing point, last segment at last hit + one measure.
    let text = "osu file format v14\n\n[General]\nMode: 3\n\n[TimingPoints]\n0,500,4,1,0,50,1,0\n4000,250,3,1,2,50,1,8\n\n[Difficulty]\nCircleSize: 4\nOverallDifficulty: 8\n\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n448,192,9000,1,0,0:0:0:0:\n";
    let chart = Beatmap::parse(text).unwrap();
    let notes = note_data(&chart).unwrap();
    assert_eq!(
        notes.barlines,
        vec![0.0, 2000.0, 4750.0, 5500.0, 6250.0, 7000.0, 7750.0, 8500.0, 9250.0],
        "measure grid: segment 1 = 0,2000 (t<4000); segment 2 skips 4000, steps 750 to last hit + bar"
    );
}

fn scroll_model(text: &str) -> osr_reply_loader::judge::ScrollModel {
    let chart = Beatmap::parse(text).unwrap();
    note_data(&chart).unwrap().scroll
}

#[test]
fn scroll_uniform_chart_is_one_constant_segment() {
    // No timing points at all → velocity 1 everywhere (one constant
    // segment); dist/time round-trips exactly.
    let m = scroll_model(
        "osu file format v14\n\n[General]\nMode: 3\n\n[Difficulty]\nCircleSize: 4\n\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n",
    );
    assert!((m.dist_at(1000.0) - 1000.0).abs() < 1e-9);
    assert!((m.dist_between(0.0, 1000.0) - 1000.0).abs() < 1e-9);
}

#[test]
fn scroll_segment_speed_follows_red_line_bpm() {
    // 4/4 @500ms/beat (120 BPM) from 0, then @250ms/beat (240 BPM) from
    // 4000 — the second segment runs at 2× the first (speed ∝ BPM), the
    // 240-BPM segment also carries the primary beat length (longest), so
    // its normalized velocity is 1 and the first is 0.5.
    let m = scroll_model(
        "osu file format v14\n\n[General]\nMode: 3\n\n[TimingPoints]\n0,500,4,1,0,50,1,0\n4000,250,4,1,0,50,1,0\n\n[Difficulty]\nCircleSize: 4\n\n[HitObjects]\n64,192,9000,1,0,0:0:0:0:\n",
    );
    // Segment 1 velocity 0.5 (120 BPM vs primary 240): 4000ms → 2000 units.
    assert!((m.dist_at(4000.0) - 2000.0).abs() < 1e-9, "{}", m.dist_at(4000.0));
    // Segment 2 velocity 1.0: +1000ms → +1000 units.
    assert!((m.dist_at(5000.0) - 3000.0).abs() < 1e-9, "{}", m.dist_at(5000.0));
    // Round trip through the slow segment (localized walk).
    assert!((m.dist_between(0.0, 2000.0) - 1000.0).abs() < 1e-9);
    assert!((m.dist_between(2000.0, 0.0) + 1000.0).abs() < 1e-9);
}

#[test]
fn scroll_green_line_resets_on_red_line() {
    // Green 2× inside the 120-BPM segment; a new red line (same 120 BPM)
    // must RESET the multiplier to 1× (stable: multiplier does not carry
    // across red lines), then a 0.5× green line halves it again.
    let m = scroll_model(
        "osu file format v14\n\n[General]\nMode: 3\n\n[TimingPoints]\n0,500,4,1,0,50,1,0\n1000,-50,4,1,0,50,0,0\n2000,500,4,1,0,50,1,0\n3000,-200,4,1,0,50,0,0\n\n[Difficulty]\nCircleSize: 4\n\n[HitObjects]\n64,192,9000,1,0,0:0:0:0:\n",
    );
    // [0,1000): 1×; [1000,2000): 2×; [2000,3000): 1× (reset); [3000,∞): 0.5×.
    assert!((m.dist_at(1000.0) - 1000.0).abs() < 1e-9, "{}", m.dist_at(1000.0));
    assert!((m.dist_at(2000.0) - 3000.0).abs() < 1e-9, "{}", m.dist_at(2000.0));
    assert!((m.dist_at(3000.0) - 4000.0).abs() < 1e-9, "{}", m.dist_at(3000.0));
    assert!((m.dist_at(5000.0) - 5000.0).abs() < 1e-9, "{}", m.dist_at(5000.0));
}

#[test]
fn scroll_degenerate_red_line_is_a_zero_speed_stop() {
    // beat_length = 1 (60000 BPM "teleport" red line is NOT clamped,
    // but beat_length ≤ 0/inf floors to a 0× stop): a
    // red line with beat_length = +inf (written as 0) freezes the scroll.
    let m = scroll_model(
        "osu file format v14\n\n[General]\nMode: 3\n\n[TimingPoints]\n0,500,4,1,0,50,1,0\n2000,0,4,1,0,50,1,0\n3000,500,4,1,0,50,1,0\n\n[Difficulty]\nCircleSize: 4\n\n[HitObjects]\n64,192,9000,1,0,0:0:0:0:\n",
    );
    assert!((m.dist_at(2000.0) - 2000.0).abs() < 1e-9);
    assert!((m.dist_at(2500.0) - 2000.0).abs() < 1e-9, "stop segment: distance frozen, {}", m.dist_at(2500.0));
    assert!((m.dist_at(3000.0) - 2000.0).abs() < 1e-9);
    // Resumes at 1× after the stop.
    assert!((m.dist_at(3500.0) - 2500.0).abs() < 1e-9, "{}", m.dist_at(3500.0));
}

#[test]
fn auto_stream_perfect_on_synthetic_edge_cases() {
    // Taps, an LN, and same-column jacks down to the pathological 1 ms gap
    // (where lazer's double-axis 10% slack floors to 0 in the integer-ms
    // domain): the stream must still play itself clean — every head at its
    // exact time, every release at/next-to its tail.
    let notes = chart_from_objects(
        "64,192,1000,1,0,0:0:0:0:\n\
         64,192,1001,1,0,0:0:0:0:\n\
         448,192,1100,1,0,0:0:0:0:\n\
         64,192,1200,128,0,2000:0:0:0:0:\n\
         64,192,2000,1,0,0:0:0:0:\n\
         64,192,2100,1,0,0:0:0:0:\n\
         64,192,2102,1,0,0:0:0:0:\n\
         64,192,2500,128,0,2500:0:0:0:\n\
         256,192,3100,1,0,0:0:0:0:\n",
        4,
    );
    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    let key_events = auto_key_events(&notes);
    let mut processor = Processor::new(judge, notes.clone(), 1.0, &key_events);
    processor.process_entire();

    // Count the chart's taps / LN heads, then require exactly one hit
    // event per tap and one hold+release per LN, all PERFECT.
    let mut taps = 0;
    let mut heads = 0;
    for row in &notes.rows {
        for cell in &row.cells {
            match cell {
                osr_reply_loader::judge::NoteCell::Normal => taps += 1,
                osr_reply_loader::judge::NoteCell::HoldHead => heads += 1,
                _ => {}
            }
        }
    }
    let (mut hits, mut holds, mut releases) = (0, 0, 0);
    for ev in &processor.events {
        match &ev.inner {
            osr_reply_loader::judge::EventInner::Hit { delta, missed, .. } => {
                assert!(!missed);
                assert_eq!(*delta, 0.0, "auto keydown lands on the note time");
                hits += 1;
            }
            osr_reply_loader::judge::EventInner::Hold { delta, missed, .. } => {
                assert!(!missed);
                assert_eq!(*delta, 0.0);
                holds += 1;
            }
            osr_reply_loader::judge::EventInner::Release { release_delta, missed, held, dropped, head_ref_delta, missed_head, .. } => {
                assert!(!missed && !held && !dropped && !missed_head, "{ev:?}");
                assert!(*release_delta <= 1.0, "release at/next-to the tail: {release_delta}");
                assert_eq!(*head_ref_delta, 0.0);
                releases += 1;
            }
            // A hold-period keydown on the same column (stable ignores it).
            osr_reply_loader::judge::EventInner::GhostTap
            | osr_reply_loader::judge::EventInner::HoldTick => {}
            other => panic!("auto stream must stay clean, got {other:?}"),
        }
    }
    assert_eq!(hits, taps, "every tap hit");
    assert_eq!(holds, heads, "every LN head hit");
    assert_eq!(releases, heads, "every LN released");

    let mut counts = [0usize; 6];
    for ev in &processor.events {
        if let Some(j) = processor.judge().judgement_of_event(ev) {
            counts[j] += 1;
        }
    }
    assert!(counts[1..].iter().all(|&c| c == 0), "all PERFECT, got {counts:?}");
}

#[test]
fn auto_stream_perfect_on_real_charts() {
    // The decisive acceptance: the generator IS an ideal player on the
    // real fixture charts, at both 1.0x and DT (judgement windows scale,
    // delta-0 keydowns stay delta-0).
    for (path, rate) in [(HEHEHE_OSU, 1.0), (DONUT_OSU, 1.5)] {
        let chart = load_chart(path);
        let notes = note_data(&chart).unwrap();
        let judge = ManiaJudge::create(chart.overall_difficulty, WindowMode::NoMod).unwrap();
        let key_events = auto_key_events(&notes);
        let mut processor = Processor::new(judge, notes, rate, &key_events);
        processor.process_entire();
        let mut counts = [0usize; 6];
        for ev in &processor.events {
            if let Some(j) = processor.judge().judgement_of_event(ev) {
                counts[j] += 1;
            }
        }
        assert!(
            counts[1..].iter().all(|&c| c == 0),
            "auto must be all-PERFECT on {path}, got {counts:?}"
        );
    }
}

#[test]
fn scroll_pre_red_green_domain_rewinds_proportional_to_multiplier() {
    // give (Nightcore Mix) intro: green lines BEFORE the first red line
    // REWIND at −multiplier×0.025 (measured frame-by-frame from stable
    // footage: surfacing
    // lead time ∝ 1/multiplier — note3 ~2250ms @m≈0.4, note5/6 ~125ms
    // @m≈4; notes hide off-screen below and surface briefly at the
    // line). First red line at 6857.
    let m = scroll_model(
        "osu file format v14

[General]
Mode: 3

[TimingPoints]
-1,-5714.28571428571,4,2,1,40,0,0
0,-10000,4,2,1,40,0,0
1000,-5000,4,2,1,40,0,0
6857,342.857142857143,4,2,0,40,1,0

[Difficulty]
CircleSize: 4

[HitObjects]
64,192,9000,1,0,0:0:0:0:
",
    );
    // Rewind speed ∝ multiplier, negative: [−1,0): m 0.0175; [0,1000): 1×;
    // [1000,2000): 2× → distances −0.00525 / −3.0 / −6.0 normalized.
    assert!((m.dist_between(-1.0, 0.0) + 0.00525).abs() < 1e-6, "{}", m.dist_between(-1.0, 0.0));
    assert!((m.dist_between(0.0, 1000.0) + 3.0).abs() < 1e-9, "{}", m.dist_between(0.0, 1000.0));
    assert!((m.dist_between(1000.0, 2000.0) + 6.0).abs() < 1e-9);
    // After the red line: forward at primary-normalized speed (the 175 BPM
    // red is primary — weight 6857..9000 dominates).
    assert!(m.dist_between(6857.0, 7857.0) > 0.0, "forward after the first red line");
    assert_eq!(m.reverse_start_time(), Some(-1.0), "the rewind domain starts at the first green line");
}

#[test]
fn scroll_negative_bpm_red_line_is_a_stop() {
    // Negative-BPM red line (the "0--∞" BPM readout style): stable
    // FREEZES the scroll there (observed in stable's on-screen behaviour)
    // — the negative range is
    // display-only. Primary beat length only counts positive reds.
    let m = scroll_model(
        "osu file format v14

[General]
Mode: 3

[TimingPoints]
0,300,4,2,0,40,1,0
1000,-300,4,2,0,40,1,0
2000,600,4,2,0,40,1,0

[Difficulty]
CircleSize: 4

[HitObjects]
64,192,9000,1,0,0:0:0:0:
",
    );
    // [0,1000): 600/300 = 2×; [1000,2000): STOP (frozen);
    // [2000,∞): 600/600 = 1×.
    assert!((m.dist_between(0.0, 1000.0) - 2000.0).abs() < 1e-9);
    assert!((m.dist_between(1000.0, 2000.0)).abs() < 1e-9, "stop: distance frozen, {}", m.dist_between(1000.0, 2000.0));
    assert!((m.dist_between(2000.0, 3000.0) - 1000.0).abs() < 1e-9);
}

#[test]
fn scroll_walk_survives_teleport_precision() {
    // Chilli Daddy's 1E-61 red line: the ABSOLUTE distance after the
    // teleport is ~1e61, but dist_between on the same side must stay an
    // exact small value (naive absolute-distance subtraction washes out to
    // ~0 and pins every note to the line).
    let m = scroll_model(
        "osu file format v14

[General]
Mode: 3

[TimingPoints]
-500,372.670807453416,4,2,0,0,1,8
-499.99,1E-61,4,2,0,0,1,8
-499.98,372.670807453416,4,2,0,0,1,8
137,372.670807453416,4,2,0,0,1,8

[Difficulty]
CircleSize: 6

[HitObjects]
64,192,5000,1,0,0:0:0:0:
",
    );
    let d = m.dist_between(0.0, 1000.0);
    assert!(d.is_finite() && d.abs() < 1e7, "same-side span must be small & finite: {d}");
    assert!((d - 1000.0).abs() < 1.0, "uniform-speed side ≈ Δt: {d}");
}

/// lightingN clock: every REAL hit (tap, hold head, clean tail release)
/// stamps its column; misses (expiry, forced drops, overhold releases)
/// never do. Axis = `update`'s chart-relative ms.
#[test]
fn hit_elapsed_stamps_real_hits_only() {
    let chart = Beatmap::parse(
        "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,1000,1,0,0:0:0:0:
192,192,3000,128,0,3500:0:0:0:
320,192,4000,1,0,0:0:0:0:
",
    )
    .unwrap();
    let notes = note_data(&chart).unwrap();
    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    // (t, mask) in absolute chart ms; `Processor::new` shifts by first note
    // (1000) — update() lives on the same shifted axis.
    let keys: Vec<(i64, u16)> = vec![(1000, 0b0001), (3000, 0b0011), (3600, 0b0000)];
    let mut proc = Processor::new(judge, notes, 1.0, &keys);

    // The col0 press lands at shifted 0 - a perfect hit (delta 0) stamps
    // immediately.
    proc.update(50.0);
    assert_eq!(proc.hit_elapsed(50.0), vec![Some(50.0), None, None, None]);

    // Tap col0 hit at 0 (shifted).
    proc.update(100.0);
    assert_eq!(proc.hit_elapsed(100.0), vec![Some(100.0), None, None, None]);

    // LN head col1 hit at 2000 (shifted).
    proc.update(2100.0);
    assert_eq!(proc.hit_elapsed(2100.0), vec![Some(2100.0), Some(100.0), None, None]);

    // Clean tail release at 2600 (shifted) stamps col1 again; the col2 tap
    // at 3000 (shifted) is NEVER pressed → expires as a miss → no stamp.
    proc.update(2650.0);
    assert_eq!(proc.hit_elapsed(2650.0), vec![Some(2650.0), Some(50.0), None, None]);
    proc.update(3200.0);
    assert_eq!(
        proc.hit_elapsed(3200.0),
        vec![Some(3200.0), Some(600.0), None, None],
        "the expired col2 tap is a miss: no flash stamp"
    );
}

/// lightingL / stage-light fade clocks: hold start (head hit OR re-grab),
/// hold release (clean release / drop / forced kill), key release (any).
#[test]
fn light_fx_edges_track_holds_and_keys() {
    let chart = Beatmap::parse(
        "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,1000,1,0,0:0:0:0:
192,192,3000,128,0,3500:0:0:0:
",
    )
    .unwrap();
    let notes = note_data(&chart).unwrap();
    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    let keys: Vec<(i64, u16)> = vec![(1000, 0b0001), (3000, 0b0011), (3600, 0b0000)];
    let mut proc = Processor::new(judge, notes, 1.0, &keys);

    // LN head hit at shifted 2000: hold start stamped, no release yet.
    proc.update(2100.0);
    let (s, r, k) = proc.light_fx_elapsed(2100.0);
    assert_eq!(s[1], 100.0, "hold start rides the head hit");
    assert_eq!(r[1], f32::MAX, "still held");
    assert_eq!(k[1], f32::MAX, "key still down");

    // Release at shifted 2600: hold release + key release stamped; col0's
    // tap never started a hold but its key release still lands.
    proc.update(2650.0);
    let (s, r, k) = proc.light_fx_elapsed(2650.0);
    assert_eq!(s[1], 650.0);
    assert_eq!(r[1], 50.0, "hold release rides the clean release");
    assert_eq!(k[1], 50.0);
    assert_eq!(s[0], f32::MAX, "a tap never starts a hold");
    assert_eq!(k[0], 50.0, "the tap column's key release still stamps");
}

/// miss 灰化：视觉 miss 集合在**各自晚窗**翻起（早于共享窗的强制
/// 收场），DT rate 缩放同轴。
#[test]
fn render_sets_flags_visual_miss_at_own_window() {
    use osr_reply_loader::judge::{NoteCell, NoteData, NoteRow};

    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    let notes = NoteData {
        keys: 4,
        rows: vec![NoteRow {
            time: 1000.0,
            cells: vec![
                NoteCell::Normal,
                NoteCell::Nothing,
                NoteCell::Nothing,
                NoteCell::Nothing,
            ],
        }],
        object_ids: vec![0; 4],
        tail_row: vec![vec![-1; 4]],
        max_hold_ms: 0.0,
        barlines: vec![],
        scroll: ScrollModel::build(&[], 0.0),
        warning_arrows: None,
    };
    let (mut hidden, mut held, mut reheld, mut dropped, mut missed) = (
        std::collections::HashSet::new(),
        std::collections::HashSet::new(),
        std::collections::HashSet::new(),
        std::collections::HashSet::new(),
        std::collections::HashSet::new(),
    );

    // NM：own-window 时刻 = 0（首物件）+ note_late×1.0
    let (_, note_late) = judge.note_windows();
    let moment = note_late;
    let mut proc = Processor::new(judge.clone(), notes.clone(), 1.0, &[]);
    proc.update(moment - 1.0);
    proc.render_sets(
        moment - 1.0, 0, 1,
        &mut hidden, &mut held, &mut reheld, &mut dropped, &mut missed,
    );
    assert!(missed.is_empty(), "own-window 前 1ms 不得标灰");
    proc.update(moment);
    proc.render_sets(
        moment, 0, 1,
        &mut hidden, &mut held, &mut reheld, &mut dropped, &mut missed,
    );
    assert!(missed.contains(&(0usize, 0usize)), "own-window 到点即灰");

    // DT：rate=1.5 → 翻转时刻 = note_late×1.5
    let moment_dt = note_late * 1.5;
    let mut proc_dt = Processor::new(judge, notes, 1.5, &[]);
    proc_dt.update(moment_dt - 1.0);
    proc_dt.render_sets(
        moment_dt - 1.0, 0, 1,
        &mut hidden, &mut held, &mut reheld, &mut dropped, &mut missed,
    );
    assert!(missed.is_empty(), "DT 窗内不灰");
    proc_dt.update(moment_dt);
    proc_dt.render_sets(
        moment_dt, 0, 1,
        &mut hidden, &mut held, &mut reheld, &mut dropped, &mut missed,
    );
    assert!(missed.contains(&(0usize, 0usize)), "DT own-window 到点即灰");
}

// ---------------------------------------------------------------------------
// stable ScoreV2 逐帧引擎的机制断言（stable 实机行为）。od8、4K；
// V2 整数窗 300g=16 / 300=40 / 200=73 / 100=103 / 50=127，提前按键闸 164。
// 权威对账以真实回放为准（replay-check --score-mode v2），此处只钉住规则。
// ---------------------------------------------------------------------------

fn v2_counts(objects: &str, keys: &[(i64, u16)], rate: f32) -> [usize; 6] {
    use osr_reply_loader::judge::WindowSet;
    let notes = chart_from_objects(objects, 4);
    let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::ScoreV2).unwrap();
    let mut proc = Processor::new(judge, notes, rate, keys);
    proc.process_entire();
    let mut counts = [0usize; 6];
    for ev in &proc.events {
        if let Some(j) = proc.judge().judgement_of_event(ev) {
            counts[j] += 1;
        }
    }
    counts
}

const V2_LN: &str = "64,192,1000,128,0,2000:0:0:0:";

fn lazer_grades(objects: &str, keys: &[(i64, u16)], step: Option<f32>) -> Vec<(f32, usize)> {
    use osr_reply_loader::judge::WindowSet;
    let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::Lazer).unwrap();
    let mut p = Processor::new(judge, chart_from_objects(objects, 4), 1.0, keys);
    if let Some(dt) = step {
        let mut t = -200.0;
        while t < 2500.0 {
            p.update(t);
            t += dt;
        }
    }
    p.process_entire();
    p.events.iter().filter_map(|ev| Some((ev.time, p.judge().judgement_of_event(ev)?))).collect()
}

#[test]
fn lazer_scores_both_ends_and_caps_broken_holds() {
    let grades = |keys| lazer_grades(V2_LN, keys, None).into_iter().map(|(_, g)| g).collect::<Vec<_>>();
    assert_eq!(grades(&[]), [5, 5]);
    assert_eq!(grades(&[(1200, 1), (2000, 0)]), [5, 4]);
    assert_eq!(grades(&[(850, 1), (2000, 0)]), [5, 4]);
    assert_eq!(grades(&[(1000, 1), (1300, 0), (1500, 1), (2000, 0)]), [0, 4]);
    assert_eq!(grades(&[(1000, 1), (1800, 0), (1900, 1), (2000, 0)]), [0, 5]);
    assert_eq!(grades(&[(1000, 1), (2250, 0)]), [0, 5]);
}

#[test]
fn lazer_a_regrab_can_end_without_breaking_combo_again() {
    use osr_reply_loader::hub::{HubParams, ScoreMode};
    use osr_reply_loader::judge::{EventInner, WindowSet};
    use osr_reply_loader::score::ScoreProcessor;

    let objects = format!("{V2_LN}\n192,192,1250,1,0,0:0:0:0:\n192,192,1450,1,0,0:0:0:0:");
    // The body can break combo even when the head expired before the press.
    for down in [1000, 1200] {
        let keys = [
            (down, 1), (1250, 3), (1270, 1), (1300, 0),
            (1400, 1), (1450, 3), (1470, 1), (1500, 0),
            (1600, 1), (2000, 0),
        ];
        let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::Lazer).unwrap();
        let mut p = Processor::new(judge, chart_from_objects(&objects, 4), 1.0, &keys);
        p.process_entire();
        let mut hub = HubParams::from_events(p.judge(), &p.events, 4, 8.0, 1.0).calculator();
        hub.set_mode(ScoreMode::Lazer);
        let mut drops = Vec::new();
        for ev in &p.events {
            let before = hub.snapshot();
            hub.apply(p.judge(), ev);
            match ev.inner {
                EventInner::DropHold => {
                    drops.push(ev.time);
                    assert_eq!(hub.snapshot().combo, 0);
                    assert!(hub.snapshot().hp < before.hp);
                }
                EventInner::RepeatDropHold => {
                    drops.push(ev.time);
                    assert_eq!(before.combo, 1);
                    assert_eq!(hub.snapshot(), before);
                }
                _ => {}
            }
        }
        assert_eq!(drops, [300.0, 500.0]);
        assert_eq!(hub.snapshot().combo, 2);
        assert_eq!(hub.snapshot().counts[4], 1);
        let mut score = ScoreProcessor::default();
        score.process(p.judge(), &p.events);
        assert_eq!(score.current_combo, 2);
        assert_eq!(score.combo_breaks, if down == 1000 { 1 } else { 2 });
    }
}

#[test]
fn lazer_uses_symmetric_half_ms_windows_and_release_lenience() {
    let grades = |down, up| lazer_grades(V2_LN, &[(down, 1), (up, 0)], None)
        .into_iter().map(|(_, g)| g).collect::<Vec<_>>();
    assert_eq!(grades(1127, 2191), [4, 4]);
    assert_eq!(grades(873, 1809), [4, 4]);
    assert_eq!(grades(1103, 2110), [3, 2]);
    assert_eq!(grades(1000, 2025), [0, 1]);
}

#[test]
fn lazer_later_note_wins_and_misses_are_frame_independent() {
    let objects = "64,192,1000,128,0,1090:0:0:0:\n64,192,1100,1,0,0:0:0:0:\n192,192,1120,1,0,0:0:0:0:";
    let keys = [(1100, 1), (1140, 0)];
    let all = lazer_grades(objects, &keys, None);
    assert_eq!(all.iter().map(|&(_, g)| g).collect::<Vec<_>>(), [0, 5, 5, 5]);
    assert_eq!(all, lazer_grades(objects, &keys, Some(1000.0 / 60.0)));
    assert_eq!(all, lazer_grades(objects, &keys, Some(1000.0 / 144.0)));
}

#[test]
fn lazer_only_reconciles_feasible_release_boundaries_as_a_whole() {
    use osr_reply_loader::judge::WindowSet;
    let mut judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::Lazer).unwrap();
    let objects = "64,192,1000,128,0,2000:0:0:0:\n192,192,1000,128,0,2000:0:0:0:";
    let notes = chart_from_objects(objects, 4);
    let keys = [(1000, 3), (2025, 2), (2110, 0)];
    let mut raw = Processor::new(judge.clone(), notes.clone(), 1.0, &keys);
    raw.process_entire();
    // 25 ms straddles 24.75 (Perfect/Great); 110 straddles 110.25 (Good/Ok).
    let run = |judge: &ManiaJudge| {
        let mut p = Processor::new(judge.clone(), notes.clone(), 1.0, &keys);
        p.update(1030.0);
        p.process_entire();
        p.events.iter().filter_map(|ev| judge.judgement_of_event(ev)).collect::<Vec<_>>()
    };
    assert_eq!(run(&judge), [0, 0, 1, 2]);
    assert_eq!(judge.reconcile_lazer_tails(&raw.events, [3, 0, 0, 1, 0, 0]), 2);
    assert_eq!(run(&judge), [0, 0, 0, 3]);
    // An impossible second crossing must also discard the feasible first.
    assert_eq!(judge.reconcile_lazer_tails(&raw.events, [3, 0, 0, 0, 1, 0]), 0);
    assert_eq!(run(&judge), [0, 0, 1, 2]);
    assert_eq!(judge.reconcile_lazer_tails(&raw.events, [3, 0, 1, 0, 0, 1]), 0);
    assert_eq!(run(&judge), [0, 0, 1, 2]);
}

#[test]
fn stable_v2_unpressed_ln_counts_head_and_tail_miss() {
    // 头在 head+100 窗自动判 miss 并计数，尾到期再计一个 miss。
    assert_eq!(v2_counts(V2_LN, &[], 1.0), [0, 0, 0, 0, 0, 2]);
}

#[test]
fn stable_v2_late_press_after_head_miss_keeps_tail_uncapped() {
    // 1200 晚按：头已在 1103 自动 miss，按下不再给头档；无掉落史 → 尾不封顶。
    let keys = [(1200, 0b0001), (2005, 0b0000)];
    assert_eq!(v2_counts(V2_LN, &keys, 1.0), [1, 0, 0, 0, 0, 1]);
}

#[test]
fn stable_v2_drop_then_regrab_caps_tail_at_50() {
    // 1300 早松（< 尾−50 窗）= 掉落；1400 重抓不计头；准点松键仍封顶 50。
    let keys = [(1000, 0b0001), (1300, 0b0000), (1400, 0b0001), (2000, 0b0000)];
    assert_eq!(v2_counts(V2_LN, &keys, 1.0), [1, 0, 0, 0, 1, 0]);
}

#[test]
fn stable_v2_overhold_past_expiry_is_tail_miss() {
    // 按住超过 尾+1.5×100 窗：用"最后一次松键"（从未松过）判 → miss。
    let keys = [(1000, 0b0001), (2400, 0b0000)];
    assert_eq!(v2_counts(V2_LN, &keys, 1.0), [1, 0, 0, 0, 0, 1]);
}

#[test]
fn stable_v2_early_gate_is_not_rate_scaled() {
    // DT：50 窗 = (int)(127×1.5) = 190，但提前按键闸仍是 164（不缩放）——
    // 早 180 的按下被忽略（空按），1000 的按下才吃到 note → 300g。
    let keys = [(820, 0b0001), (850, 0b0000), (1000, 0b0001), (1050, 0b0000)];
    assert_eq!(v2_counts("64,192,1000,1,0,0:0:0:0:", &keys, 1.5), [1, 0, 0, 0, 0, 0]);
}

#[test]
fn stable_v2_same_time_repress_picks_the_next_note_in_the_last_column() {
    use osr_reply_loader::judge::{EventInner, WindowSet, MAX_KEYS};
    let notes = chart_from_objects("496,192,1000,1,0,0:0:0:0:\n496,192,1001,1,0,0:0:0:0:", MAX_KEYS);
    let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::ScoreV2).unwrap();
    let last = MAX_KEYS - 1;
    let key = 1u16 << last;
    let mut proc = Processor::new(judge, notes, 1.0, &[(1000, key), (1000, 0), (1000, key)]);
    // Each frame gets its own pick and consumption flags, even at the same timestamp.
    proc.update(0.0);
    let hits: Vec<_> = proc.events.iter().map(|ev| match ev.inner {
        EventInner::Hit { delta, missed: false, .. } => (ev.column, delta),
        _ => panic!("unexpected event: {ev:?}"),
    }).collect();
    assert_eq!(hits, [(last, 0.0), (last, -1.0)]);
    assert_eq!(proc.light_fx_elapsed(0.0).2[last], 0.0);
}

#[test]
fn stable_v2_mixed_key_edges_and_expiry_without_a_new_press() {
    use osr_reply_loader::judge::WindowSet;
    let objects = "64,192,1000,128,0,1400:0:0:0:\n192,192,1000,128,0,1600:0:0:0:\n\
                   320,192,1400,1,0,0:0:0:0:\n448,192,1400,1,0,0:0:0:0:";
    let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::ScoreV2).unwrap();
    // Release column 0, keep holding 1 and press 2. Column 3 expires on a threshold frame.
    let keys = [(1000, 0b0011), (1400, 0b0110), (1600, 0)];
    let mut proc = Processor::new(judge, chart_from_objects(objects, 4), 1.0, &keys);
    proc.process_entire();
    let grades: Vec<_> = proc.events.iter()
        .map(|ev| (ev.time, ev.column, proc.judge().judgement_of_event(ev)))
        .collect();
    assert_eq!(grades, [
        (0.0, 0, Some(0)), (0.0, 1, Some(0)),
        (400.0, 0, Some(0)), (400.0, 2, Some(0)),
        (503.0, 3, Some(DEFAULT_JUDGEMENT)), (600.0, 1, Some(0)),
    ]);
}

#[test]
fn stable_v2_incremental_update_matches_process_entire() {
    // 预览（逐帧 update）与导出/对账（process_entire）必须是同一条判定链。
    use osr_reply_loader::judge::WindowSet;
    let objects = "64,192,1000,128,0,2000:0:0:0:\n192,192,1100,1,0,0:0:0:0:\n\
                   64,192,2300,1,0,0:0:0:0:\n320,192,2400,128,0,3000:0:0:0:";
    let keys = [
        (990, 0b0001), (1102, 0b0011), (1150, 0b0001), (1500, 0b0000),
        (1600, 0b0001), (2010, 0b0000), (2290, 0b0001), (2350, 0b0000),
        (2600, 0b0100), (3300, 0b0000),
    ];
    let run = |step: Option<f32>| {
        let notes = chart_from_objects(objects, 4);
        let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::ScoreV2).unwrap();
        let mut proc = Processor::new(judge, notes, 1.0, &keys);
        match step {
            None => proc.process_entire(),
            Some(dt) => {
                let mut t = -500.0;
                while t < 4000.0 {
                    proc.update(t);
                    t += dt;
                }
                proc.process_entire();
            }
        }
        format!("{:?}", proc.events)
    };
    let whole = run(None);
    assert_eq!(run(Some(1.0)), whole);
    assert_eq!(run(Some(16.7)), whole);
}

#[test]
fn replay_mods_drive_windows() {
    use osr_reply_loader::mods::{bits, ReplayMods};
    let dt_hr = ReplayMods(bits::DOUBLE_TIME | bits::HARD_ROCK);
    assert_eq!(dt_hr.window_mode(), WindowMode::HardRock);
    let ht_ez = ReplayMods(bits::HALF_TIME | bits::EASY);
    assert_eq!(ht_ez.window_mode(), WindowMode::Easy);
    // HR 优先于 EZ（stable 判定窗口链的判断顺序）。
    assert_eq!(ReplayMods(bits::HARD_ROCK | bits::EASY).window_mode(), WindowMode::HardRock);
}

#[test]
fn reordered_columns_carry_their_tail_rows() {
    // 4K：col0 tap、col1 LN；换列后 col2 tap、col0 LN（尾行配对随列走）。
    let order = [2, 0, 1, 3];
    let mut notes = chart_from_objects("64,192,1000,1,0,0:0:0:0:\n192,192,1000,128,0,1500:0:0:0:", 4);
    let before: Vec<_> = notes.rows.iter().map(|r| r.cells.clone()).collect();
    let tails_before = notes.tail_row.clone();
    notes.reorder_columns(&order);
    for (ri, row) in notes.rows.iter().enumerate() {
        for k in 0..4 {
            assert_eq!(format!("{:?}", row.cells[order[k]]), format!("{:?}", before[ri][k]));
            assert_eq!(notes.tail_row[ri][order[k]], tails_before[ri][k]);
        }
    }
}

#[test]
fn replay_mods_score_multiplier_per_system() {
    use osr_reply_loader::hub::{mod_multiplier, ScoreMode};
    use osr_reply_loader::mods::{bits, ReplayMods};
    let nf_ht = ReplayMods(bits::NO_FAIL | bits::HALF_TIME);
    // V1：NF 与 HT 各 ×0.5；ScoreV2：NF 不扣分。
    assert_eq!(mod_multiplier(nf_ht.hub_mods(ScoreMode::V1)), 0.25);
    assert_eq!(mod_multiplier(nf_ht.hub_mods(ScoreMode::V2)), 0.5);
    // HD/HR/DT/FL/FI 不改 mania 分数。
    let hr_dt_hd = ReplayMods(bits::HARD_ROCK | bits::DOUBLE_TIME | bits::HIDDEN | bits::FLASHLIGHT);
    assert_eq!(mod_multiplier(hr_dt_hd.hub_mods(ScoreMode::V1)), 1.0);
    // 掉血：HR ×1.4 封顶 10、EZ ×0.5。
    assert!((ReplayMods(bits::HARD_ROCK).hp_drain(8.0) - 10.0).abs() < 1e-9);
    assert!((ReplayMods(bits::HARD_ROCK).hp_drain(5.0) - 7.0).abs() < 1e-6);
    assert!((ReplayMods(bits::EASY).hp_drain(8.0) - 4.0).abs() < 1e-9);
}

#[test]
fn replay_mod_acronyms_follow_stable_order() {
    use osr_reply_loader::mods::{bits, ReplayMods};
    let m = ReplayMods(bits::MIRROR | bits::HARD_ROCK | bits::DOUBLE_TIME | bits::NIGHTCORE | bits::HIDDEN);
    // 位值升序；NC 吞掉 DT；组合值不出缩写。
    assert_eq!(m.acronyms(), vec!["HD", "HR", "NC", "MR"]);
    let pf = ReplayMods(bits::SUDDEN_DEATH | bits::PERFECT | bits::SCORE_V2);
    assert_eq!(pf.acronyms(), vec!["PF", "V2"]);
    assert!(ReplayMods(0).acronyms().is_empty());
}

#[test]
fn mod_icon_slots_follow_stable_enum_walk() {
    use osr_reply_loader::gpu::mod_icons::{slots, ModIconSlot};
    use osr_reply_loader::mods::{bits, ReplayMods};
    // HR+MR：HardRock → ScoreIncreaseMods 组合值空位 → Mirror → FreeModAllowed 空位。
    let mods = ReplayMods(bits::HARD_ROCK | bits::MIRROR);
    let got = slots(mods, |bit| bit == bits::HARD_ROCK);
    assert_eq!(
        got,
        vec![
            ModIconSlot::Skin(bits::HARD_ROCK),
            ModIconSlot::Empty,
            ModIconSlot::Badge("__mod_badge_MR".into()),
            ModIconSlot::Empty,
        ]
    );
    assert!(slots(ReplayMods(0), |_| true).is_empty());
}

/// x = 512 (right edge) must not yield column == keys in
/// `note_data`; the object lands in the last column (lazer source
/// `LegacyPatternGenerator.GetColumn` clamps to `TotalColumns - 1`).
#[test]
fn right_edge_object_lands_in_last_column() {
    use osr_reply_loader::judge::NoteCell;
    for keys in [4usize, 7] {
        let notes = chart_from_objects("512,192,1000,1,0,0:0:0:0:\n512,192,2000,128,0,2500:0:0:0:0:", keys);
        assert_eq!(notes.keys, keys);
        assert_eq!(notes.rows.len(), 3, "{keys}K: tap + LN head + LN tail kept");
        let last = keys - 1;
        assert_eq!(notes.rows[0].cells[last], NoteCell::Normal, "{keys}K tap");
        assert_eq!(notes.rows[1].cells[last], NoteCell::HoldHead, "{keys}K head");
        assert_eq!(notes.rows[2].cells[last], NoteCell::HoldTail, "{keys}K tail");
        assert_eq!(notes.tail_row[1][last], 2);
    }
}

/// 16K 首行全按：第一个按键掩码 0xffff 也要发出，Auto 才是满分。
#[test]
fn auto_presses_a_full_first_row() {
    let row = |time: i32| {
        (0..16).map(|k| format!("{},192,{time},1,0,0:0:0:0:", k * 32 + 16)).collect::<Vec<_>>().join("\n")
    };
    let notes = chart_from_objects(&format!("{}\n{}", row(1000), row(1500)), 16);
    let key_events = auto_key_events(&notes);
    assert_eq!(key_events[0], (1000, 0xffff));
    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    let mut processor = Processor::new(judge, notes, 1.0, &key_events);
    processor.process_entire();
    let grades: Vec<_> = processor.events.iter().filter_map(|ev| processor.judge().judgement_of_event(ev)).collect();
    assert_eq!(grades, [0; 32]);
}
