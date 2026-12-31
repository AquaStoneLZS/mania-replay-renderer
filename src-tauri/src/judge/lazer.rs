//! osu.Game.Rulesets.Mania (2026.1117.0-lazer): note lock and independent
//! hold endpoints. The key stream, hold state and events are shared with
//! Processor; the timing and judgement rules here are lazer-only.

use super::{
    DEFAULT_JUDGEMENT, EventInner, GameplayEvent, HitFlag, HoldStateInternal, ManiaJudge,
    NoteCell, Processor, WindowMode, WindowSet,
};

impl ManiaJudge {
    // Scoring/ManiaHitWindows.cs, Mods/ManiaMod{Easy,HardRock}.cs and
    // osu.Game/Rulesets/Mods/Mod{DoubleTime,HalfTime}.cs (0.01 precision).
    pub(super) fn set_lazer_windows(&mut self, raw: [f64; 6]) {
        let speed = (f64::from(self.rate) * 100.0).round() / 100.0;
        let difficulty = match self.mode {
            WindowMode::NoMod => 1.0,
            WindowMode::Easy => 1.0 / 1.4,
            WindowMode::HardRock => 1.4,
        };
        self.windows = raw.map(|value| {
            let width = (value * (speed / difficulty)).floor() as f32 + 0.5;
            (-width, width)
        });
        // Objects/TailNote.cs and Objects/Drawables/DrawableHoldNoteTail.cs.
        self.note_early = self.windows[5].0;
        self.note_late = self.windows[4].1;
        self.release_early = self.note_early * 1.5;
        self.release_late = self.note_late * 1.5;
    }

    pub(super) fn lazer_release_grade(&self, tail: f32, column: usize, delta: f32, broken: bool) -> usize {
        let grade = self.tier_of(delta, true);
        if broken {
            return grade.max(4);
        }
        self.lazer_tails.get(&(tail as i32, column)).copied().unwrap_or(grade)
    }

    /// Renderer inference, not a lazer rule. LegacyScoreEncoder.cs
    /// (osu.Game/Scoring/Legacy) rounds frame times to whole milliseconds.
    /// Only a release whose ±0.5 ms interval straddles a 1.5x boundary
    /// can change grade. Never change the recorded time or key state.
    pub fn reconcile_lazer_tails(&mut self, events: &[GameplayEvent], target: [u32; 6]) -> usize {
        self.lazer_tails.clear();
        if self.set != WindowSet::Lazer {
            return 0;
        }
        let mut counts = [0u32; 6];
        let mut candidates: [Vec<_>; 5] = Default::default();
        for ev in events {
            let Some(grade) = self.judgement_of_event(ev) else { continue };
            counts[grade] += 1;
            let EventInner::Release {
                tail_time, release_delta, held: false, dropped: false, missed_head: false, ..
            } = ev.inner else { continue };
            let offset = (release_delta * self.rate).round();
            if ev.time != tail_time + offset {
                continue; // Forced or expired, not a release edge.
            }
            for (boundary, choices) in candidates.iter_mut().enumerate() {
                let limit = self.windows[boundary].1 * 1.5;
                if (offset.abs() - limit).abs() < 0.5 {
                    choices.push(((tail_time as i32, ev.column), grade));
                }
            }
        }

        // The cumulative difference at each boundary fixes both the number
        // and direction of crossings. Distribute them evenly in time so a
        // seek or a change in render FPS cannot change the estimated prefix.
        let mut changes = std::collections::HashMap::new();
        for (boundary, choices) in candidates.iter().enumerate() {
            let diff = i64::from(target[boundary]) - i64::from(counts[boundary]);
            if diff == 0 {
                continue;
            }
            let better = diff > 0;
            let from = boundary + usize::from(better);
            let to = boundary + usize::from(!better);
            let needed = diff.unsigned_abs() as usize;
            if needed > choices.len() || choices.iter().any(|&(_, grade)| grade != from) {
                return 0;
            }
            let mut balance = choices.len() / 2;
            for &(key, _) in choices {
                balance += needed;
                if balance >= choices.len() {
                    changes.insert(key, to);
                    balance -= choices.len();
                }
            }
            counts[from] -= needed as u32;
            counts[to] += needed as u32;
        }
        if counts == target {
            self.lazer_tails = changes;
        }
        self.lazer_tails.len()
    }
}

impl Processor {
    // Objects/Drawables/DrawableNote.cs and osu.Game/Rulesets/Scoring/HitWindows.cs:
    // CanBeHit includes the last Meh instant. Merge the two deadline streams
    // in time order, even on a single update to the end of the replay.
    pub(super) fn lazer_expire(&mut self, time: f32) {
        loop {
            let deadline = |row: usize, window: f32| self.rows_t.get(row)
                .map_or(f32::INFINITY, |t| t - self.first_note + window);
            let cap = deadline(self.expired_index, self.late_note_scaled);
            let tail = deadline(self.ln_expired_index, self.ln_expiry_scaled);
            if cap.min(tail) >= time {
                break;
            }
            if cap <= tail {
                for k in 0..self.notes.keys {
                    self.lazer_miss_cap(self.expired_index, k, cap);
                }
                self.expired_index += 1;
            } else {
                for k in 0..self.notes.keys {
                    self.lazer_miss_tail(self.ln_expired_index, k, tail);
                }
                self.ln_expired_index += 1;
            }
            // Expiry is strict. The deadline itself is still hittable.
            self.record_gate(cap.min(tail).next_up());
        }
    }

    fn lazer_miss_tail(&mut self, row: usize, k: usize, time: f32) {
        if self.rows[row].status[k] == HitFlag::ReleaseRequired {
            if let Some(head) = self.head_of(k, row) {
                self.settle_tail_expired(time, k, head, row);
            }
        }
    }

    fn lazer_miss_cap(&mut self, row: usize, k: usize, time: f32) {
        if matches!(self.rows[row].status[k], HitFlag::HitRequired | HitFlag::HitHoldRequired) {
            self.lazer_cap(row, k, time, false);
        }
    }

    // Objects/Drawables/Drawable{Note,HoldNote,HoldNoteHead}.cs. A press
    // within the early Miss band starts a hold even though it misses its head.
    fn lazer_cap(&mut self, row: usize, k: usize, time: f32, pressed: bool) {
        let note_time = self.rows_t[row] - self.first_note;
        let delta = (time - note_time) / self.rate;
        let missed = !pressed || self.judge.ms_to_judgement(delta) == DEFAULT_JUDGEMENT;
        let hold = self.rows[row].status[k] == HitFlag::HitHoldRequired;
        self.rows[row].status[k] = HitFlag::HitAccepted;
        self.rows[row].deltas[k] = delta;
        if missed {
            self.missed.insert((row, k));
        } else {
            self.last_hit[k] = Some(time);
        }
        let inner = if hold {
            let tail = self.tail_of(k, row);
            if tail.is_some() {
                let rt = self.open_hold(k, row);
                rt.state = if !pressed {
                    HoldStateInternal::MissedHeadDropped
                } else if missed {
                    HoldStateInternal::MissedHeadRegrabbed
                } else {
                    HoldStateInternal::Holding
                };
                if pressed {
                    rt.press = Some(time);
                    self.hold_start[k] = Some(time);
                }
            }
            EventInner::Hold {
                delta, missed, head_time: note_time, dropped_before: false,
                tail_time: tail.map_or(note_time, |t| self.rows_t[t] - self.first_note),
            }
        } else {
            EventInner::Hit { delta, missed, note_time }
        };
        self.events.push(GameplayEvent { time, column: k, object_row: Some(row), inner });
    }

    // UI/OrderedHitPolicy.cs and Objects/Drawables/DrawableHoldNote.cs:
    // the next object's start locks out earlier ones. Regrabbing a judged
    // head does not consume the press; a successful hit forces older misses.
    pub(super) fn lazer_press(&mut self, time: f32, k: usize) {
        let now = self.first_note + time;
        let future = self.rows_t.partition_point(|&t| t <= now);
        let first = self.holds[k].first().map_or(self.expired_index, |h| h.head.min(self.expired_index));
        let start = (first..future).rev().find(|&i| {
            matches!(self.notes.rows[i].cells[k], NoteCell::Normal | NoteCell::HoldHead)
        }).unwrap_or(future);
        let mut regrabbed = false;
        for row in start..self.rows.len() {
            let delta = now - self.rows_t[row];
            if delta < self.early_note_scaled {
                break;
            }
            match self.rows[row].status[k] {
                HitFlag::HitRequired | HitFlag::HitHoldRequired => {
                    self.lazer_cap(row, k, time, true);
                    if !self.missed.contains(&(row, k)) {
                        for earlier in self.ln_expired_index..row {
                            if self.tail_of(k, earlier).is_none_or(|end| end < row) {
                                self.lazer_miss_cap(earlier, k, time);
                            }
                            self.lazer_miss_tail(earlier, k, time);
                        }
                    }
                    return;
                }
                HitFlag::HitAccepted => {
                    let Some(tail) = self.tail_of(k, row) else { continue };
                    if now > self.rows_t[tail] + self.late_note_scaled
                        || self.rows[tail].status[k] != HitFlag::ReleaseRequired {
                        continue;
                    }
                    let rt = self.open_hold(k, row);
                    rt.state = if rt.state.missed_head() {
                        HoldStateInternal::MissedHeadRegrabbed
                    } else {
                        HoldStateInternal::Regrabbed
                    };
                    rt.press = Some(time);
                    self.hold_start[k] = Some(time);
                    self.events.push(GameplayEvent { time, column: k, object_row: Some(row), inner: EventInner::RegrabHold });
                    regrabbed = true;
                }
                _ => {}
            }
        }
        if !regrabbed && time > 0.0 {
            self.events.push(GameplayEvent { time, column: k, object_row: None, inner: EventInner::GhostTap });
        }
    }
}
