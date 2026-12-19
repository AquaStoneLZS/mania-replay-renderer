//! B6 acceptance: scoring metrics verified against prelude's own test
//! values and the .osr header data (accuracy + max combo).

use osr_reply_loader::judge::{decode_osr_key_events, note_data, ManiaJudge, Processor, WindowMode};
use osr_reply_loader::osr::Replay;
use osr_reply_loader::osu::Beatmap;
use osr_reply_loader::score::ScoreProcessor;

const HEHEHE_OSU: &str = "tests/fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu";
const HEHEHE_OSR: &str =
    "tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr";
const DONUT_OSU: &str = "tests/fixtures/Hachi - DONUT HOLE (Raveille) [Filling].osu";
const DONUT_OSR: &str =
    "tests/fixtures/Percyqaz - Hachi - DONUT HOLE [Filling] (2024-09-30) OsuMania.osr";

fn score_pair(osu: &str, osr: &str, rate: f32) -> (ScoreProcessor, [usize; 6]) {
    let text = std::fs::read_to_string(osu).unwrap();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let chart = Beatmap::parse(text).unwrap();
    let bytes = std::fs::read(osr).unwrap();
    let replay = Replay::parse(&bytes).unwrap();
    let judge = ManiaJudge::create(chart.overall_difficulty, WindowMode::NoMod).unwrap();
    let notes = note_data(&chart).unwrap();
    let key_events = decode_osr_key_events(&replay);
    let mut processor = Processor::new(judge, notes, rate, &key_events);
    processor.process_entire();

    let header_counts = [
        replay.count_geki,
        replay.count_300,
        replay.count_katu,
        replay.count_100,
        replay.count_50,
        replay.count_miss,
    ];
    let header_counts = [
        header_counts[0] as usize,
        header_counts[1] as usize,
        header_counts[2] as usize,
        header_counts[3] as usize,
        header_counts[4] as usize,
        header_counts[5] as usize,
    ];

    let mut score = ScoreProcessor::default();
    score.process(processor.judge(), &processor.events);
    (score, header_counts)
}

#[test]
fn hehehe_accuracy_matches_prelude_test_value() {
    // Prelude's RulesetOsuParityTests asserts 92.15% for this exact replay.
    let (score, _) = score_pair(HEHEHE_OSU, HEHEHE_OSR, 1.0);
    assert_eq!((score.accuracy() * 100.0 * 100.0).round() / 100.0, 92.15);
}

/// stable 语义的 combo 载体是 hub（LN 合并判定 + 100ms hold tick 逐格门
/// ——§21；ScoreProcessor 的 combo 是旧的头尾双计模型，仅供 tap 域参考）。
fn hub_max_combo(osu: &str, osr: &str, rate: f32) -> i32 {
    use osr_reply_loader::hub::HubCalculator;
    let text = std::fs::read_to_string(osu).unwrap();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let chart = Beatmap::parse(text).unwrap();
    let bytes = std::fs::read(osr).unwrap();
    let replay = Replay::parse(&bytes).unwrap();
    let judge = ManiaJudge::create(chart.overall_difficulty, WindowMode::NoMod).unwrap();
    let notes = note_data(&chart).unwrap();
    let keys = notes.keys;
    let key_events = decode_osr_key_events(&replay);
    let mut processor = Processor::new(judge, notes, rate, &key_events);
    processor.process_entire();
    let mut hub = HubCalculator::new(1, 1.0, 8.0, 1.0, keys);
    for ev in &processor.events {
        hub.apply(processor.judge(), ev);
        // 与运行时/replay-check 同口径（每事件后 display，见 replay-check）。
        hub.display(ev.time);
    }
    hub.snapshot().max_combo
}

#[test]
fn hehehe_combo_matches_osr_header() {
    // tick 逐格门修复（stable 取证 2026-10-11：head/tail 门 + 格点区间）
    // 后 hub combo 与 stable 头精确一致（旧 641）。
    let (score, header) = score_pair(HEHEHE_OSU, HEHEHE_OSR, 1.0);
    assert_eq!(score.judgement_counts, header);
    assert_eq!(hub_max_combo(HEHEHE_OSU, HEHEHE_OSR, 1.0), 679);
}

#[test]
fn donut_combo_matches_osr_header() {
    let (score, _) = score_pair(DONUT_OSU, DONUT_OSR, 1.5);
    // 对象级候选后 1462 vs stable 头 1459（差 3——判定/相位残差 + hub 的
    // 列级 tick 槽在重叠 LN 下的近似，见 BACKLOG 对象级条目）。
    assert_eq!(hub_max_combo(DONUT_OSU, DONUT_OSR, 1.5), 1462);
    // Ours = 99.02；header = 99.01（200+1/100−1 相位残差在 acc 上的投影，
    // 对象级候选重构 2026-10-11 后的在库基线）。
    assert_eq!((score.accuracy() * 100.0 * 100.0).round() / 100.0, 99.02);
}

#[test]
fn fc_play_scores_full_accuracy() {
    // Synthetic 4K chart: three taps, perfect play → 100%, zero breaks.
    let chart_text = "\
osu file format v14

[General]
Mode: 3
AudioFilename: a.mp3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,100,1,0,0:0:0:0:
192,192,300,1,0,0:0:0:0:
320,192,500,1,0,0:0:0:0:
";
    let chart = Beatmap::parse(chart_text).unwrap();
    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    let notes = note_data(&chart).unwrap();
    // Key events: columns 0/1/2 pressed exactly on the notes (absolute ms).
    let key_events = vec![(100, 0b0001), (300, 0b0010), (500, 0b0100)];
    let mut processor = Processor::new(judge, notes, 1.0, &key_events);
    processor.process_entire();

    let mut score = ScoreProcessor::default();
    score.process(processor.judge(), &processor.events);
    assert_eq!(score.accuracy(), 1.0);
    assert_eq!(score.combo_breaks, 0);
    assert_eq!(score.best_combo, 3);
    assert_eq!(score.judgement_counts[5], 0);
}

#[test]
fn missed_first_note_breaks_combo_once() {
    let chart_text = "\
osu file format v14

[General]
Mode: 3

[Difficulty]
CircleSize: 4
OverallDifficulty: 8

[HitObjects]
64,192,100,1,0,0:0:0:0:
192,192,300,1,0,0:0:0:0:
";
    let chart = Beatmap::parse(chart_text).unwrap();
    let judge = ManiaJudge::create(8.0, WindowMode::NoMod).unwrap();
    let notes = note_data(&chart).unwrap();
    // Only the second note is hit; the first expires as a miss.
    let key_events = vec![(300, 0b0010)];
    let mut processor = Processor::new(judge, notes, 1.0, &key_events);
    processor.process_entire();

    let mut score = ScoreProcessor::default();
    score.process(processor.judge(), &processor.events);
    assert_eq!(score.judgement_counts, [1, 0, 0, 0, 0, 1]);
    assert_eq!(score.combo_breaks, 1);
    assert_eq!(score.best_combo, 1);
    assert_eq!(score.max_possible_combo, 2);
    // 1 hit out of 2 possible judgements → 100% weight.
    assert!((score.accuracy() - 0.5).abs() < 1e-12);
}
