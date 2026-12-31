//! Stable V1. A recorded frame polls all live objects in chart order.
//! Only one press can be consumed in each column per frame. Hold ticks
//! belong to individual objects and never depend on the render FPS.

use super::{
    EventInner, GameplayEvent, HitFlag, HoldStateInternal, ManiaJudge, NoteCell, NoteData,
    Processor,
};

const TICK_MS: i64 = 100;

struct Object {
    row: usize,
    column: usize,
    start: i64,
    end: i64,
    tail: Option<usize>,
    next_tick: Option<i64>,
    dimmed: bool,
}

pub(super) struct Engine {
    frames: Vec<(i64, u16)>,
    recorded_len: usize,
    pos: usize,
    mask: u16,
    row: usize,
    active: Vec<Object>,
    auto_clock: Option<i64>,
    gate: i64,
    w100: i64,
    w50: i64,
}

impl Engine {
    pub(super) fn new(
        judge: &ManiaJudge,
        notes: &NoteData,
        keys: &[(i64, u16)],
        recorded: &[(i64, u16)],
    ) -> Self {
        let w100 = judge.ln_int[3] as i64;
        let w50 = judge.ln_int[4] as i64;
        // Never sort recorded key states. A negative delta can otherwise
        // introduce an extra release and a spurious regrab.
        let recorded_end = recorded.last().map(|f| f.0);
        let mut frames = recorded.to_vec();
        // Auto and key-only callers have no polls. Supply the window
        // boundaries there and after a recording stops before the last note.
        let mut deadlines = Vec::new();
        for row in &notes.rows {
            let t = row.time as i64;
            if recorded_end.is_some_and(|end| t + w50 <= end) {
                continue;
            }
            deadlines.push(t + w100);
            if row.cells.contains(&NoteCell::HoldHead) || row.cells.contains(&NoteCell::HoldTail) {
                deadlines.extend([t - w50, t + w50, t + w50 + 1]);
            }
        }
        deadlines.sort_unstable();
        deadlines.dedup();
        let mut input = keys.iter().peekable();
        let mut mask = recorded.last().map_or(0, |f| f.1);
        for t in deadlines {
            if let Some(end) = recorded_end {
                if t <= end {
                    continue;
                }
            } else {
                while input.peek().is_some_and(|f| f.0 <= t) {
                    let &frame = input.next().unwrap();
                    mask = frame.1;
                    frames.push(frame);
                }
            }
            if frames.last().is_none_or(|f| f.0 != t) {
                frames.push((t, mask));
            }
        }
        if recorded_end.is_none() {
            frames.extend(input.copied());
        }
        Self {
            frames,
            recorded_len: recorded.len(),
            pos: 0,
            mask: 0,
            row: 0,
            active: Vec::new(),
            auto_clock: recorded_end.is_none().then_some(i64::MIN),
            gate: -judge.note_early as i64,
            w100,
            w50,
        }
    }

    pub(super) fn update(&mut self, p: &mut Processor, chart_time: f32) {
        while let Some(&(t, mask)) = self.frames.get(self.pos) {
            // Without a recording, interpolate ticks on their ideal grid.
            // A simultaneous real release always wins over an inferred tick.
            let tick = if let Some(last) = self.auto_clock {
                self.active
                    .iter()
                    .filter_map(|o| {
                        let due = o.next_tick?.max(o.start).max(last + 1);
                        (due <= o.end && due < t).then_some(due)
                    })
                    .min()
            } else {
                None
            };
            let now = tick.unwrap_or(t);
            let time = (now - p.first_note as i64) as f32;
            if time > chart_time {
                break;
            }
            if let Some(last) = &mut self.auto_clock {
                *last = now;
            }
            if tick.is_some() {
                self.poll(p, now, time, self.mask);
            } else {
                self.pos += 1;
                self.poll(p, now, time, mask);
            }
            p.record_gate(time);
        }
    }

    fn read_input(&mut self, p: &mut Processor, time: f32, down: u16) -> u16 {
        let press = down & !self.mask;
        for k in 0..p.notes.keys {
            p.pressed[k] = down & (1 << k) != 0;
            if self.mask & !down & (1 << k) != 0 {
                p.key_release[k] = Some(time);
            }
        }
        self.mask = down;
        press
    }

    fn activate(&mut self, p: &Processor, now: i64) {
        while let Some(r) = p.notes.rows.get(self.row) {
            let start = r.time as i64;
            if start > now + self.gate {
                break;
            }
            let first = self.active.len();
            for (column, cell) in r.cells.iter().enumerate() {
                if !matches!(cell, NoteCell::Normal | NoteCell::HoldHead) {
                    continue;
                }
                let tail = usize::try_from(p.notes.tail_row[self.row][column]).ok();
                let end = tail.map_or(start, |i| p.rows_t[i] as i64);
                self.active.push(Object {
                    row: self.row,
                    column,
                    start,
                    end,
                    tail,
                    next_tick: None,
                    dimmed: false,
                });
            }
            self.active[first..].sort_by_key(|o| p.notes.object_id(o.row, o.column));
            self.row += 1;
        }
    }

    fn poll(&mut self, p: &mut Processor, now: i64, time: f32, down: u16) {
        let mut press = self.read_input(p, time, down);
        self.activate(p, now);
        // If a drop latched between records, its combo break precedes
        // every hit of this frame. The next real press can still regrab it.
        for o in &mut self.active {
            if o.tail.is_some() && !o.dimmed && o.next_tick.is_none()
                && down & (1 << o.column) == 0
                && now > o.start + self.w50 && now < o.end + self.w100
                && p.hold(o.column, o.row).is_some_and(|rt| rt.release.is_some())
                && super::dropped_hold_dimmed(
                    &self.frames[..self.recorded_len], self.pos, o.start + self.w50, o.end - self.w50,
                )
            {
                o.dimmed = true;
                p.events.push(GameplayEvent {
                    time,
                    column: o.column,
                    object_row: Some(o.row),
                    inner: EventInner::ComboBreak,
                });
            }
        }
        let mut consumed = 0u16;
        self.active.retain_mut(|o| {
            if now < o.start - self.gate {
                return true;
            }
            let k = o.column;
            let bit = 1 << k;
            let accepted = p.rows[o.row].status[k] == HitFlag::HitAccepted;
            let done = o.tail.map_or(accepted, |t| {
                p.rows[t].status[k] == HitFlag::ReleaseAccepted
            });
            if done {
                // A completed future object still locks its column.
                if now < o.start {
                    press &= !bit;
                    consumed |= bit;
                    return true;
                }
                return false;
            }
            if consumed & bit != 0 {
                return true;
            }
            let expired = now >= o.end + self.w100;
            let edge = press & bit != 0;
            let Some(tail) = o.tail else {
                if !expired && !edge {
                    return true;
                }
                if !expired {
                    press &= !bit;
                    consumed |= bit;
                }
                o.tap(p, time, expired);
                return now < o.start;
            };
            let holding = o.next_tick.is_some();
            if expired {
                // Input locks at the 100 window. A held tail is graded
                // on the first poll reaching the wider 50 window.
                if holding && now < o.end + self.w50 {
                    return true;
                }
                if !accepted {
                    o.miss_head(p, time);
                }
                p.settle_tail_expired(time, k, o.row, tail);
            } else if edge && !holding {
                press &= !bit;
                consumed |= bit;
                o.press(p, time, now, accepted);
            } else if down & bit != 0 {
                if let Some(due) = o.next_tick {
                    consumed |= bit;
                    if now >= due && now >= o.start && now <= o.end {
                        p.events.push(GameplayEvent {
                            time,
                            column: k,
                            object_row: Some(o.row),
                            inner: EventInner::HoldTick,
                        });
                        o.next_tick = Some(due + TICK_MS);
                    }
                }
            } else if holding {
                o.next_tick = None;
                p.release_or_drop(time, k, o.row, now as f32);
                o.dimmed = now > o.start + self.w50;
            } else if !o.dimmed && (accepted || now >= o.start + self.w50) {
                if !accepted {
                    o.miss_head(p, time);
                }
                if now >= o.end - self.w50 {
                    p.settle_tail_expired(time, k, o.row, tail);
                } else if accepted {
                    p.events.push(GameplayEvent {
                        time,
                        column: k,
                        object_row: Some(o.row),
                        inner: EventInner::ComboBreak,
                    });
                }
                o.dimmed = !accepted || now > o.start + self.w50;
            }
            now < o.start || p.rows[tail].status[k] != HitFlag::ReleaseAccepted
        });
        if time > 0.0 {
            for column in 0..p.notes.keys {
                if press & (1 << column) != 0 {
                    p.events.push(GameplayEvent {
                        time,
                        column,
                        object_row: None,
                        inner: EventInner::GhostTap,
                    });
                }
            }
        }
    }
}

impl Object {
    fn tap(&self, p: &mut Processor, time: f32, missed: bool) {
        let k = self.column;
        let note_time = self.start as f32 - p.first_note;
        let delta = if missed {
            p.missed.insert((self.row, k));
            p.late_note_scaled
        } else {
            p.last_hit[k] = Some(time);
            (time - note_time) / p.rate
        };
        p.rows[self.row].status[k] = HitFlag::HitAccepted;
        p.rows[self.row].deltas[k] = delta;
        p.events.push(GameplayEvent {
            time,
            column: k,
            object_row: Some(self.row),
            inner: EventInner::Hit {
                delta,
                missed,
                note_time,
            },
        });
    }

    fn press(&mut self, p: &mut Processor, time: f32, now: i64, regrab: bool) {
        let k = self.column;
        self.next_tick = Some(now + TICK_MS);
        p.hold_start[k] = Some(time);
        let rt = p.open_hold(k, self.row);
        rt.press = Some(time);
        let inner = if regrab {
            rt.state = if rt.state.missed_head() {
                HoldStateInternal::MissedHeadRegrabbed
            } else {
                HoldStateInternal::Regrabbed
            };
            EventInner::RegrabHold
        } else {
            rt.state = HoldStateInternal::Holding;
            p.last_hit[k] = Some(time);
            let head_time = self.start as f32 - p.first_note;
            let delta = (time - head_time) / p.rate;
            p.rows[self.row].status[k] = HitFlag::HitAccepted;
            p.rows[self.row].deltas[k] = delta;
            EventInner::Hold {
                delta,
                missed: false,
                head_time,
                tail_time: self.end as f32 - p.first_note,
                dropped_before: false,
            }
        };
        p.events.push(GameplayEvent {
            time,
            column: k,
            object_row: Some(self.row),
            inner,
        });
    }

    fn miss_head(&self, p: &mut Processor, time: f32) {
        let k = self.column;
        p.rows[self.row].status[k] = HitFlag::HitAccepted;
        p.missed.insert((self.row, k));
        p.open_hold(k, self.row).state = HoldStateInternal::MissedHeadDropped;
        p.events.push(GameplayEvent {
            time,
            column: k,
            object_row: Some(self.row),
            inner: EventInner::Hold {
                delta: p.late_note_scaled,
                missed: true,
                head_time: self.start as f32 - p.first_note,
                tail_time: self.end as f32 - p.first_note,
                dropped_before: true,
            },
        });
    }
}
