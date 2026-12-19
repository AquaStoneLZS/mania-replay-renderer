//! lazer's UI samples around the replay (PLAN D14, L4.4): song select's
//! activation, confirmation and leaderboard swishes, and the results
//! screen's flair.
//!
//! Lazer source: osu.Game/Screens/Select/BeatmapCarousel.cs (`playActivationSound`;
//! its debounce never records a playback, so every activation plays),
//! osu.Game/Screens/Select/SoloSongSelect.cs (`OnStart`), osu.Game/Screens/Select/
//! BeatmapLeaderboardWedge.cs (`SetScores`), osu.Game/Screens/Ranking/ResultsScreen.cs
//! (`OnEntering`, `PlayApplause`), osu.Game/Screens/Ranking/Expanded/
//! ExpandedPanelTopContent.cs, osu.Game/Screens/Ranking/Expanded/Accuracy/AccuracyCircle.cs,
//! osu.Game/Screens/Ranking/ScorePanel.cs (the first expansion happens before
//! the panel loads and plays nothing) and osu.Game/OsuGameBase.cs
//! (`SFX_STEREO_STRENGTH`).
//!
//! Times here are real ms: song select's clock, or the results screen's
//! from the push. The session maps them onto the chart clock.

use serde::{Deserialize, Serialize};

use super::{
    carousel::Change,
    results::{ACCURACY_TRANSFORM_DELAY, ACCURACY_TRANSFORM_DURATION, Final, TEXT_APPEAR_DELAY},
    spec::SelectSpec,
};
use crate::framework::easing::Easing;

/// `OsuGameBase.SFX_STEREO_STRENGTH`.
const SFX_STEREO_STRENGTH: f64 = 0.6;
/// `AccuracyCircle`: the swoosh, the score ticks, the applause.
const SWOOSH_PRE_DELAY: f64 = 443.0;
const SWOOSH_VOLUME: f64 = 0.4;
const TICK_DEBOUNCE_START: f64 = 18.0;
const TICK_DEBOUNCE_END: f64 = 300.0;
const TICK_VOLUME_START: f64 = 0.6;
const TICK_VOLUME_END: f64 = 1.0;
const APPLAUSE_PRE_DELAY: f64 = 545.0;
const APPLAUSE_VOLUME: f64 = 0.8;
/// `AccuracyCircle.badges` holds all six badges.
const BADGE_COUNT: usize = 6;

/// The samples, as indices into the scene's sound files.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSounds {
    /// `SongSelect/select-difficulty`, `confirm-selection`, `leaderboard-score`.
    pub select_difficulty: Option<usize>,
    pub confirm_selection: Option<usize>,
    pub leaderboard_score: Option<usize>,
    /// `UI/overlay-pop-in`, `Results/score-panel-top-appear`.
    pub overlay_pop_in: Option<usize>,
    pub panel_top_appear: Option<usize>,
    /// The circle's skinnable samples.
    pub swoosh_up: Option<usize>,
    pub score_tick: Option<usize>,
    pub badge_dink: Option<usize>,
    pub badge_dink_max: Option<usize>,
    /// `rank-impact-fail-d`, `-fail`, `-pass`, `-pass-ss`.
    pub rank_impact: [Option<usize>; 4],
    /// The applause per rank, D … XH (the legacy `applause` first from B).
    pub applause: [Option<usize>; 8],
}

/// One sample to play: real ms, sound, volume, balance, frequency.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiCue {
    pub time: f64,
    pub sound: usize,
    pub volume: f64,
    pub balance: f64,
    pub rate: f64,
}

fn cue(time: f64, sound: Option<usize>, volume: f64, balance: f64, rate: f64) -> Option<UiCue> {
    Some(UiCue { time, sound: sound?, volume, balance, rate })
}

/// A uniform draw in `lo..lo + range` for a seeded `RNG.NextDouble`.
fn random(seed: u64, lo: f64, range: f64) -> f64 {
    lo + f64::from(crate::lazer_play::judgement::random(seed, 0.0, 1.0)) * range
}

/// Song select's samples (song select's clock): every activation plays
/// `select-difficulty`, the confirmation also `confirm-selection`, and each
/// `SetScores` swishes its visible rows 200 + 30·i ms in (balance −0.3,
/// frequency 0.98–1.02). `size` is the UI size.
pub fn select_cues(spec: &SelectSpec, sounds: &UiSounds, changes: &[Change], confirmed: f64, size: [f32; 2]) -> Vec<UiCue> {
    let mut out = Vec::new();
    for change in changes.iter().filter(|c| c.activated) {
        out.extend(cue(change.time, sounds.select_difficulty, 1.0, 0.0, 1.0));
    }
    out.extend(cue(confirmed, sounds.confirm_selection, 1.0, 0.0, 1.0));
    if spec.labels.ranking_tab {
        for (k, &(shown, item)) in super::timeline::details(changes, confirmed).iter().enumerate() {
            // Scores set at the confirmation never show.
            if shown >= confirmed {
                continue;
            }
            let Some(details) = spec.details.iter().find(|d| d.item == item) else { continue };
            for i in 0..super::details::visible_rows(size, details.scores.len()) {
                let at = shown + super::details::row_delay(i);
                // The wedge stops updating once song select has faded out.
                if at >= confirmed + super::timeline::EXIT_MS {
                    continue;
                }
                let rate = random(((k as u64) << 32) | i as u64, 0.98, 0.04);
                out.extend(cue(at, sounds.leaderboard_score, 1.0, -SFX_STEREO_STRENGTH / 2.0, rate));
            }
        }
    }
    out
}

/// `AccuracyCircle.Update`'s ticks on frames `1000 / update_hz` apart:
/// (time, volume, frequency) from the ticking start to the rank text.
fn score_ticks(update_hz: f64, target: f64) -> Vec<(f64, f64, f64)> {
    let step = 1000.0 / if update_hz > 0.0 { update_hz } else { 60.0 };
    let start = ACCURACY_TRANSFORM_DELAY;
    let stop = ACCURACY_TRANSFORM_DELAY + TEXT_APPEAR_DELAY;
    let eased = |t: f64| Easing::OutSine.apply(((t - start) / ACCURACY_TRANSFORM_DURATION).clamp(0.0, 1.0));
    let mut out = Vec::new();
    let mut last = 0.0;
    let mut frame = (start / step).ceil() * step;
    while frame < stop {
        let debounce = TICK_DEBOUNCE_START + (TICK_DEBOUNCE_END - TICK_DEBOUNCE_START) * eased(frame);
        if frame - last >= debounce {
            let p = eased(frame);
            out.push((frame, TICK_VOLUME_START + (TICK_VOLUME_END - TICK_VOLUME_START) * p, 1.0 + target * p));
            last = frame;
        }
        frame += step;
    }
    out
}

/// The results screen's samples (ms from the push).
pub fn results_cues(sounds: &UiSounds, fin: &Final, silver: bool, update_hz: f64) -> Vec<UiCue> {
    use super::results::accuracy::{badge_times, target_accuracy};
    let mut out = Vec::new();
    out.extend(cue(0.0, sounds.overlay_pop_in, 1.0, 0.0, 1.0));
    out.extend(cue(0.0, sounds.panel_top_appear, 1.0, 0.0, 1.0));
    out.extend(cue(SWOOSH_PRE_DELAY, sounds.swoosh_up, SWOOSH_VOLUME, 0.0, 1.0));
    let target = target_accuracy(fin.accuracy, fin.rank);
    for (time, volume, rate) in score_ticks(update_hz, target) {
        out.extend(cue(time, sounds.score_tick, volume, 0.0, rate));
    }
    for (n, (_, time)) in badge_times(fin.accuracy, fin.rank, silver).into_iter().enumerate() {
        let dink = if n < BADGE_COUNT - 1 { sounds.badge_dink } else { sounds.badge_dink_max };
        out.extend(cue(time, dink, 1.0, 0.0, 1.0 + n as f64 * 0.05));
    }
    let text = ACCURACY_TRANSFORM_DELAY + TEXT_APPEAR_DELAY;
    // `impactSampleName`: D; C and B; A, S and SH; X and XH.
    let impact = match fin.rank {
        0 => 0,
        1 | 2 => 1,
        3..=5 => 2,
        _ => 3,
    };
    out.extend(cue(text, sounds.rank_impact[impact], 1.0, 0.0, 1.0));
    out.extend(cue(text + APPLAUSE_PRE_DELAY, sounds.applause[fin.rank.min(7)], APPLAUSE_VOLUME, 0.0, 1.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_slow_down_and_rise_in_pitch_until_the_rank_text() {
        let ticks = score_ticks(1000.0, 0.95);
        assert_eq!(ticks[0], (450.0, 0.6, 1.0));
        assert!(ticks.iter().all(|t| t.0 < 1950.0));
        let gaps: Vec<f64> = ticks.windows(2).map(|w| w[1].0 - w[0].0).collect();
        assert!(gaps.first().unwrap() <= gaps.last().unwrap());
        // Half the transform in: OutSine(0.5) = sin(π/4) of the way to 1 + 0.95.
        let last = ticks.last().unwrap().2;
        assert!(last > 1.6 && last < 1.0 + 0.95 * std::f64::consts::FRAC_1_SQRT_2);
    }

    #[test]
    fn results_cues_follow_the_circle() {
        let sounds = UiSounds {
            overlay_pop_in: Some(0), swoosh_up: Some(1), badge_dink: Some(2), badge_dink_max: Some(3),
            rank_impact: [Some(4), Some(5), Some(6), Some(7)], applause: [Some(8); 8], ..Default::default()
        };
        let fin = Final { accuracy: 0.97, rank: 4, ..Default::default() };
        let cues = results_cues(&sounds, &fin, false, 60.0);
        assert_eq!(cues[0].time, 0.0);
        assert!(cues.iter().any(|c| c.sound == 1 && c.time == 443.0 && c.volume == 0.4));
        let dinks: Vec<_> = cues.iter().filter(|c| c.sound == 2).collect();
        assert_eq!(dinks.len(), 5);
        assert!((dinks[4].rate - 1.2).abs() < 1e-9);
        assert!(cues.iter().any(|c| c.sound == 6 && c.time == 1950.0));
        assert!(cues.iter().any(|c| c.sound == 8 && c.time == 2495.0 && c.volume == 0.8));
    }

    #[test]
    fn every_activation_plays_and_the_confirmation_adds_its_own() {
        let sounds = UiSounds { select_difficulty: Some(0), confirm_selection: Some(1), ..Default::default() };
        let changes = [
            Change { time: 0.0, selected: 1, activated: false },
            Change { time: 500.0, selected: 2, activated: true },
            Change { time: 2800.0, selected: 1, activated: true },
        ];
        let cues = select_cues(&SelectSpec::default(), &sounds, &changes, 2800.0, [1365.0, 768.0]);
        let times: Vec<_> = cues.iter().map(|c| (c.time, c.sound)).collect();
        assert_eq!(times, [(500.0, 0), (2800.0, 0), (2800.0, 1)]);
    }
}
