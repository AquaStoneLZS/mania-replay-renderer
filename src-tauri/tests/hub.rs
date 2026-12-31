//! hub 数据层验收：ScoreV1 锚点分数（1M / 968,750）、HP 曲线、mod 倍率。
//! 语义依据 = stable 实机行为。

use osr_reply_loader::hub::{hp_multiplier, mod_multiplier, HubCalculator, HubMods};
use osr_reply_loader::judge::{EventInner, GameplayEvent, ManiaJudge, WindowMode};
use osr_reply_loader::osu::Beatmap;

const OD8_CHART: &str = "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8
HPDrainRate: 8

[HitObjects]
448,192,10000,1,0,0:0:0:0:
";

fn od8() -> ManiaJudge {
    ManiaJudge::create(8.0, osr_reply_loader::judge::WindowMode::NoMod).unwrap()
}

fn tap(delta: i32) -> GameplayEvent {
    GameplayEvent {
        time: 0.0,
        column: 0,
        object_row: None,
        inner: EventInner::Hit {
            delta: delta as f32,
            missed: false,
            note_time: 0.0,
        },
    }
}

#[test]
fn lazer_rounds_the_unmodded_score_then_the_modded_score_to_even() {
    use osr_reply_loader::hub::ScoreMode;
    use osr_reply_loader::mods::{bits::HALF_TIME, ReplayMods};

    let mods = ReplayMods(HALF_TIME);
    assert_eq!(mods.score_multiplier(ScoreMode::V1, Some(0.3)), 0.5);
    assert_eq!(mods.score_multiplier(ScoreMode::V2, Some(0.3)), 0.5);
    assert_eq!(mods.score_multiplier(ScoreMode::Lazer, None), 0.5);
    assert_eq!(mods.score_multiplier(ScoreMode::Lazer, Some(0.3)), 0.3);
    // First MAX of 13: 69857.43 -> 69857 -> 34928.5 -> 34928.
    let mut hub = HubCalculator::new(13, 0.5, 8.0, 1.0, 4);
    hub.set_mode(ScoreMode::Lazer);
    hub.apply(&od8(), &tap(0));
    assert_eq!(hub.snapshot().score, 34_928.0);
}

#[test]
fn v1_bonus_recovers_on_the_hit_after_each_384_combo_even_on_miss() {
    let judge = od8();
    for combo in [384, 768] {
        for delta in [60, 400] {
            let mut hub = HubCalculator::new(1000, 1.0, 8.0, 1.0, 4);
            for _ in 1..combo {
                hub.apply(&judge, &tap(0));
            }
            hub.apply(&judge, &tap(60));
            let before = hub.snapshot().score;
            hub.apply(&judge, &tap(delta));
            let gain = if delta == 400 { 0.0 } else { 562.5 };
            assert!((hub.snapshot().score - before - gain).abs() < 1e-6);
            hub.apply(&judge, &tap(0));
            assert!((hub.snapshot().score - before - gain - 1000.0).abs() < 1e-6);
        }
    }
}

#[test]
fn v1_held_ticks_cross_the_bonus_boundary_without_hud_sampling() {
    let judge = od8();
    let mut hub = HubCalculator::new(1000, 1.0, 8.0, 1.0, 4);
    for _ in 0..382 {
        hub.apply(&judge, &tap(60));
    }
    hub.apply(&judge, &GameplayEvent {
        time: 100.0, column: 1,
        object_row: None,
        inner: EventInner::Hold {
            delta: 0.0, missed: false, head_time: 100.0, tail_time: 900.0, dropped_before: false,
        },
    });
    for time in [200.0, 300.0, 400.0] {
        hub.apply(&judge, &GameplayEvent { time, column: 1, object_row: None, inner: EventInner::HoldTick });
    }
    let before = hub.snapshot().score;
    hub.apply(&judge, &GameplayEvent { time: 430.0, ..tap(0) });
    assert!((hub.snapshot().score - before - 1000.0).abs() < 1e-6);
}

fn judgement_events(judgements: &[usize]) -> Vec<GameplayEvent> {
    // 判定索引 → delta（OD8 整数域档内代表值：300g≤16 / 300≤40 / 200≤73 / 100≤103 / 50≤127）
    let deltas = [0i32, 30, 90, 140, 170];
    judgements
        .iter()
        .copied()
        .map(|j| tap(if j == 5 { 400 } else { deltas[j] }))
        .collect()
}

/// 锚点一：全 MAX FC → 恰 1,000,000（stable mania ScoreV1 满分）。
#[test]
fn score_v1_all_max_full_combo_is_exactly_one_million() {
    let judge = od8();
    let events: Vec<_> = (0..100).map(|_| tap(0)).collect();
    let mut hub = HubCalculator::new(events.len(), 1.0, 8.0, 1.0, 4);
    for ev in &events {
        hub.apply(&judge, &ev);
    }
    assert!(
        (hub.snapshot().score - 1_000_000.0).abs() < 1e-6,
        "all-MAX FC must equal exactly 1,000,000, got {}",
        hub.snapshot().score
    );
}

/// 锚点二：全 300（无 MAX）FC → 968,750（与物件数无关，公式推演锚）。
#[test]
fn score_v1_all_300_full_combo_is_968_750() {
    let judge = od8();
    // delta=30：300g ≤16 之外、300 窗内。
    let events: Vec<_> = (0..100).map(|_| tap(30)).collect();
    let mut hub = HubCalculator::new(events.len(), 1.0, 8.0, 1.0, 4);
    for ev in &events {
        hub.apply(&judge, &ev);
    }
    assert!(
        (hub.snapshot().score - 968_750.0).abs() < 1e-6,
        "all-300 FC must equal 968,750, got {}",
        hub.snapshot().score
    );
}

/// mod 倍率：HT = 0.5（mania 特例）；DT/HD 等不改分。
#[test]
fn mod_multiplier_table_matches_stable_mania() {
    let all_max = HubMods::default();
    assert_eq!(mod_multiplier(all_max), 1.0);
    assert_eq!(mod_multiplier(HubMods { half_time: true, ..Default::default() }), 0.5);
    assert_eq!(mod_multiplier(HubMods { no_fail: true, ..Default::default() }), 0.5);
    assert_eq!(mod_multiplier(HubMods { easy: true, ..Default::default() }), 0.5);

    // HT 下的全 MAX = 500,000。
    let judge = od8();
    let events: Vec<_> = (0..100).map(|_| tap(0)).collect();
    let mult = mod_multiplier(HubMods {
        half_time: true,
        ..Default::default()
    });
    let mut hub = HubCalculator::new(events.len(), mult, 8.0, 1.0, 4);
    for ev in &events {
        hub.apply(&judge, &ev);
    }
    assert!((hub.snapshot().score - 500_000.0).abs() < 1e-6);
}

/// combo：+1 / miss 归零 / best 记录；acc 权重与 score.rs 同源。
#[test]
fn combo_and_acc_track_judgements() {
    let judge = od8();
    // 2×MAX + 1×miss（miss 用 delta=400 超出全部窗）。
    let events = vec![tap(0), tap(0), tap(400)];
    let mut hub = HubCalculator::new(events.len(), 1.0, 8.0, 1.0, 4);
    for ev in &events {
        hub.apply(&judge, &ev);
    }
    let snap = hub.snapshot();
    assert_eq!(snap.combo, 0, "miss resets combo");
    assert_eq!(snap.max_combo, 2);
    assert_eq!(snap.counts, [2, 0, 0, 0, 0, 1]);
    // acc = (2×1 + 0) / 3。
    assert!((snap.acc - 2.0 / 3.0).abs() < 1e-9);
}

/// HP：mania 零被动掉血——全 MAX 曲线只升不降且乘数收敛；重 miss 曲线
/// 触 0 被钳（pass 成绩不该发生，发生即判定序列有错的自检语义）。
#[test]
fn hp_curve_behaves_per_stable_mania() {
    let judge = od8();
    let events: Vec<_> = (0..200).map(|_| tap(0)).collect();

    // 乘数预计算：满分模拟收敛到有限值。
    let mult = hp_multiplier(&events, 8.0);
    assert!(mult >= 1.0 && mult < 100.0, "multiplier converges, got {mult}");

    // 全 MAX：HP 恒满（回血≥0，钳 1.0）。
    let mut hub = HubCalculator::new(events.len(), 1.0, 8.0, mult, 4);
    for ev in &events {
        hub.apply(&judge, &ev);
    }
    assert!((hub.snapshot().hp - 1.0).abs() < 1e-9, "all-MAX keeps full HP");

    // 连续 miss：血量触 0 后被钳在 0（stable 触 0 即 fail 的自检语义）。
    let misses: Vec<_> = (0..50).map(|_| tap(400)).collect();
    let mut hub = HubCalculator::new(misses.len(), 1.0, 8.0, 1.0, 4);
    for ev in &misses {
        hub.apply(&judge, &ev);
    }
    assert_eq!(hub.snapshot().hp, 0.0, "misses drain to the floor and clamp");
}

/// 判定流整链（经 judgement_of_event 的 stable 合并 LN 语义） smoke：
/// 一根 LN（Hold+Release）计一个对象，分数按合并判定入账。
#[test]
fn ln_scores_through_the_merged_judgement() {
    let judge = od8();
    let chart = Beatmap::parse(
        "osu file format v14\n\n[General]\nMode: 3\n\n[Difficulty]\nCircleSize: 4\nOverallDifficulty: 8\n\n[HitObjects]\n64,192,3000,128,0,3500:0:0:0:\n",
    )
    .unwrap();
    let _ = chart; // 事件手工构造，谱面仅作语义占位（LN 合并判定走 ln_tail_grade）。

    // 头按 delta=0、尾放 delta=0 → 合并 PERFECT：一个对象、MAX 档。
    let hold = GameplayEvent {
        time: 3000.0,
        column: 0,
        object_row: None,
        inner: EventInner::Hold {
            delta: 0.0,
            missed: false,
            head_time: 3000.0,
            tail_time: 3500.0,
            dropped_before: false,
        },
    };
    let release = GameplayEvent {
        time: 3500.0,
        column: 0,
        object_row: None,
        inner: EventInner::Release {
            release_delta: 0.0,
            head_ref_delta: 0.0,
            ln_len_minus_1: 0.0,
            held: false,
            dropped: false,
            missed: false,
            missed_head: false,
            tail_time: 3500.0,
        },
    };
    let mut events = vec![hold];
    for time in [3100.0, 3200.0, 3300.0, 3400.0] {
        events.push(GameplayEvent { time, column: 0, object_row: None, inner: EventInner::HoldTick });
    }
    events.push(release);
    let objects = 1; // stable LN 合并判定 = 一个计分对象

    let mut hub = HubCalculator::new(objects, 1.0, 8.0, 1.0, 4);
    for ev in &events {
        hub.apply(&judge, &ev);
    }
    // 单对象 MAX：unit = 1e6×0.5/1 = 500,000；base 500,000 + bonus 500,000×32×10/320 = 500,000。
    assert!((hub.snapshot().score - 1_000_000.0).abs() < 1e-6);
    assert_eq!(hub.snapshot().counts, [1, 0, 0, 0, 0, 0], "LN merges into ONE MAX judgement (Release carries it)");
    // Four held polls and one merged tail judgement.
    assert_eq!(hub.snapshot().max_combo, 5, "LN 1 单位 + 100ms 格点");
}

#[test]
fn v1_ticks_are_not_recredited_after_a_break_in_another_column() {
    use osr_reply_loader::judge::{note_data, Processor};
    let chart = Beatmap::parse(&OD8_CHART.replace(
        "448,192,10000,1,0,0:0:0:0:",
        "64,192,1000,128,0,1500:0:0:0:\n192,192,1100,1,0,0:0:0:0:",
    )).unwrap();
    let frames = [(1000, 1), (1100, 1), (1200, 1), (1210, 1), (1300, 1), (1500, 0)];
    let mut p = Processor::new_with_frames(od8(), note_data(&chart).unwrap(), 1.0, &frames, &frames);
    p.process_entire();
    let mut hub = HubCalculator::new(2, 1.0, 8.0, 1.0, 4);
    let combos: Vec<_> = p.events.iter().map(|ev| {
        hub.apply(p.judge(), ev);
        hub.snapshot().combo
    }).collect();
    assert_eq!(combos, [0, 1, 2, 0, 1, 2]);
    assert_eq!(hub.tick_granted, 3);
    assert_eq!(hub.snapshot().counts, [1, 0, 0, 0, 0, 1]);
    assert_eq!(hub.snapshot().max_combo, 2);
    assert_eq!(hub.display(2000.0).combo, 2);
}

/// rank 纯 acc 制阈值（wiki Gameplay/Grade mania 表）：SS=100% 精确 /
/// S>95% / A>90% / B>80% / C>70%。
#[test]
fn rank_thresholds_match_stable_grade_table() {
    use osr_reply_loader::hub::rank_of;
    assert_eq!(rank_of(1.0), "SS");
    // ε 门 = f64::EPSILON（2.2e-16，纯表示尾差保险）；现实可达的最小
    // 非满分间隙 ≈ 1/(3×对象数)，远大于它——1e-15 会正确落 S。
    assert_eq!(rank_of(1.0 - f64::EPSILON / 4.0), "SS", "ε 门内（表示尾差）");
    assert_eq!(rank_of(1.0 - 1e-12), "S", "现实量级的尾差落 S");
    assert_eq!(rank_of(0.99), "S");
    assert_eq!(rank_of(0.9500001), "S", "严格大于 95%");
    assert_eq!(rank_of(0.95), "A", "恰 95% 归 A（> 而非 ≥）");
    assert_eq!(rank_of(0.91), "A");
    assert_eq!(rank_of(0.90), "B", "恰 90% 归 B");
    assert_eq!(rank_of(0.81), "B");
    assert_eq!(rank_of(0.80), "C", "恰 80% 归 C");
    assert_eq!(rank_of(0.71), "C");
    assert_eq!(rank_of(0.70), "D", "恰 70% 归 D");
    assert_eq!(rank_of(0.10), "D");
}

/// acc 两位小数（round，stable 实机行为；余数取舍依据见 hub::acc_percent_round2）。
#[test]
fn acc_percent_round2_uses_exact_rational() {
    // 构造：2393 对象里 2341 满权重 + 其余半权重之类不好手拼——直接用
    // 小物件数验证整数域语义：3 对象中 2 个满权重 → acc = 2/3。
    let judge = osr_reply_loader::judge::ManiaJudge::create(
        8.0,
        osr_reply_loader::judge::WindowMode::NoMod,
    )
    .unwrap();
    let ev = |delta: i32| GameplayEvent {
        time: 0.0,
        column: 0,
        object_row: None,
        inner: EventInner::Hit {
            delta: delta as f32,
            missed: false,
            note_time: 0.0,
        },
    };
    let events = vec![ev(0), ev(0), ev(50)]; // MAX/MAX/200（delta=50 在 200 窗内）→ 权重 1+1+2/3
    let mut hub = HubCalculator::new(events.len(), 1.0, 8.0, 1.0, 4);
    for e in &events {
        hub.apply(&judge, &e);
    }
    // acc = (1+1+2/3)/3 = 8/9 = 0.8888…；floor 两位 = 88.89（round 会得 88.89）。
    assert!((hub.snapshot().acc - 8.0 / 9.0).abs() < 1e-9);
    assert_eq!(hub.acc_percent_round2(), 88.89);
}
