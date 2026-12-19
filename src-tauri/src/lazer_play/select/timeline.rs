//! The song select clock and selection transitions.

use super::{carousel::Change, spec::CarouselSpec};
use crate::{
    framework::easing::Easing,
    gpu::songselect_draw::c::CONFIRM_MS,
    intro::{ACTION_END_MS, Action},
};

/// Lazer source: osu.Game/Screens/Select/SongSelect.cs.
pub const DEBOUNCE: f64 = 150.0;
pub const EXIT_MS: f64 = 300.0;

/// The shared timeline stores chart-relative ms. Lazer's animations run
/// at the video rate even when the selected track plays faster or slower.
pub fn real(elapsed_chart_ms: f64, rate: f64) -> f64 {
    elapsed_chart_ms / rate
}

pub fn confirm(rate: f64) -> f64 {
    real(f64::from(CONFIRM_MS), rate)
}

pub fn changes(spec: &CarouselSpec, actions: &[Action], rate: f64) -> Vec<Change> {
    let mut changes = vec![Change { time: 0.0, selected: spec.selected, activated: false }];
    for action in actions {
        let Some(&selected) = spec.rows.get(action.row).filter(|_| action.expanded) else { continue };
        changes.push(Change { time: real(f64::from(action.time_ms), rate), selected, activated: true });
    }
    if changes.last().is_some_and(|c| c.selected != spec.selected) {
        changes.push(Change { time: real(f64::from(ACTION_END_MS), rate), selected: spec.selected, activated: true });
    }
    changes.push(Change { time: confirm(rate), selected: spec.selected, activated: true });
    changes
}

/// queueBeatmapSelection replaces the pending global selection on each
/// carousel change. SelectAndRun cancels the debounce before presenting.
pub fn details(changes: &[Change], confirmed: f64) -> Vec<(f64, usize)> {
    let Some(initial) = changes.first() else { return Vec::new() };
    let mut selections = vec![(initial.time, initial.selected)];
    for (index, change) in changes.iter().enumerate().skip(1) {
        let previous = changes[index - 1].selected;
        if change.selected == previous && change.time < confirmed {
            continue;
        }
        let shown = (change.time + DEBOUNCE).min(confirmed);
        if changes[index + 1..].iter().find(|c| c.selected != change.selected).is_some_and(|c| c.time < shown) {
            continue;
        }
        if selections.last().is_some_and(|&(_, item)| item != change.selected) {
            selections.push((shown, change.selected));
        }
    }
    selections
}

pub fn progress(elapsed: f64, duration: f64, easing: Easing) -> f32 {
    easing.apply((elapsed / duration).clamp(0.0, 1.0)) as f32
}

pub fn exit_alpha(elapsed: f64) -> f32 {
    1.0 - progress(elapsed, EXIT_MS, Easing::OutQuint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dt_changes_the_select_clock_only_once() {
        assert_eq!(real(1050.0, 1.5), 700.0);
        assert_eq!(real(700.0, 1.0), 700.0);
        assert_eq!(confirm(1.5), 2800.0);
        assert_eq!(confirm(1.0), 4200.0);
    }

    #[test]
    fn actions_activate_the_difficulty_and_return_for_confirmation() {
        let spec = CarouselSpec { rows: vec![3, 6], selected: 6, ..Default::default() };
        let actions = [Action { time_ms: 600.0, row: 0, expanded: true }];
        let changes = changes(&spec, &actions, 1.5);
        assert_eq!(changes[1], Change { time: 400.0, selected: 3, activated: true });
        assert_eq!((changes[2].selected, changes[3].selected), (6, 6));
        assert_eq!(changes[3].time, 2800.0);
        let details = details(&changes, 2800.0);
        assert_eq!((details[1], details[2]), ((550.0, 3), (changes[2].time + DEBOUNCE, 6)));
    }

    #[test]
    fn superseded_details_are_never_shown() {
        let changes = [
            Change { time: 0.0, selected: 1, activated: false },
            Change { time: 300.0, selected: 2, activated: true },
            Change { time: 420.0, selected: 3, activated: true },
            Change { time: 900.0, selected: 1, activated: true },
        ];
        assert_eq!(details(&changes, 900.0), [(0.0, 1), (570.0, 3), (900.0, 1)]);
    }

    #[test]
    fn suspension_fades_over_three_hundred_real_milliseconds() {
        assert_eq!(exit_alpha(0.0), 1.0);
        assert_eq!(exit_alpha(150.0), 0.5_f32.powi(5));
        assert_eq!(exit_alpha(300.0), 0.0);
    }
}
