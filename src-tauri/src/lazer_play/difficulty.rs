//! Mania difficulty and performance for the lazer gameplay HUD.

use crate::osu::{Beatmap, ObjectKind};

#[derive(Clone, Copy, Debug, Default)]
pub struct Attributes {
    pub stars: f64,
    pub max_combo: usize,
}

pub struct Difficulty {
    pub full: Attributes,
    timed: Vec<(f64, Attributes)>,
}

#[derive(Clone, Copy)]
struct Note {
    start: f64,
    end: f64,
    column: usize,
    combo: usize,
}

impl Difficulty {
    pub fn timed_attributes(&self) -> &[(f64, Attributes)] {
        &self.timed
    }

    /// Lazer source: osu.Game.Rulesets.Mania/Difficulty/ManiaDifficultyCalculator.cs
    /// and osu.Game/Rulesets/Difficulty/DifficultyCalculator.cs.
    pub fn new(chart: &Beatmap, rate: f64) -> Self {
        let keys = (chart.circle_size.round_ties_even() as usize).max(1);
        let notes: Vec<_> = chart.hit_objects.iter().map(|object| {
            let start = f64::from(object.time_ms);
            let end = match object.kind {
                ObjectKind::Hold { end_ms, .. } => f64::from(end_ms).max(start),
                _ => start,
            };
            Note {
                start,
                end,
                column: usize::from(chart.column_of(object)).min(keys - 1),
                combo: 1 + ((end - start) / 100.0) as usize,
            }
        }).collect();
        let mut sorted = notes.clone();
        legacy_sort(&mut sorted, 32);
        let mut strain = Strain::new(keys);
        let mut timed = Vec::with_capacity(notes.len());
        let mut index = 1;
        let mut attributes = Attributes::default();
        for note in notes {
            while index < sorted.len() && sorted[index].end <= note.end {
                strain.process(sorted[index], sorted[index - 1], rate);
                index += 1;
            }
            attributes.max_combo += note.combo;
            attributes.stars = strain.stars();
            timed.push((note.end, attributes));
        }
        // The full calculation always consumes every difficulty object.
        while index < sorted.len() {
            strain.process(sorted[index], sorted[index - 1], rate);
            index += 1;
        }
        attributes.stars = strain.stars();
        Self { full: attributes, timed }
    }

    /// Lazer source: osu.Game/Screens/Play/HUD/PerformancePointsCounter.cs.
    /// CalculateTimed keeps beatmap order, including hold ends that run
    /// past the next note. Preserve List.BinarySearch's probe order.
    pub fn at(&self, end: f64) -> Option<Attributes> {
        let mut low = 0isize;
        let mut high = self.timed.len() as isize - 1;
        while low <= high {
            let middle = low + (high - low) / 2;
            let (time, attributes) = self.timed[middle as usize];
            if time == end {
                return Some(attributes);
            }
            if time < end {
                low = middle + 1;
            } else {
                high = middle - 1;
            }
        }
        self.timed.get(high.max(0) as usize).map(|entry| entry.1)
    }
}

/// Lazer source: osu.Game.Rulesets.Mania/Difficulty/ManiaPerformanceCalculator.cs.
/// The six hit counts are ordered Perfect, Great, Good, Ok, Meh, Miss.
pub fn performance(stars: f64, counts: [u32; 6], no_fail: bool, easy: bool) -> f64 {
    let hits = counts.into_iter().map(f64::from).sum::<f64>();
    let points = counts.into_iter().zip([320.0, 300.0, 200.0, 100.0, 50.0, 0.0])
        .map(|(count, weight)| f64::from(count) * weight).sum::<f64>();
    let accuracy = if hits == 0.0 { 0.0 } else { (points / (hits * 320.0)).clamp(0.0, 1.0) };
    let mut multiplier = 1.0;
    if no_fail {
        multiplier *= 0.75;
    }
    if easy {
        multiplier *= 0.5;
    }
    8.0 * (stars - 0.15).max(0.05).powf(2.2)
        * (5.0 * accuracy - 4.0).max(0.0)
        * (1.0 + 0.1 * (hits / 1500.0).min(1.0)) * multiplier
}

/// Lazer source: osu.Game.Rulesets.Mania/Difficulty/{Skills/Strain,Preprocessing/ManiaDifficultyHitObject}.cs
/// and osu.Game/Rulesets/Difficulty/Skills/{StrainDecaySkill,StrainSkill}.cs.
struct Strain {
    previous: Vec<Option<(f64, f64)>>,
    individual: Vec<f64>,
    highest: f64,
    overall: f64,
    current: f64,
    section_end: f64,
    peak: f64,
    peaks: Vec<f64>,
}

impl Strain {
    fn new(keys: usize) -> Self {
        Self {
            previous: vec![None; keys], individual: vec![0.0; keys],
            highest: 0.0, overall: 1.0, current: 0.0,
            section_end: 0.0, peak: 0.0, peaks: Vec::new(),
        }
    }

    fn process(&mut self, note: Note, last: Note, rate: f64) {
        let start = note.start / rate;
        let end = note.end / rate;
        let last_start = last.start / rate;
        let delta = (note.start - last.start) / rate;
        if self.previous.iter().all(Option::is_none) {
            self.section_end = (start / 400.0).ceil() * 400.0;
        }
        while start > self.section_end {
            if self.peak > 0.0 {
                let index = self.peaks.partition_point(|&peak| peak >= self.peak);
                self.peaks.insert(index, self.peak);
            }
            let gap = self.section_end - last_start;
            self.peak = decay(self.highest, gap, 0.125) + decay(self.overall, gap, 0.30);
            self.section_end += 400.0;
        }

        let (individual, overall) = evaluate(start, end, &self.previous);
        let column_time = self.previous[note.column].map_or(start, |(previous, _)| start - previous);
        let strain = &mut self.individual[note.column];
        *strain = decay(*strain, column_time, 0.125) + individual;
        self.highest = if delta <= 1.0 { self.highest.max(*strain) } else { *strain };
        self.overall = decay(self.overall, delta, 0.30) + overall;
        self.current += self.highest + self.overall - self.current;
        self.peak = self.peak.max(self.current);
        self.previous[note.column] = Some((start, end));
    }

    fn stars(&self) -> f64 {
        let at = self.peaks.partition_point(|&peak| peak >= self.peak);
        let (before, after) = self.peaks.split_at(at);
        let mut weight = 1.0;
        let mut difficulty = 0.0;
        let active_peak = (self.peak > 0.0).then_some(self.peak);
        for strain in before.iter().copied().chain(active_peak).chain(after.iter().copied()) {
            difficulty += strain * weight;
            weight *= 0.9;
        }
        difficulty * 0.018
    }
}

fn decay(value: f64, milliseconds: f64, base: f64) -> f64 {
    value * base.powf(milliseconds / 1000.0)
}

/// Lazer source: osu.Game.Rulesets.Mania/Difficulty/Evaluators/
/// {IndividualStrainEvaluator,OverallStrainEvaluator}.cs.
fn evaluate(start: f64, end: f64, previous: &[Option<(f64, f64)>]) -> (f64, f64) {
    let mut hold_factor = 1.0;
    let mut overlap = false;
    let mut closest_release = (end - start).abs();
    for &(previous_start, previous_end) in previous.iter().flatten() {
        let follows = start - 1.0 > previous_start;
        overlap |= previous_end - 1.0 > start && end - 1.0 > previous_end && follows;
        if previous_end - 1.0 > end && follows {
            hold_factor = 1.25;
        }
        closest_release = closest_release.min((end - previous_end).abs());
    }
    let addition = if overlap { 1.0 / (1.0 + (0.27 * (30.0 - closest_release)).exp()) } else { 0.0 };
    (2.0 * hold_factor, (1.0 + addition) * hold_factor)
}

/// Lazer source: osu.Game.Rulesets.Mania/MathUtils/LegacySortHelper.cs.
/// Equal-time objects can swap, preserving the order used by the old client.
fn legacy_sort(notes: &mut [Note], depth: usize) {
    if notes.len() < 2 {
        return;
    }
    if depth == 0 {
        heap_sort(notes);
        return;
    }

    let last = notes.len() - 1;
    let middle = last / 2;
    for (a, b) in [(0, middle), (0, last), (middle, last)] {
        if sort_time(notes[a]) > sort_time(notes[b]) {
            notes.swap(a, b);
        }
    }
    let pivot = sort_time(notes[middle]);
    let mut left = 0;
    let mut right = last as isize;
    loop {
        while sort_time(notes[left]) < pivot {
            left += 1;
        }
        while sort_time(notes[right as usize]) > pivot {
            right -= 1;
        }
        if left as isize > right {
            break;
        }
        notes.swap(left, right as usize);
        left += 1;
        right -= 1;
        if left as isize > right {
            break;
        }
    }
    let (prefix, tail) = notes.split_at_mut((right + 1) as usize);
    let suffix = &mut tail[left - prefix.len()..];
    legacy_sort(prefix, depth - 1);
    legacy_sort(suffix, depth - 1);
}

fn sort_time(note: Note) -> i32 {
    note.start.round_ties_even() as i32
}

/// Lazer source: osu.Game.Rulesets.Mania/MathUtils/LegacySortHelper.cs, heapsort.
fn heap_sort(notes: &mut [Note]) {
    fn down_heap(notes: &mut [Note], mut parent: usize) {
        let entry = notes[parent];
        while parent < notes.len() / 2 {
            let mut child = 2 * parent + 1;
            if child + 1 < notes.len() && sort_time(notes[child]) < sort_time(notes[child + 1]) {
                child += 1;
            }
            if sort_time(entry) >= sort_time(notes[child]) {
                break;
            }
            notes[parent] = notes[child];
            parent = child;
        }
        notes[parent] = entry;
    }

    for parent in (0..notes.len() / 2).rev() {
        down_heap(notes, parent);
    }
    for end in (1..notes.len()).rev() {
        notes.swap(0, end);
        down_heap(&mut notes[..end], 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: f64, end: f64, column: usize) -> Note {
        Note { start, end, column, combo: 1 }
    }

    #[test]
    fn equal_start_times_use_legacy_pivot_swaps() {
        let mut notes = [note(100.0, 100.0, 0), note(100.0, 100.0, 1), note(100.0, 100.0, 2)];
        legacy_sort(&mut notes, 32);
        // The outer pair swaps, then the middle entry swaps with itself.
        assert_eq!(notes.map(|note| note.column), [2, 1, 0]);
    }

    #[test]
    fn weighted_sections_include_the_current_peak_in_order() {
        let mut strain = Strain::new(4);
        strain.peaks = vec![4.0, 2.0];
        strain.peak = 3.0;
        let expected = (4.0 + 0.9 * 3.0 + 0.81 * 2.0) * 0.018;
        assert!((strain.stars() - expected).abs() < 1e-14);
    }

    #[test]
    fn timed_lookup_uses_the_same_probe_even_with_overlapping_ends() {
        let timed = [1000.0, 300.0, 300.0, 400.0, 600.0].into_iter().enumerate()
            .map(|(index, end)| (end, Attributes { stars: 0.0, max_combo: index + 1 }))
            .collect();
        let difficulty = Difficulty { full: Attributes::default(), timed };
        assert_eq!(difficulty.at(300.0).unwrap().max_combo, 3);
        assert_eq!(difficulty.at(500.0).unwrap().max_combo, 4);
        assert_eq!(difficulty.at(50.0).unwrap().max_combo, 1);
        assert_eq!(difficulty.at(1000.0).unwrap().max_combo, 5);
    }

    #[test]
    fn pp_uses_its_own_hit_weights_length_and_mod_penalties() {
        // With 1500 perfects, stars=1.15 makes the base 8, the accuracy
        // factor is 1 and the length factor is 1.1. NF and EZ stack.
        let perfects = [1500, 0, 0, 0, 0, 0];
        assert!((performance(1.15, perfects, true, true) - 8.0 * 1.1 * 0.75 * 0.5).abs() < 1e-13);
        let greats = [0, 1500, 0, 0, 0, 0];
        assert!((performance(1.15, greats, false, false) - 8.0 * 1.1 * (5.0 * 300.0 / 320.0 - 4.0)).abs() < 1e-13);
        assert_eq!(performance(5.0, [80, 0, 0, 0, 0, 20], false, false), 0.0);
    }
}
