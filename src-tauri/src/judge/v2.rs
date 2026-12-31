//! stable osu!mania ScoreV2 判定的逐帧引擎（stable 实机录像反推）。
//!
//! stable 的 V2 判定是**逐帧轮询**：每帧对活动窗内的 note 依序跑「到期闸
//! → 按下/按住/松开」三支，LN 的掉落、置灰、尾判都取决于"哪一帧、键是
//! 什么状态"。
//! Native stable replays supply recorded polls in file order. Only the
//! key-only fallback and the unrecorded suffix need synthetic deadlines.
//!
//! V2-specific rules:
//! - 每列只能按 `pick`（V2 预选：最近一颗已开始未判 vs 最早一颗未来 note，
//!   按 `lim` 公式取舍），不锁列；
//! - 未按的 LN 头在 `头 + 100 窗` 自动判 miss 并**计数**；头判过后的按下
//!   （晚按/重抓）不再给头档；
//! - 键松开的每一帧对"未按住且未置灰"的 LN 跑一次判定：`头 + 50 窗` 前且
//!   从未按过 → 无事；`尾 − 50 窗` 前 → 掉落（置掉落标志）；否则判尾；
//! - 尾判 = `|松键 − 尾| ÷ 1.5` 档梯，掉落史或头未判时优于 50 封顶 50；
//!   到期 = `尾 + 1.5 × 100 窗`，按住到期用**最后一次松键时刻**判（从未
//!   松过 = miss）；
//! - 提前按键 miss 闸不随 mod 缩放（父模块 `set_rate`）。
//!
//! See docs/dev/pitfalls/23-v2-judgement-is-per-frame.md.

use super::{
    EventInner, GameplayEvent, HitFlag, HoldStateInternal, ManiaJudge, NoteCell, NoteData,
    Processor, DEFAULT_JUDGEMENT, MAX_KEYS,
};

/// note 的判定字段（stable note 字段的镜像）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grade {
    /// 0：未判 / 零贡献（stable 的判定值 0）。
    None,
    Miss,
    /// 档位下标 0..=4（300g/300/200/100/50）。
    Tier(usize),
}

impl Grade {
    fn from_tier(t: usize) -> Grade {
        if t == DEFAULT_JUDGEMENT {
            Grade::Miss
        } else {
            Grade::Tier(t)
        }
    }
}

#[derive(Debug, Clone)]
struct Obj {
    start: i64,
    end: i64,
    col: usize,
    ln: bool,
    /// tap / LN 头所在行；LN 尾行（tap = 头行）。
    head_row: usize,
    tail_row: usize,
    judged: bool,
    held: bool,
    /// 最后一次按下 / 松键的谱面时刻（stable 以 0 表示"从未"）。
    press: i64,
    release: i64,
    grade: Grade,
    head_judged: bool,
    drop_flag: bool,
    dimmed: bool,
    /// 头是被到期闸自动判 miss 的（渲染态：头不再回来）。
    head_auto_missed: bool,
}

impl Obj {
    fn new(start: i64, end: i64, col: usize, ln: bool, head_row: usize, tail_row: usize) -> Self {
        Self {
            start,
            end,
            col,
            ln,
            head_row,
            tail_row,
            judged: false,
            held: false,
            press: 0,
            release: 0,
            grade: Grade::None,
            head_judged: false,
            drop_flag: false,
            dimmed: false,
            head_auto_missed: false,
        }
    }
}

pub(super) struct Engine {
    objs: Vec<Obj>,
    /// (谱面时刻, 本帧回放按键掩码；None = 阈值帧，沿用上一帧掩码)。
    frames: Vec<(i64, Option<u16>)>,
    recorded_len: usize,
    pos: usize,
    mask: u16,
    pending: usize,
    /// 整数窗（谱面轴）：300g/300/200/100/50 与提前按键闸。
    w: [i64; 5],
    gate: i64,
    keys: usize,
}

const W100: usize = 3;
const W50: usize = 4;

impl Engine {
    pub(super) fn new(
        judge: &ManiaJudge,
        notes: &NoteData,
        key_events: &[(i64, u16)],
        polls: &[(i64, u16)],
    ) -> Engine {
        let w = judge.ln_int.map(|v| v as i64);
        let gate = (-judge.note_early) as i64;
        let mut objs = Vec::new();
        for (ri, row) in notes.rows.iter().enumerate() {
            for (k, cell) in row.cells.iter().enumerate() {
                let start = row.time as i64;
                let tail = notes.tail_row[ri][k];
                let (ln, tail_row) = match cell {
                    NoteCell::HoldHead if tail >= 0 => (true, tail as usize),
                    // 孤儿头（配对残缺）按 tap 处理。
                    NoteCell::HoldHead | NoteCell::Normal => (false, ri),
                    _ => continue,
                };
                let end = if ln { notes.rows[tail_row].time as i64 } else { start };
                objs.push(Obj::new(start, end, k, ln, ri, tail_row));
            }
        }
        objs.sort_by_key(|o| (o.head_row, notes.object_id(o.head_row, o.col)));

        // Keep repeated masks, same-ms transitions and negative deltas.
        // Interpolating a threshold between polls can break combo too soon.
        let end = polls.last().map(|f| f.0);
        let input = if polls.is_empty() { key_events } else { polls };
        let mut frames: Vec<_> = input.iter().map(|&(t, m)| (t, Some(m))).collect();
        let e150 = (1.5 * w[W100] as f32).ceil() as i64;
        let mut crit = Vec::new();
        for o in &objs {
            if end.is_some_and(|t| o.end + e150.max(w[W50] + 1) <= t) {
                continue;
            }
            for d in [-gate, -w[W50], -w[W50] + 1, 0, 1, w[W100], w[W50], w[W50] + 1] {
                crit.push(o.start + d);
            }
            if o.ln {
                for d in [-w[W50], w[W50], w[W50] + 1, e150] {
                    crit.push(o.end + d);
                }
            }
        }
        crit.sort_unstable();
        crit.dedup();
        if let Some(end) = end {
            frames.extend(crit.into_iter().filter(|&t| t > end).map(|t| (t, None)));
        } else {
            let mut times: Vec<_> = key_events.iter().map(|&(t, _)| t).collect();
            times.sort_unstable();
            frames.extend(crit.into_iter().filter(|t| times.binary_search(t).is_err()).map(|t| (t, None)));
            frames.sort_by_key(|&(t, _)| t);
        }
        Engine {
            objs,
            frames,
            recorded_len: polls.len(),
            pos: 0,
            mask: 0,
            pending: 0,
            w,
            gate,
            keys: notes.keys,
        }
    }

    pub(super) fn reset(&mut self) {
        self.pos = 0;
        self.pending = 0;
        self.mask = 0;
        for o in &mut self.objs {
            *o = Obj::new(o.start, o.end, o.col, o.ln, o.head_row, o.tail_row);
        }
    }

    /// 处理谱面相对时刻 ≤ `chart_time` 的所有帧（增量；与逐帧调用等价）。
    pub(super) fn update(&mut self, p: &mut Processor, chart_time: f32) {
        let first = p.first_note as i64;
        while self.pos < self.frames.len() {
            let (t, m) = self.frames[self.pos];
            if (t - first) as f32 > chart_time {
                break;
            }
            self.pos += 1;
            let was = self.mask;
            if let Some(m) = m {
                self.mask = m;
            }
            self.frame(p, t, self.mask, was);
            p.record_gate(Self::rel(p, t));
        }
    }

    fn rel(p: &Processor, now: i64) -> f32 {
        (now - p.first_note as i64) as f32
    }

    fn frame(&mut self, p: &mut Processor, now: i64, down: u16, was: u16) {
        let now_rel = Self::rel(p, now);
        for k in 0..self.keys {
            let (d, w) = ((down >> k) & 1 == 1, (was >> k) & 1 == 1);
            if w && !d {
                p.key_release[k] = Some(now_rel);
            }
            p.pressed[k] = d;
        }

        // A gap in the recording may span an entire note. Keep it until
        // the next real poll settles it, even after a long pause.
        let n = self.objs.len();
        while self.pending < n && self.objs[self.pending].judged {
            self.pending += 1;
        }
        let lo = self.pending;
        if lo >= n {
            return;
        }
        let mut hi = lo;
        while hi < n - 1 && self.objs[hi].start <= now + 300 {
            hi += 1;
        }

        // V2 每列预选：倒序扫，取最早的未来 note；遇到已开始的未判 note
        // 按 lim 决定是否改选它；遇到已判 note 停止。
        let mut pick = [None; MAX_KEYS];
        // Only a new press reads pick. Expiry and hold logic still run on every frame.
        if down & !was != 0 {
            let mut stop = [false; MAX_KEYS];
            for i in (lo..=hi).rev() {
                let o = &self.objs[i];
                let c = o.col;
                if stop[c] {
                    continue;
                }
                if o.judged {
                    stop[c] = true;
                } else if pick[c].is_none() || now < o.start {
                    pick[c] = Some(i);
                } else {
                    let chosen = self.objs[pick[c].unwrap_or(i)].start;
                    let w50 = self.w[W50];
                    let lim = (o.start + w50).min(chosen - 1) + (chosen - o.start - w50 - w50).max(0);
                    if now <= lim {
                        pick[c] = Some(i);
                    }
                    stop[c] = true;
                }
            }
        }

        // An earlier drop must break combo before this frame's hits.
        let w50 = self.w[W50];
        for o in &mut self.objs[lo..=hi] {
            if o.drop_flag && !o.judged && !o.dimmed && !o.held
                && down & (1 << o.col) == 0
                && now > o.start + w50 && 2 * (now - o.end) < 3 * self.w[W100]
                && super::dropped_hold_dimmed(
                    &self.frames[..self.recorded_len], self.pos, o.start + w50, o.end - w50,
                )
            {
                o.dimmed = true;
                p.events.push(GameplayEvent {
                    time: now_rel,
                    column: o.col,
                    object_row: Some(o.head_row),
                    inner: EventInner::ComboBreak,
                });
            }
        }
        let mut consumed = [false; MAX_KEYS];
        for i in lo..=hi {
            let c = self.objs[i].col;
            if self.objs[i].judged {
                continue;
            }
            if consumed[c] || now < self.objs[i].start - self.gate || self.expiry(p, i, now) {
                continue;
            }
            let (d, w) = ((down >> c) & 1 == 1, (was >> c) & 1 == 1);
            if d && !w {
                if pick[c] != Some(i) {
                    continue;
                }
                if !self.objs[i].ln {
                    let o = &mut self.objs[i];
                    o.held = true;
                    o.press = now;
                    consumed[c] = true;
                    self.judge_tap(p, i, now);
                } else if !self.objs[i].held {
                    let o = &mut self.objs[i];
                    o.press = now;
                    o.held = true;
                    consumed[c] = true;
                    self.head(p, i, now, true);
                }
            } else if d && w {
                if self.objs[i].ln && self.objs[i].held {
                    consumed[c] = true;
                }
            } else if self.objs[i].ln {
                if self.objs[i].held {
                    let o = &mut self.objs[i];
                    o.held = false;
                    o.release = now;
                    self.judge_ln(p, i, now, true);
                } else if !self.objs[i].dimmed {
                    self.judge_ln(p, i, now, false);
                }
            }
        }

        // 无 note 可吃的按下 = 空按（渲染/统计无判定）。
        if now_rel > 0.0 {
            for k in 0..self.keys {
                if (down >> k) & 1 == 1 && (was >> k) & 1 == 0 && !consumed[k] {
                    p.events.push(GameplayEvent {
                        time: now_rel,
                        column: k,
                        object_row: None,
                        inner: EventInner::GhostTap,
                    });
                }
            }
        }
    }

    /// 到期闸：LN 头在 `头 + 100 窗` 自动判；tap 在 `+100 窗`、LN 在
    /// `尾 + 1.5×100 窗` 到期判定。返回 true = 本帧到期（跳过该 note）。
    fn expiry(&mut self, p: &mut Processor, i: usize, now: i64) -> bool {
        let w100 = self.w[W100];
        let mut num = w100 as f32;
        if self.objs[i].ln {
            num *= 1.5;
            if now >= self.objs[i].start + w100 && !self.objs[i].head_judged {
                self.head(p, i, now, false);
            }
        }
        let o = &self.objs[i];
        if now as f32 >= o.end as f32 + num && !o.judged {
            if o.ln {
                self.judge_ln(p, i, now, false);
            } else {
                self.judge_tap(p, i, now);
            }
            return true;
        }
        false
    }

    /// LN 头判（按下或到期闸自动判）。首次判头且无掉落史才计数。
    fn head(&mut self, p: &mut Processor, i: usize, now: i64, via_press: bool) {
        let now_rel = Self::rel(p, now);
        let rate = p.rate;
        let o = &mut self.objs[i];
        let (row, c) = (o.head_row, o.col);
        let counted = !o.drop_flag && !o.head_judged;
        if counted {
            o.grade = if o.held {
                Grade::from_tier(p.judge.stable_v2_tier((o.press - o.start).abs() as f32))
            } else {
                Grade::Miss
            };
        } else {
            o.grade = Grade::None;
        }
        o.head_judged = true;
        let auto_missed = counted && !via_press;
        if auto_missed {
            o.head_auto_missed = true;
        }
        let head_missed = o.head_auto_missed;
        let (start, end, press) = (o.start, o.end, o.press);

        if via_press {
            p.hold_start[c] = Some(now_rel);
            let state = if counted {
                HoldStateInternal::Holding
            } else if head_missed {
                HoldStateInternal::MissedHeadRegrabbed
            } else {
                HoldStateInternal::Regrabbed
            };
            let rt = p.open_hold(c, row);
            rt.state = state;
            rt.press = Some(now_rel);
            if counted {
                rt.release = None;
            }
        }
        if counted {
            p.rows[row].status[c] = HitFlag::HitAccepted;
            let delta = if via_press {
                (press - start) as f32 / rate
            } else {
                p.rows[row].deltas[c]
            };
            if via_press {
                p.rows[row].deltas[c] = delta;
                p.last_hit[c] = Some(now_rel);
            } else {
                p.missed.insert((row, c));
                let rt = p.open_hold(c, row);
                rt.state = HoldStateInternal::MissedHeadDropped;
                rt.press = None;
                rt.release = None;
            }
            let first = p.first_note as i64;
            p.events.push(GameplayEvent {
                time: now_rel,
                column: c,
                object_row: Some(row),
                inner: EventInner::Hold {
                    delta,
                    missed: !via_press,
                    head_time: (start - first) as f32,
                    tail_time: if via_press { (end - first) as f32 } else { 0.0 },
                    dropped_before: false,
                },
            });
        } else if via_press {
            p.events.push(GameplayEvent {
                time: now_rel,
                column: c,
                object_row: Some(row),
                inner: EventInner::RegrabHold,
            });
        }
    }

    /// tap 判定（按下当场 / 到期闸）。
    fn judge_tap(&mut self, p: &mut Processor, i: usize, now: i64) {
        let now_rel = Self::rel(p, now);
        let o = &mut self.objs[i];
        if o.judged {
            return;
        }
        o.judged = true;
        let (row, c) = (o.head_row, o.col);
        p.rows[row].status[c] = HitFlag::HitAccepted;
        let delta = if o.held {
            let d = (o.press - o.start) as f32 / p.rate;
            p.rows[row].deltas[c] = d;
            p.last_hit[c] = Some(now_rel);
            d
        } else {
            p.missed.insert((row, c));
            p.rows[row].deltas[c]
        };
        o.grade = if o.held {
            Grade::from_tier(p.judge.stable_v2_tier((o.press - o.start).abs() as f32))
        } else {
            Grade::Miss
        };
        p.events.push(GameplayEvent {
            time: now_rel,
            column: c,
            object_row: Some(row),
            inner: EventInner::Hit {
                delta,
                missed: !o.held,
                note_time: (o.start - p.first_note as i64) as f32,
            },
        });
    }

    /// LN 判定函数（松键帧 / 松键边沿 / 到期闸）。`via_release` = 本帧
    /// 真实松键边沿（掉落只在此时发 DropHold 事件）。
    fn judge_ln(&mut self, p: &mut Processor, i: usize, now: i64, via_release: bool) {
        let now_rel = Self::rel(p, now);
        let w50 = self.w[W50];
        let o = &mut self.objs[i];
        o.dimmed = o.grade == Grade::Miss || (!o.held && now > o.start + w50 && !o.judged);
        if o.judged {
            return;
        }
        if now < o.start + w50 && o.press == 0 {
            return;
        }
        let (head_row, c) = (o.head_row, o.col);
        if now < o.end - w50 {
            if o.held {
                return;
            }
            o.drop_flag = true;
            if !via_release {
                // 松键帧之外的重复掉落返回：stable 每次都断连（不计判定、不动血）。
                p.events.push(GameplayEvent {
                    time: now_rel,
                    column: c,
                    object_row: Some(head_row),
                    inner: EventInner::ComboBreak,
                });
            } else {
                let head_missed = o.head_auto_missed;
                p.hold_release[c] = Some(now_rel);
                let rt = p.open_hold(c, head_row);
                rt.release = Some(now_rel);
                if head_missed {
                    rt.latched = true;
                    rt.state = HoldStateInternal::MissedHeadDropped;
                } else {
                    rt.state = HoldStateInternal::Dropped;
                }
                p.events.push(GameplayEvent {
                    time: now_rel,
                    column: c,
                    object_row: Some(head_row),
                    inner: EventInner::DropHold,
                });
            }
            return;
        }
        if now < o.end + w50 && o.held {
            return;
        }
        o.judged = true;
        let capped = o.drop_flag || !o.head_judged;
        let mut tier = p.judge.stable_v2_tier((o.release - o.end).abs() as f32 / 1.5);
        if capped && tier < 4 {
            tier = 4;
        }
        o.grade = Grade::from_tier(tier);
        let rate = p.rate;
        let first = p.first_note as i64;
        let rd = (o.release - o.end) as f32 / rate;
        let head_ref = (o.press - o.start) as f32 / rate;
        let len = (o.end - o.start - 1) as f32;
        let (tail_row, held, end, head_missed) = (o.tail_row, o.held, o.end, o.head_auto_missed);
        p.rows[tail_row].status[c] = HitFlag::ReleaseAccepted;
        p.rows[tail_row].deltas[c] = rd;
        p.hold_release[c] = Some(now_rel);
        if via_release && tier != DEFAULT_JUDGEMENT {
            p.last_hit[c] = Some(now_rel);
        }
        p.events.push(GameplayEvent {
            time: now_rel,
            column: c,
            object_row: Some(head_row),
            inner: EventInner::Release {
                release_delta: rd,
                head_ref_delta: head_ref,
                ln_len_minus_1: len,
                held,
                dropped: capped,
                missed: tier == DEFAULT_JUDGEMENT,
                missed_head: head_missed,
                tail_time: (end - first) as f32,
            },
        });
        p.close_hold(c, head_row);
    }
}

#[cfg(test)]
mod tests {
    use super::{EventInner, ManiaJudge, Processor};
    use crate::judge::{note_data, WindowMode, WindowSet};
    use crate::osu::Beatmap;

    #[test]
    fn recorded_gaps_expire_notes_in_chart_order_on_the_next_poll() {
        let chart = Beatmap::parse(
            "osu file format v14\n\n[General]\nMode: 3\n\n[Difficulty]\nCircleSize: 4\n\n[HitObjects]\n\
             192,192,1000,128,0,1500:0:0:0:\n64,192,1000,1,0,0:0:0:0:\n",
        ).unwrap();
        let notes = note_data(&chart).unwrap();
        let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::ScoreV2).unwrap();
        let polls = [(1000, 3), (3500, 0)];
        let mut p = Processor::new_with_frames(judge, notes, 1.0, &polls, &polls);
        for _ in 0..2 {
            p.update(2400.0);
            assert_eq!(p.events.len(), 2);
            assert_eq!((p.events[0].column, p.events[1].column), (1, 0));
            p.process_entire();
            assert_eq!(p.events.len(), 3);
            assert_eq!(p.events[2].time, 2500.0);
            assert!(matches!(p.events[2].inner, EventInner::Release { missed: true, .. }));
            assert!(p.reset_v2());
        }
    }

    #[test]
    fn recorded_poll_breaks_combo_between_drop_and_regrab_without_new_input() {
        let chart = Beatmap::parse(
            "osu file format v14\n\n[General]\nMode: 3\n\n[Difficulty]\nCircleSize: 4\n\n[HitObjects]\n\
             64,192,1000,128,0,1500:0:0:0:\n192,192,1000,1,0,0:0:0:0:\n",
        ).unwrap();
        let notes = note_data(&chart).unwrap();
        let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::ScoreV2).unwrap();
        // A tap rebuilds combo on the drop frame. No note threshold lies
        // between that tap and the regrab, but the replay records a poll.
        let keys = [(1000, 1), (1020, 2), (1025, 3), (1500, 0)];
        let mut edges = Processor::new(judge.clone(), notes.clone(), 1.0, &keys);
        let polls = [(1000, 1), (1020, 2), (1021, 2), (1021, 2), (1025, 3), (1500, 0)];
        let mut p = Processor::new_with_frames(judge, notes, 1.0, &keys, &polls);
        edges.process_entire();
        p.process_entire();
        assert!(!edges.events.iter().any(|e| matches!(e.inner, EventInner::ComboBreak)));
        assert_eq!(p.events.len(), edges.events.len() + 2);
        assert!(matches!(p.events[1].inner, EventInner::DropHold));
        assert!(matches!(p.events[2].inner, EventInner::Hit { .. }));
        assert!(matches!(p.events[3].inner, EventInner::ComboBreak));
        assert_eq!(p.events[3].time, 21.0);
        assert!(matches!(p.events[4].inner, EventInner::ComboBreak));
        assert!(matches!(p.events[5].inner, EventInner::RegrabHold));
        let grades = |proc: &Processor| proc.events.iter()
            .filter_map(|e| proc.judge().judgement_of_event(e)).collect::<Vec<_>>();
        assert_eq!(grades(&p), grades(&edges));
        assert!(p.reset_v2());
        p.update(20.0);
        assert_eq!(p.events.len(), 3);
        p.update(21.0);
        assert!(matches!(p.events.last().unwrap().inner, EventInner::ComboBreak));
    }

    #[test]
    fn reset_v2_reuses_frames_and_matches_a_fresh_processor() {
        let chart = Beatmap::parse(
            "osu file format v14\n\n[General]\nMode: 3\n\n[Difficulty]\nCircleSize: 4\n\n[HitObjects]\n\
             64,192,1000,128,0,2000:0:0:0:\n192,192,1200,128,0,1900:0:0:0:\n320,192,1400,1,0,0:0:0:0:\n",
        ).unwrap();
        let notes = note_data(&chart).unwrap();
        let judge = ManiaJudge::create_with(8.0, WindowMode::NoMod, WindowSet::ScoreV2).unwrap();
        // Same-time drop and regrab, an untouched hold and tap, and an empty-lane press.
        let keys = [(1000, 1), (1300, 0), (1300, 1), (1500, 9), (1550, 1), (1999, 0)];
        let fresh = || Processor::new(judge.clone(), notes.clone(), 1.0, &keys);
        let mut p = fresh();
        let frames = p.v2.as_ref().unwrap().frames.as_ptr();
        p.process_entire();
        assert!(p.events.iter().any(|e| matches!(e.inner, EventInner::DropHold)));
        assert!(p.events.iter().any(|e| matches!(e.inner, EventInner::RegrabHold)));
        assert!(p.events.iter().any(|e| matches!(e.inner, EventInner::GhostTap)));
        assert_eq!(p.missed.len(), 2);

        for now in [550.0, -500.0, 0.0, 299.0, 300.0, 510.0, 998.0, 1600.0] {
            assert!(p.reset_v2());
            let mut expected = fresh();
            p.update(now);
            expected.update(now);
            let a = p.v2.as_ref().unwrap();
            let b = expected.v2.as_ref().unwrap();
            assert_eq!(a.frames.as_ptr(), frames);
            assert_eq!(a.frames, b.frames);
            assert_eq!((a.pos, a.mask), (b.pos, b.mask));
            assert_eq!(format!("{:?}", a.objs), format!("{:?}", b.objs));
            assert_eq!(format!("{:?}", p.events), format!("{:?}", expected.events));
            assert_eq!(format!("{:?}", p.holds), format!("{:?}", expected.holds));
            assert_eq!(p.pressed, expected.pressed);
            assert_eq!(p.missed, expected.missed);
            assert_eq!(p.hit_elapsed(now), expected.hit_elapsed(now));
            assert_eq!(p.light_fx_elapsed(now), expected.light_fx_elapsed(now));
            assert_eq!(p.rows.len(), expected.rows.len());
            for (row, reference) in p.rows.iter().zip(&expected.rows) {
                assert_eq!(row.status, reference.status);
                assert_eq!(row.deltas, reference.deltas);
            }
        }
    }
}
