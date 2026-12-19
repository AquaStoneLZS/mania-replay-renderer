//! skin-check — skin loading report (P1.3 acceptance tool).
//!
//! Loads a skin directory for one key count and prints the resolved layout
//! plus the found/missing element report.
//!
//! Usage: skin-check <skin_dir|builtin|stack> <keys>
//! (`builtin` checks the built-in default skin on its own; a `;`-separated
//! list checks that skin stack with the built-in default below it, and
//! each found element shows its `skinN/` layer.)
//! Exit: 0 = loaded, 2 = usage, 1 = load error.

use std::process::ExitCode;

use osr_reply_loader::skin::{self, ElementKind};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (skin_dir, keys) = match args.as_slice() {
        [dir, keys] => (dir.clone(), keys.parse::<usize>().unwrap_or(0)),
        _ => {
            eprintln!("usage: skin-check <skin_dir|builtin|stack> <keys>");
            return ExitCode::from(2);
        }
    };
    if keys == 0 {
        eprintln!("keys must be >= 1");
        return ExitCode::from(2);
    }

    let stacked = skin_dir == "builtin" || skin_dir.contains(';');
    let skin = if stacked {
        let dirs: Vec<std::path::PathBuf> = skin_dir
            .split(';')
            .filter(|d| !d.is_empty() && *d != "builtin")
            .map(std::path::PathBuf::from)
            .collect();
        skin::SkinStack::new(&dirs).load(keys)
    } else {
        skin::load(std::path::Path::new(&skin_dir), keys)
    };
    let l = &skin.layout;
    println!(
        "layout: keys={keys} column_start={} column_right={} width={:?} spacing={:?} \
         hit_y={} light_y={} score_y={} combo_y={} judgement_line={} keys_under_notes={}",
        l.column_start,
        l.column_right,
        l.widths(),
        l.spacings(),
        l.hit_position,
        l.light_position,
        l.score_position,
        l.combo_position,
        l.judgement_line,
        l.keys_under_notes
    );
    println!(
        "elements found: {} / missing: {}",
        skin.found.len(),
        skin.missing.len()
    );
    for (kind, path) in &skin.found {
        println!(
            "  OK  {:<24} {}",
            element_name(kind),
            if stacked {
                path.to_string_lossy().into_owned()
            } else {
                path.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string()
            }
        );
    }
    for (kind, tried) in &skin.missing {
        println!("  MISS {:<24} tried {}", element_name(kind), tried.join(", "));
    }
    ExitCode::SUCCESS
}

fn element_name(kind: &ElementKind) -> String {
    match kind {
        ElementKind::Key { column } => format!("key{column}"),
        ElementKind::KeyDown { column } => format!("keydown{column}"),
        ElementKind::Note { column } => format!("note{column}"),
        ElementKind::NoteHead { column } => format!("notehead{column}"),
        ElementKind::NoteBody { column } => format!("notebody{column}"),
        ElementKind::NoteTail { column } => format!("notetail{column}"),
        ElementKind::StageLeft => "stage-left".into(),
        ElementKind::StageRight => "stage-right".into(),
        ElementKind::StageBottom => "stage-bottom".into(),
        ElementKind::StageHint => "stage-hint".into(),
        ElementKind::WarningArrow => "mania-warningarrow".into(),
        ElementKind::StageLight => "stage-light".into(),
        ElementKind::LightingN => "lighting-n".into(),
        ElementKind::LightingL => "lighting-l".into(),
        ElementKind::Hit0 => "hit0".into(),
        ElementKind::Hit50 => "hit50".into(),
        ElementKind::Hit100 => "hit100".into(),
        ElementKind::Hit200 => "hit200".into(),
        ElementKind::Hit300 => "hit300".into(),
        ElementKind::Hit300g => "hit300g".into(),
        ElementKind::ScoreDigit { digit } => format!("score{digit}"),
        ElementKind::ScoreComma => "score-comma".into(),
        ElementKind::ScoreDot => "score-dot".into(),
        ElementKind::ScorePercent => "score-percent".into(),
        ElementKind::ScoreX => "score-font-x".into(),
        ElementKind::ComboDigit { digit } => format!("combo{digit}"),
        ElementKind::ScorebarBg => "scorebar-bg".into(),
        ElementKind::ScorebarColour => "scorebar-colour".into(),
        ElementKind::RankingPanel => "ranking-panel".into(),
        ElementKind::RankingTitle => "ranking-title".into(),
        ElementKind::RankingGraph => "ranking-graph".into(),
        ElementKind::RankingHit { judgement } => format!("ranking-judgement-{judgement}"),
        ElementKind::RankingMaxCombo => "ranking-maxcombo".into(),
        ElementKind::RankingAccuracy => "ranking-accuracy".into(),
        ElementKind::RankingPerfect => "ranking-perfect".into(),
        ElementKind::RankingBackgroundOverlay => "ranking-background-overlay".into(),
        ElementKind::RankingGrade { grade, silver } => match (grade, silver) {
            (0, false) => "ranking-x".into(),
            (0, true) => "ranking-xh".into(),
            (1, true) => "ranking-sh".into(),
            _ => format!("ranking-{}", ["s", "a", "b", "c", "d"][(*grade).clamp(1, 5) - 1]),
        },
        ElementKind::RankingRetry => "ranking-retry".into(),
        ElementKind::RankingReplay => "ranking-replay".into(),
        ElementKind::RankingBack => "ranking-back".into(),
        ElementKind::SongselectTop => "songselect-top".into(),
        ElementKind::SongselectBottom => "songselect-bottom".into(),
        ElementKind::MenuButtonBackground => "menu-button-background".into(),
        ElementKind::SelectionNorecords => "selection-norecords".into(),
        ElementKind::SelectionMode => "selection-mode".into(),
        ElementKind::SelectionMods => "selection-mods".into(),
        ElementKind::SelectionRandom => "selection-random".into(),
        ElementKind::SelectionOptions => "selection-options".into(),
        ElementKind::Star => "star".into(),
        ElementKind::ModeManiaSmall => "mode-mania-small".into(),
        ElementKind::ModeMania => "mode-mania".into(),
        ElementKind::Countdown(index) => osr_reply_loader::intro::COUNTDOWN_IMAGES[*index].into(),
        ElementKind::ModIcon(bit) => osr_reply_loader::mods::STABLE_ENUM
            .iter()
            .find(|(b, _, _)| b == bit)
            .map(|(_, name, _)| format!("selection-mod-{}", name.to_lowercase()))
            .unwrap_or_default(),
        ElementKind::SelectionTab => "selection-tab".into(),
        ElementKind::Cursor => "cursor".into(),
        ElementKind::MenuBack => "menu-back".into(),
        ElementKind::PlaySkip => "play-skip".into(),
        ElementKind::ScoreEntryGlyph(i) => format!("scoreentry-{}", osr_reply_loader::gpu::scoreboard_draw::GLYPH_NAMES[*i]),
        ElementKind::ScoreboardExplosion(n) => format!("scoreboard-explosion-{n}"),
        ElementKind::EditorRateArrow => "editor-rate-arrow".into(),
        ElementKind::RankingGradeSmall { grade } => {
            format!("ranking-{}-small", ["x", "s", "a", "b", "c", "d"][(*grade).min(5)])
        }
    }
}
