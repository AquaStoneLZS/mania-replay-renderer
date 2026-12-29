//! replay-check — replay/chart parity checker.
//!
//! For each `.osr`: parse it, auto-locate the beatmap `.osu` by MD5 inside
//! the songs directory, re-judge the replay against the chart, and diff the
//! produced judgement counts against the counts stored in the `.osr`
//! header (AGENTS.md §6: the header counts are what stable itself judged).
//!
//! Verdicts:
//! - `PASS`   — all six buckets match the header exactly
//! - `PASS*`  — rate ≠ 1 and only the 300g/300 buckets differ (defensive:
//!              the pitfalls-§2 boundary gap is believed closed; kept
//!              in case a future DT chart trips it)
//! - `FAIL`   — anything else
//!
//! Usage: replay-check [--songs <dir>] <replay.osr> [more.osr ...]
//! Exit: 0 = every replay PASS/PASS*, 1 = any FAIL or error, 2 = usage.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use md5::{Digest, Md5};

use osr_reply_loader::hub::ScoreMode;
use osr_reply_loader::judge::{
    decode_osr_key_events, decode_stable_frames, note_data, EventInner, ManiaJudge, Processor, WindowSet,
};
use osr_reply_loader::mods::ReplayMods;
use osr_reply_loader::osr::Replay;
use osr_reply_loader::osu::Beatmap;
use osr_reply_loader::score::ScoreProcessor;

fn md5_hex(bytes: &[u8]) -> String {
    let mut hasher = Md5::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn collect_osu_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_osu_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("osu") {
            out.push(path);
        }
    }
}

fn main() -> ExitCode {
    let mut songs_dir = PathBuf::from("testdata/songs");
    let mut replays: Vec<String> = Vec::new();

    let mut args = std::env::args().skip(1);
    let mut hub_max = false;
    // 前奏跳过对账：stable 把它算的跳过目标写在回放第 2 帧（−1 = 不可跳）。
    let mut skip_check: Option<f64> = None;
    let mut skip_tally = [0usize; 4]; // target match, target mismatch, offer match, offer mismatch
    let mut dump_grades = false;
    let mut sweep_od = false;
    // Rendering mode and scoring rules are independent.
    let mut window_set = WindowSet::V1;
    let mut score_mode = ScoreMode::V1;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--songs" => match args.next() {
                Some(d) => songs_dir = PathBuf::from(d),
                None => {
                    eprintln!("--songs needs a directory argument");
                    return ExitCode::from(2);
                }
            },
            // 诊断：打印 hub 口径 max combo（含 100ms hold tick）。
            "--hub-max" => hub_max = true,
            "--skip-check" => match args.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(hp) => skip_check = Some(hp),
                None => {
                    eprintln!("--skip-check needs the skin HitPosition (e.g. 402)");
                    return ExitCode::from(2);
                }
            },
            // 诊断：dump 事件级判定序列（离线比对 score 公式用）。
            "--dump-grades" => dump_grades = true,
            "--sweep-od" => sweep_od = true,
            "--score-mode" => match args.next().as_deref() {
                Some("v1") => {
                    window_set = WindowSet::V1;
                    score_mode = ScoreMode::V1;
                }
                Some("v2") => {
                    window_set = WindowSet::ScoreV2;
                    score_mode = ScoreMode::V2;
                }
                Some("lazer") | Some("v3") => {
                    // v3 = lazer 俗称（与 wasm 的 setScoreMode 别名一致）。
                    window_set = WindowSet::Lazer;
                    score_mode = ScoreMode::Lazer;
                }
                other => {
                    eprintln!("--score-mode needs v1|v2|lazer, got {other:?}");
                    return ExitCode::from(2);
                }
            },
            _ => replays.push(arg),
        }
    }
    if replays.is_empty() {
        eprintln!("usage: replay-check [--songs <dir>] <replay.osr> [more.osr ...]");
        return ExitCode::from(2);
    }

    // MD5 index of the chart library.
    let mut osu_files = Vec::new();
    collect_osu_files(&songs_dir, &mut osu_files);
    let mut index: Vec<(String, PathBuf)> = Vec::new();
    for path in &osu_files {
        match std::fs::read(path) {
            Ok(bytes) => index.push((md5_hex(&bytes), path.clone())),
            Err(e) => eprintln!("warning: cannot read {}: {e}", path.display()),
        }
    }
    println!(
        "chart index: {} maps from {}",
        index.len(),
        songs_dir.display()
    );

    let mut failures = 0;
    let mut checked = 0;
    let mut exact_counts = 0;
    let mut exact_scores = 0;
    let mut exact_combos = 0;
    let mut exact_all = 0;
    for path in &replays {
        let verdict = (|| -> Result<&'static str, String> {
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            let replay = Replay::parse(&bytes).map_err(|e| e.to_string())?;

            let chart_path = index
                .iter()
                .find(|(md5, _)| *md5 == replay.beatmap_md5)
                .map(|(_, p)| p.clone())
                .ok_or_else(|| {
                    format!(
                        "beatmap MD5 {} not found in songs dir (map the chart or pass --songs)",
                        replay.beatmap_md5
                    )
                })?;
            let chart_text = std::fs::read_to_string(&chart_path)
                .map_err(|e| e.to_string())?;
            let chart_text = chart_text.strip_prefix('\u{feff}').unwrap_or(&chart_text);
            let chart = Beatmap::parse(chart_text).map_err(|e| e.to_string())?;
            if chart.mode != 3 {
                return Err(format!("{} is not a mania chart", chart_path.display()));
            }
            if let Some(hit_position) = skip_check {
                let recorded = osr_reply_loader::intro::recorded_skip(&replay);
                let ours = osr_reply_loader::intro::chart_skip_target(&chart, chart_text, hit_position);
                let offered = ours.is_some_and(|(_, offered)| offered);
                skip_tally[if offered == recorded.is_some() { 2 } else { 3 }] += 1;
                if let (Some((target, _)), Some((ours, _))) = (recorded, ours) {
                    let hit = (target - ours).abs() < 0.5;
                    skip_tally[if hit { 0 } else { 1 }] += 1;
                    if !hit {
                        println!("  skip target: stable {target} vs ours {ours}");
                    }
                }
                if offered != recorded.is_some() {
                    println!("  skip offered: stable {} vs ours {offered}", recorded.is_some());
                }
                return Ok("SKIP");
            }

            let mods = ReplayMods(replay.mods);
            let rate = replay.rate();
            let mut judge = ManiaJudge::create_with(
                chart.overall_difficulty,
                mods.window_mode(),
                window_set,
            )
            .map_err(|e| e.to_string())?;
            let mut notes = note_data(&chart).map_err(|e| e.to_string())?;
            notes.reorder_columns(&replay.column_order(notes.keys)?);
            judge.set_rate(rate);
            let keys = key_events(&replay);
            let frames = decode_stable_frames(&replay);
            let mut processor = Processor::new_with_frames(
                judge.clone(), notes.clone(), rate, &keys, &frames,
            );
            processor.process_entire();
            if window_set == WindowSet::Lazer {
                if let Some(target) = replay.lazer_counts() {
                    let mut raw = [0u32; 6];
                    for ev in &processor.events {
                        if let Some(grade) = judge.judgement_of_event(ev) {
                            raw[grade] += 1;
                        }
                    }
                    let inferred = judge.reconcile_lazer_tails(&processor.events, target);
                    println!("  lazer: raw={raw:?} inferred_releases={inferred}");
                    if inferred > 0 {
                        processor = Processor::new(judge.clone(), notes.clone(), rate, &keys);
                        processor.process_entire();
                    }
                }
            }

            let mut score = ScoreProcessor::default();
            score.process(processor.judge(), &processor.events);

            // 判定域诊断：OD 0-10 扫描——哪个 OD 能复现 stable 头。
            if sweep_od {
                for od in 0..=10i32 {
                    let j2 = ManiaJudge::create(od as f32, mods.window_mode())
                        .map_err(|e| e.to_string())?;
                    let n2 = notes.clone();
                    let mut p2 = Processor::new_with_frames(j2, n2, rate, &keys, &frames);
                    p2.process_entire();
                    let mut sc2 = ScoreProcessor::default();
                    sc2.process(p2.judge(), &p2.events);
                    println!(
                        "  sweep od={od:>2}: {:?} acc={:.2}%",
                        sc2.judgement_counts,
                        sc2.accuracy() * 100.0
                    );
                }
            }

            // 总是算 hub 分数（与 stable 头分数比对），--hub-max 再补 combo。
            let hub_params0 = osr_reply_loader::hub::HubParams::from_events(
                &judge,
                &processor.events,
                notes.keys,
                mods.hp_drain(chart.hp_drain),
                mods.score_multiplier(score_mode, replay.lazer_score_multiplier()),
            );
            let mut hub0 = hub_params0.calculator();
            // 计分体系：按 --score-mode 切 hub 的公式（V1/V2/Lazer）。
            hub0.set_mode(score_mode);
            let judge_ref0 = processor.judge();
            for ev in &processor.events {
                hub0.apply(judge_ref0, ev);
            }
            let hub_score_last = hub0.snapshot().score;

            // Include V1 ticks in peak combo, separately from LN head and tail misses.
            if hub_max {
                let mut hub = hub_params0.calculator();
                hub.set_mode(score_mode);
                let judge_ref = processor.judge();
                let mut last_t = 0.0f32;
                // Trace up to 40 combo decreases.
                let mut drops_log: Vec<(usize, u8, f32, i32, i32)> = Vec::new();
                let mut prev_c = 0i32;
                for (idx, ev) in processor.events.iter().enumerate() {
                    hub.apply(judge_ref, ev);
                    hub.display(ev.time);
                    last_t = last_t.max(ev.time);
                    let kind = match &ev.inner {
                        EventInner::Hit { .. } => 0u8,
                        EventInner::Hold { .. } => 1,
                        EventInner::Release { .. } => 2,
                        EventInner::DropHold | EventInner::RepeatDropHold => 3,
                        EventInner::RegrabHold => 4,
                        EventInner::GhostTap => 5,
                        EventInner::ComboBreak => 6,
                        EventInner::HoldTick => 7,
                    };
                    let c = hub.snapshot().combo;
                    if c < prev_c && drops_log.len() < 40 {
                        drops_log.push((idx, kind, ev.time, prev_c, c));
                    }
                    prev_c = c;
                }
                hub.display(last_t);
                for (idx, kind, t, from, to) in &drops_log {
                    println!("  combo-drop: idx={idx} kind={kind} t={t} {from}→{to}");
                }
                let ln_total = processor
                    .events
                    .iter()
                    .filter(|e| matches!(e.inner, EventInner::Hold { .. }))
                    .count();
                let head_miss = processor
                    .events
                    .iter()
                    .filter(|e| {
                        matches!(
                            e.inner,
                            EventInner::Hold { missed: true, .. }
                        )
                    })
                    .count();
                let rel_miss = processor
                    .events
                    .iter()
                    .filter(|e| {
                        matches!(e.inner, EventInner::Release { .. })
                            && processor.judge().judgement_of_event(e) == Some(5)
                    })
                    .count();
                println!(
                    "  hub max_combo (含 100ms tick): {} | ln={} head_miss={} rel_miss={} ticks_settled={}",
                    hub.snapshot().max_combo,
                    ln_total,
                    head_miss,
                    rel_miss,
                    hub.tick_granted
                );
                // 诊断：事件类型计数 + max 成分分解（链/tick 归因）。
                let mut kind_counts = [0usize; 5];
                for e in &processor.events {
                    kind_counts[match &e.inner {
                        EventInner::Hit { .. } => 0,
                        EventInner::Hold { .. } => 1,
                        EventInner::Release { .. } => 2,
                        EventInner::DropHold | EventInner::RepeatDropHold => 3,
                        EventInner::RegrabHold
                        | EventInner::GhostTap
                        | EventInner::ComboBreak => 4,
                        EventInner::HoldTick => continue,
                    }] += 1;
                }
                println!(
                    "  hub final_combo={} max_formed_at(t)={} hub_counts={:?}",
                    hub.snapshot().combo,
                    hub.max_combo_time,
                    hub.snapshot().counts
                );
                println!(
                    "  events: hit={} hold={} release={} drop={} regrab/ghost={}",
                    kind_counts[0],
                    kind_counts[1],
                    kind_counts[2],
                    kind_counts[3],
                    kind_counts[4]
                );
            }

            // 诊断：事件级判定序列（grade 序 + 头尾 delta），供离线比对
            // score 公式。
            // K is a V1 held tick, B a repeated combo break. Neither has a grade.
            if dump_grades {
                for (idx, ev) in processor.events.iter().enumerate() {
                    let (kind, grade, hd, rd) = match &ev.inner {
                        EventInner::Hit { delta, .. } => (
                            'H',
                            processor.judge().judgement_of_event(ev).unwrap_or(5),
                            *delta,
                            f32::NAN,
                        ),
                        EventInner::Hold { delta, missed: _, .. } => (
                            'D',
                            // V2 的头判定（0-5；None=零贡献 → 255）；V1 头恒 None。
                            processor.judge().judgement_of_event(ev).unwrap_or(255),
                            *delta,
                            f32::NAN,
                        ),
                        EventInner::Release { release_delta, head_ref_delta, .. } => (
                            'R',
                            processor.judge().judgement_of_event(ev).unwrap_or(5),
                            *head_ref_delta,
                            *release_delta,
                        ),
                        EventInner::DropHold | EventInner::RepeatDropHold => ('X', 255, f32::NAN, f32::NAN),
                        EventInner::RegrabHold => ('G', 255, f32::NAN, f32::NAN),
                        EventInner::GhostTap => ('T', 255, f32::NAN, f32::NAN),
                        EventInner::ComboBreak => ('B', 255, f32::NAN, f32::NAN),
                        EventInner::HoldTick => ('K', 255, f32::NAN, f32::NAN),
                    };
                    println!(
                        "G {} {} {} {:.2} {:.2} {}",
                        idx, kind, ev.time, hd, rd, grade
                    );
                }
                println!(
                    "S ln_all={} objects={} od={}",
                    processor
                        .events
                        .iter()
                        .filter(|e| matches!(e.inner, EventInner::Hold { .. }))
                        .count(),
                    score.judgement_counts.iter().sum::<usize>(),
                    chart.overall_difficulty
                );
            }

            let header = [
                replay.count_geki as usize,
                replay.count_300 as usize,
                replay.count_katu as usize,
                replay.count_100 as usize,
                replay.count_50 as usize,
                replay.count_miss as usize,
            ];
            let counts = if window_set != WindowSet::V1 {
                // V2/V3 计数口径 = 头尾拆分（Hold 头 = 独立计分判定，
                // 权重表 305 制已在 hub 计分器实现；此处只做判定分布对账）。
                let mut c = [0usize; 6];
                for ev in &processor.events {
                    if let Some(j) = processor.judge().judgement_of_event(ev) {
                        c[j.min(5)] += 1;
                    }
                }
                c
            } else {
                score.judgement_counts
            };
            println!(
                "  score: stable_header={} ours_hub={:.0}",
                replay.total_score, hub_score_last
            );
            let names = ["300g", "300", "200", "100", "50", "miss"];
            let mismatches: Vec<String> = names
                .iter()
                .zip(counts.iter().zip(header.iter()))
                .filter_map(|(n, (ours, want))| {
                    (ours != want).then(|| format!("{n}: ours {ours} vs header {want}"))
                })
                .collect();

            let all_match = mismatches.is_empty();
            let boundary_only = window_set != WindowSet::Lazer && rate != 1.0
                && !mismatches.is_empty()
                && mismatches.iter().all(|m| m.starts_with("300g:") || m.starts_with("300:"));
            let verdict = if all_match {
                "PASS"
            } else if boundary_only {
                "PASS*"
            } else {
                "FAIL"
            };

            println!(
                "{path}: {verdict} | player={:?} rate={rate} od={} map={}",
                replay.player_name,
                judge.od,
                chart_path.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
            );
            // Compare the same combo as the HUD, separately from the grade verdict.
            let hub_combo = hub0.snapshot().max_combo;
            let combo_match = hub_combo == i32::from(replay.max_combo);
            let score_match = hub_score_last.round_ties_even() == f64::from(replay.total_score);
            checked += 1;
            exact_counts += i32::from(all_match);
            exact_scores += i32::from(score_match);
            exact_combos += i32::from(combo_match);
            exact_all += i32::from(all_match && score_match && combo_match);
            println!(
                "  ours  (300g/300/200/100/50/miss): {counts:?} acc={:.2}% best_combo={} (hub)",
                hub0.snapshot().acc * 100.0,
                hub_combo
            );
            // V2/lazer 的 combo 语义与 V1 不同（V2 tick 不计连击、lazer 逐对象
            // 计 combo）——V2 combo 存在已知残差，combo 对账暂仅覆盖 V1 口径。
            if window_set == WindowSet::V1 && hub_combo != replay.max_combo as i32 {
                println!(
                    "  DIFF combo: ours {hub_combo} vs header {}",
                    replay.max_combo
                );
            }
            println!(
                "  header(300g/300/200/100/50/miss): {header:?}"
            );
            if !mismatches.is_empty() {
                for m in &mismatches {
                    println!("  DIFF {m}");
                }
                if boundary_only {
                    println!("  (rate != 1, 300g/300 boundary-only diff — docs/dev/pitfalls §2)");
                }
            }
            Ok(verdict)
        })();

        match verdict {
            Ok("PASS") | Ok("PASS*") | Ok("SKIP") => {}
            Ok(_) => failures += 1,
            Err(e) => {
                eprintln!("{path}: FAILED — {e}");
                failures += 1;
            }
        }
    }
    if skip_check.is_some() {
        let [hit, miss, offer_hit, offer_miss] = skip_tally;
        println!("skip target: {hit} match / {miss} differ; skip offered: {offer_hit} match / {offer_miss} differ");
        failures += miss + offer_miss;
    } else if checked > 0 {
        println!(
            "exact: checked={checked} counts={exact_counts} score={exact_scores} max_combo={exact_combos} all={exact_all}"
        );
    }

    if failures > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn key_events(replay: &Replay) -> Vec<(i64, u16)> {
    decode_osr_key_events(replay)
}
