//! The played column order of a replay: which column each chart column was
//! played in (Mirror and Random move the chart's notes, never the keys the
//! replay recorded).

/// .NET's seeded `System.Random`, the generator both games shuffle with.
/// Port of dotnet/runtime `CompatPrng` (MIT),
/// `src/libraries/System.Private.CoreLib/src/System/Random.Net5CompatImpl.cs`.
struct DotNetRandom {
    seeds: [i32; 56],
    next: usize,
    next_p: usize,
}

impl DotNetRandom {
    fn new(seed: i32) -> Self {
        let mut seeds = [0i32; 56];
        let mut mj = 161_803_398 - seed.checked_abs().unwrap_or(i32::MAX);
        seeds[55] = mj;
        let mut mk = 1i32;
        let mut ii = 0;
        for _ in 1..55 {
            ii = (ii + 21) % 55;
            seeds[ii] = mk;
            mk = mj.wrapping_sub(mk);
            if mk < 0 {
                mk = mk.wrapping_add(i32::MAX);
            }
            mj = seeds[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                seeds[i] = seeds[i].wrapping_sub(seeds[1 + (i + 30) % 55]);
                if seeds[i] < 0 {
                    seeds[i] = seeds[i].wrapping_add(i32::MAX);
                }
            }
        }
        Self { seeds, next: 0, next_p: 21 }
    }

    /// `Next()`: 0..i32::MAX.
    fn next(&mut self) -> i32 {
        let step = |i: usize| if i + 1 >= 56 { 1 } else { i + 1 };
        self.next = step(self.next);
        self.next_p = step(self.next_p);
        let mut sample = self.seeds[self.next].wrapping_sub(self.seeds[self.next_p]);
        if sample == i32::MAX {
            sample -= 1;
        }
        if sample < 0 {
            sample = sample.wrapping_add(i32::MAX);
        }
        self.seeds[self.next] = sample;
        sample
    }

    /// `Next(max)`: 0..max.
    fn below(&mut self, max: usize) -> usize {
        (f64::from(self.next()) * (1.0 / f64::from(i32::MAX)) * max as f64) as usize
    }
}

/// stable's Random: every column in turn draws a target until it gets one
/// that is still free. `order[chart column]` = the column played. Found by
/// reconciling real 4K replays: the order read from their presses, and their
/// recorded judgement counts. Other key counts have had no replay to check.
pub(crate) fn stable_random(seed: i32, keys: usize) -> Vec<usize> {
    let mut random = DotNetRandom::new(seed);
    let mut order = Vec::with_capacity(keys);
    while order.len() < keys {
        let column = random.below(keys);
        if !order.contains(&column) {
            order.push(column);
        }
    }
    order
}

/// lazer's Random: the columns sorted by one random number each. Lazer
/// source: `osu.Game.Rulesets.Mania/Mods/ManiaModRandom.cs`.
pub(crate) fn lazer_random(seed: i32, keys: usize) -> Vec<usize> {
    let mut random = DotNetRandom::new(seed);
    let mut order: Vec<(i32, usize)> = (0..keys).map(|column| (random.next(), column)).collect();
    order.sort_by_key(|&(number, _)| number); // `OrderBy` is stable
    order.into_iter().map(|(_, column)| column).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_numbers_match_dotnet() {
        // `new Random(0)` and `new Random(42)`: the first `Next()` values.
        let first = |seed| {
            let mut random = DotNetRandom::new(seed);
            [random.next(), random.next(), random.next()]
        };
        assert_eq!(first(0), [1559595546, 1755192844, 1649316166]);
        assert_eq!(first(42), [1434747710, 302596119, 269548474]);
        assert_eq!(first(-42), first(42));
        assert_eq!(first(i32::MIN), first(i32::MAX));
    }

    /// (seed, order) of real stable 4K replays, the order read from which
    /// column's presses land on which column's notes.
    #[test]
    fn stable_orders_match_real_replays() {
        for (seed, order) in [
            (2799575, [2, 0, 1, 3]), (8163600, [0, 1, 2, 3]), (8332099, [0, 3, 2, 1]), (8009076, [3, 2, 0, 1]),
            (1688483, [3, 0, 1, 2]), (1888648, [1, 0, 3, 2]), (869051, [3, 2, 1, 0]), (8909382, [1, 3, 0, 2]),
            (2033039, [3, 1, 2, 0]), (932510, [2, 0, 1, 3]), (8264419, [1, 0, 2, 3]), (1860022, [1, 3, 0, 2]),
            (2242893, [3, 1, 0, 2]), (3336915, [2, 3, 1, 0]), (7784841, [2, 0, 3, 1]),
        ] {
            assert_eq!(stable_random(seed, 4), order, "seed {seed}");
        }
    }

    #[test]
    fn lazer_orders_sort_by_the_random_numbers() {
        // Seed 7 draws 822959691, 1871007331, 1419354884, 112231158.
        assert_eq!(lazer_random(7, 4), [3, 0, 2, 1]);
        // Seed 12345 draws 143337951, 150666398, 1663795458, 1097663221,
        // 1712597933, 1776631026, 356393799.
        assert_eq!(lazer_random(12345, 7), [0, 1, 6, 3, 2, 4, 5]);
    }

    #[test]
    fn every_key_count_gets_a_permutation() {
        for keys in 1..=crate::judge::MAX_KEYS {
            for seed in [i32::MIN, -7, 0, 1, 3_523_118, i32::MAX] {
                for order in [stable_random(seed, keys), lazer_random(seed, keys)] {
                    let mut sorted = order.clone();
                    sorted.sort_unstable();
                    assert_eq!(sorted, (0..keys).collect::<Vec<_>>());
                }
            }
        }
    }
}
