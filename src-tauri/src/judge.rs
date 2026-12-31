//! Stable osu!mania judgement.
//!
//! Port of YAVSRG prelude (F#, MIT):
//! - `Gameplay/Rulesets/osu!mania.fs` — hit windows + LN windows
//! - `Gameplay/Scoring/GameplayEventProcessor.fs` — the input→note state
//!   machine (mania pathway only)
//! - `Gameplay/Scoring/HitMechanics.fs` — `osu_mania` note priority
//! - `Gameplay/Scoring/OsuHolds.fs` — LN release judgement
//! - `Gameplay/Replays/KeyPressReader.fs` — replay frame → key events
//!
//! Native stable replays drive the V1 and V2 engines in file order.
//! Timestamps and windows use chart milliseconds. Event deltas use real
//! milliseconds, divided by playback rate. See tests/judge.rs for parity.

use crate::osr;
use crate::osu::Beatmap;

mod lazer;
mod v1;
mod v2;

/// A dropped LN can stop polling before the early tail window, even if
/// neither recorded frame shows that state. Estimate only that transition,
/// never key edges. The local cadence and gap limits are empirical.
fn dropped_hold_dimmed<M>(
    frames: &[(i64, M)],
    pos: usize,
    head_limit: i64,
    tail_limit: i64,
) -> bool {
    if pos < 2 || pos > frames.len() || tail_limit - head_limit < 2 {
        return false;
    }
    let prev = frames[pos - 2].0;
    let dt = frames[pos - 1].0 - prev;
    if prev > head_limit || !(2..=33).contains(&dt) {
        return false;
    }

    // Use the fifth percentile of nearby positive intervals, excluding
    // this gap. Keep the recording itself in file order.
    const SIDE: usize = 200;
    let before = &frames[pos.saturating_sub(SIDE + 2)..pos - 1];
    let after = &frames[pos - 1..frames.len().min(pos + SIDE)];
    let mut samples = [0; 2 * SIDE];
    let mut len = 0;
    for pair in before.windows(2).chain(after.windows(2)) {
        let delta = pair[1].0 - pair[0].0;
        if delta > 0 {
            samples[len] = delta;
            len += 1;
        }
    }
    if len < 20 {
        return false;
    }
    let step = *samples[..len].select_nth_unstable(len / 20).1;
    let count = (dt as f64 / step as f64).round_ties_even() as i64;
    // One estimated interior poll suffices only if the recording already
    // reached the head boundary. Otherwise require two to bridge it.
    let minimum = if prev == head_limit { 2 } else { 3 };
    count >= minimum && (1..count).any(|i| {
        let t = prev + ((i * dt) as f64 / count as f64).round_ties_even() as i64;
        head_limit < t && t < tail_limit
    })
}

// ---------------------------------------------------------------------------
// Windows (osu!mania.fs)
// ---------------------------------------------------------------------------

/// EZ/HR window scaling (prelude `Mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMode {
    Easy,
    NoMod,
    HardRock,
}

/// 判定窗口族：V1 = 经典 stable 窗口（前述 prelude
/// 移植逐字节不动）；ScoreV2 = stable 的 ScoreV2 mod 窗口（三锚双段线性、
/// mod 缩放后 **(int) 截断**——V1 是 floor+0.5；其余五窗与 V1 同式）。
/// V2/V3(lazer) 共用本族窗口公式（lazer mania 默认窗与 V2 同值）。
/// - `ScoreV2` = stable 回放：判定走逐帧引擎（[`v2`] 子模块）；窗口按
///   stable `(int)(公式 × mod)` 的 f64 链精确整数化，提前按键的 miss 闸
///   **不随 mod/rate 缩放**。
/// - `Lazer`: symmetric half-ms windows and separate head/tail results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSet {
    V1,
    ScoreV2,
    Lazer,
}

/// The osu!mania judgement set. Index order everywhere:
/// 0 = 300g, 1 = 300, 2 = 200, 3 = 100, 4 = 50, 5 = miss.
#[derive(Debug, Clone)]
pub struct ManiaJudge {
    /// (early, late) per judgement —— **谱面轴整数界**（stable 判定链的
    /// 整数域：`(int)(公式 × mod缩放 × rate)`；`rate` 由 [`Self::set_rate`]
    /// 注入，默认 1.0）。100/50/miss 的 late 界 = `w_ok − 1`（**整数域**
    /// 减一——即"晚窗短 1ms"的怪规则落在整数域；改在 floor+0.5 域减
    /// 一会在 DT 下产生 1ms 级偏差）。判定比较（Processor，谱面域）与事件
    /// 判档（real 域 delta ÷rate 还原后）共用本表。
    windows: [(f32, f32); 6],
    /// Only ambiguous releases with a feasible whole-replay assignment.
    lazer_tails: std::collections::HashMap<(i32, usize), usize>,
    /// 会话 rate（DT 1.5 / HT 0.75 / NM 1.0）：stable 的窗口链在整数化前
    /// 乘 rate（谱面轴补偿 real 手感）。
    rate: f32,
    /// LN 尾判的和制窗（谱面轴整数域，`[w300g, w300, w200, w100, w50]`，
    /// 含 rate）——消费见 [`Self::ln_tail_grade`]。
    ln_int: [f32; 5],
    note_early: f32,
    note_late: f32,
    release_early: f32,
    release_late: f32,
    pub od: f32,
    pub mode: WindowMode,
    /// 窗口族（V1=经典；ScoreV2=stable 的 ScoreV2 mod 窗口）。判定链的
    /// 其余部分（LN 头尾拆分等）由 Processor 按族分支。
    pub set: WindowSet,
}

pub const JUDGEMENT_NAMES: [&str; 6] = ["300g", "300", "200", "100", "50", "miss"];
pub const DEFAULT_JUDGEMENT: usize = 5;

impl ManiaJudge {
    /// Early bounds on the chart clock, for the lazer HUD hit-error meter.
    pub(crate) fn hit_error_windows(&self) -> [f32; 5] {
        std::array::from_fn(|grade| -self.windows[grade].0)
    }

    pub(crate) fn score_meter_windows(&self) -> [f32; 3] {
        [-self.windows[1].0, -self.windows[3].0, -self.windows[4].0]
    }

    /// Port of `OsuMania.create(od, mode)`（V1 经典窗口族）。
    pub fn create(od: f32, mode: WindowMode) -> Result<ManiaJudge, String> {
        Self::create_with(od, mode, WindowSet::V1)
    }

    /// `create` + 窗口族选择。窗口先按 rate=1 生成——会话 rate
    /// 由 [`Self::set_rate`] 注入重算（判定与判档统一走 stable 整数域链）。
    pub fn create_with(
        od: f32,
        mode: WindowMode,
        set: WindowSet,
    ) -> Result<ManiaJudge, String> {
        if !(0.0..=10.0).contains(&((od * 10.0).round() / 10.0)) {
            return Err(format!("overall difficulty must be 0..10, was {od}"));
        }
        let mut judge = ManiaJudge {
            windows: [(0.0, 0.0); 6],
            lazer_tails: Default::default(),
            rate: 1.0,
            ln_int: [0.0; 5],
            note_early: 0.0,
            note_late: 0.0,
            release_early: 0.0,
            release_late: 0.0,
            // Preserve V1 precision across score mode changes.
            od: od.clamp(0.0, 10.0),
            mode,
            set,
        };
        judge.set_rate(1.0);
        Ok(judge)
    }

    /// 注入会话 rate 并按 stable 整数域链重算**谱面轴**窗口：
    /// `w = (int)(公式 × mode缩放 × rate)`；100/50/miss 的 late 界 =
    /// `w_ok − 1`（减一必须在**整数域**——在 floor+0.5 域减一会在 DT 下
    /// 产生 1ms 级偏差）。search/acceptance 界同源（miss 窗 / `w_ok − 1`）。
    /// LN 尾判的和制窗（`ln_int`）同走整数域；`windows` 供判定比较与
    /// 事件判档共用（判档侧 real delta 由 [`Self::ms_to_judgement`] 换算
    /// 回谱面轴）。
    pub fn set_rate(&mut self, rate: f32) {
        if self.rate != rate {
            self.lazer_tails.clear();
        }
        self.rate = rate;
        // stable 的 mod 缩放链（stable 实机行为）：公式值进 double，
        // HR ÷1.4 / EZ ×1.4，再 DT ×1.5 / HT ×0.75，最后 (int) 截断。
        let scaled = |v: f64| -> f32 {
            let v = match self.mode {
                WindowMode::HardRock => v / 1.4,
                WindowMode::Easy => v * 1.4,
                WindowMode::NoMod => v,
            };
            (v * f64::from(rate)) as i64 as f32
        };
        // 六窗 [300g, 300, 200, 100, 50, miss] 与提前按键闸（note_early）。
        let ([wp, wg, wgo, wok, wmeh, wmiss], gate) = match self.set {
            WindowSet::V1 => {
                // 公式按 stable 的 float 式 `34f + 3f × clamp(10f − OD)` 求值
                // 后再进 double 链（全程 f32 会在 OD 7.6 HR 下使 200/miss
                // 窗各差 1）。
                let n = (10.0f32 - self.od).clamp(0.0, 10.0);
                let f = |base: f32| scaled(f64::from(base + 3.0 * n));
                let w = [scaled(16.0), f(34.0), f(67.0), f(97.0), f(121.0), f(158.0)];
                (w, w[5])
            }
            WindowSet::ScoreV2 | WindowSet::Lazer => {
                let od = f64::from((self.od * 10.0).round() / 10.0);
                let at = |a: f64, b: f64, c: f64| -> f64 {
                    if od > 5.0 {
                        b + (c - b) * (od - 5.0) / 5.0
                    } else if od < 5.0 {
                        b - (b - a) * (5.0 - od) / 5.0
                    } else {
                        b
                    }
                };
                let raw = [
                    at(22.4, 19.4, 13.9),
                    at(64.0, 49.0, 34.0),
                    at(97.0, 82.0, 67.0),
                    at(127.0, 112.0, 97.0),
                    at(151.0, 136.0, 121.0),
                    at(188.0, 173.0, 158.0),
                ];
                if self.set == WindowSet::Lazer {
                    self.set_lazer_windows(raw);
                    return;
                }
                // ScoreV2's early miss gate is independent of mod scaling.
                (raw.map(scaled), raw[5].trunc() as f32)
            }
        };
        self.windows = [
            (-wp, wp),
            (-wg, wg),
            (-wgo, wgo),
            (-wok, wok - 1.0),
            // 50 档只在早按侧可达（[−meh, −ok)）；晚侧与 100 共享 w_ok−1
            // 界 = stable 的 +100 过期截止。本档不可死档化：stable 真实
            // 成绩里存在 tap-50（stable 实机行为；pitfalls §15）。
            (-wmeh, wok - 1.0),
            (-wmiss, wok - 1.0),
        ];
        // LN 和制窗（完整值，无晚界减一——LN 判档直比，到期闸另界）。
        self.ln_int = [wp, wg, wgo, wok, wmeh];
        self.note_early = -gate;
        self.note_late = wok - 1.0;
        match self.set {
            WindowSet::V1 => {
                // Earlier releases drop the hold and allow another press.
                self.release_early = -wmeh;
                self.release_late = wok - 1.0;
            }
            WindowSet::ScoreV2 | WindowSet::Lazer => {
                // V2 到期界 = 尾容差 1.5×w50（尾误差先 ÷1.5 再比窗；50 档
                // 容差即到期触发点）。已是谱面值（含 rate 的整数界）。
                self.release_early = -wmiss * 1.5;
                self.release_late = wmeh * 1.5;
            }
        }
    }

    /// The miss window's early edge, as a positive span (chart axis).
    pub fn miss_window(&self) -> f32 {
        -self.windows[5].0
    }

    /// Note window (early, late), chart-time ms.
    pub fn note_windows(&self) -> (f32, f32) {
        (self.note_early, self.note_late)
    }

    /// 到期闸的界（谱面轴整数界）：stable 在 `note.end + **100 窗**
    /// (97+3n 的整数化)` 即判 miss/结尾 且同帧先于按键执行——故实际可
    /// 命中晚界 = 该值 − 1（= `windows[3].late`）。"晚窗短 1ms"的真机制
    /// = 到期闸抢先，不是窗口本身减一（stable 实机行为）。
    /// tap 与 LN 共用此界（V2 的 LN 到期另乘 1.5，见 Processor）。
    pub fn expiry_100(&self) -> f32 {
        self.windows[3].1 + 1.0
    }

    /// Release window (early, late), chart-time ms.
    pub fn release_windows(&self) -> (f32, f32) {
        (self.release_early, self.release_late)
    }

    /// Port of ScoreProcessor `ms_to_judgement`: first judgement whose
    /// window contains the delta; falls through to miss.
    /// **输入 delta = real 轴**（事件 deltas 的存储轴）；内部 ×rate 还原
    /// 谱面轴后与整数界（[`Self::set_rate`] 生成）比较。
    pub fn ms_to_judgement(&self, delta: f32) -> usize {
        let delta = delta * self.rate;
        let mut j = 0;
        while j + 1 < self.windows.len() {
            let (early, late) = self.windows[j];
            if delta >= early && delta <= late {
                break;
            }
            j += 1;
        }
        j
    }

    /// 判档单源：事件 delta（chart 轴 ms）→ 判定档。V1 直比；
    /// ScoreV2 的**尾**判定 = 误差 ÷1.5 后比同表六窗（stable 的尾慢判，
    /// stable 实机录像反推）——`tail` 由事件类型决定（Release = 尾）。
    /// 渲染侧判定弹出、hub 计分、Processor 决策统一走此处。
    pub fn tier_of(&self, delta_chart: f32, tail: bool) -> usize {
        let d = if tail && self.set != WindowSet::V1 {
            delta_chart / 1.5
        } else {
            delta_chart
        };
        self.ms_to_judgement(d)
    }

    /// stable ScoreV2 的档梯（stable 实机行为）：`err ≤ w` 对称直比
    /// 整数窗（[300g, 300, 200, 100, 50]，谱面轴），超出 50 窗 = miss。按键
    /// 判档传 `|按下 − note|`；尾判传 `|松键 − 尾| ÷ 1.5`。晚侧上限由到期闸
    /// （`note + 100 窗`）给出，不在窗口里减一。
    pub(crate) fn stable_v2_tier(&self, err: f32) -> usize {
        self.ln_int
            .iter()
            .position(|&w| err <= w)
            .unwrap_or(DEFAULT_JUDGEMENT)
    }

    /// 事件 delta（real 轴，= 谱面轴整数误差 ÷ rate）→ 谱面轴整数误差：
    /// ×rate 后四舍五入，消去 ÷rate/×rate 往返的浮点尾差。
    fn chart_err(&self, delta_real: f32) -> f32 {
        (delta_real * self.rate).round().abs()
    }

    /// LN 尾判 —— stable 的和制判定（stable 实机录像反推）：
    ///
    /// ```text
    /// head_ref = pressTime < head − w50 ? (tail−1)                       // 深早按：头参照钉到尾−1
    ///          : pressTime ≥ head ? pressTime : head + (head − pressTime) // 镜像
    /// rel_ref  = held ? now : (releaseTime ≤ tail ? releaseTime : 镜像)
    /// head_off = |head_ref − head|;  tail_off = |rel_ref − tail|;  total_off = head_off + tail_off
    /// rel_ref < tail − w50                                   → miss
    /// head_off ≤ 1.2·w300g ∧ total_off ≤ 2.4·w300g          → 300g
    /// head_off ≤ 1.1·w300  ∧ total_off ≤ 2.2·w300           → 300
    /// head_off ≤ w200      ∧ total_off ≤ 2·w200             → 200
    /// head_off ≤ w100      ∧ total_off ≤ 2·w100             → 100
    /// else                                                 → 50
    /// grade > 200判定 ∧ 曾掉落                              → 200（赎回线）
    /// ```
    ///
    /// 镜像两次在 |·| 下不改变 head_off/tail_off（只影响 miss 闸的符号），实现上
    /// 已折叠：miss 闸 ⇔ 非 held 且 |rd| > w50。到期按住（held）时
    /// rel_ref = now（判定帧）——档梯照常走（头准 → 200/100，头偏 → 50）；
    /// A deep early press uses |tail - 1 - head| as the head offset.
    ///
    /// Both offsets use real milliseconds. The head uses the last press
    /// (including regrabs), and the tail uses the release or actual held
    /// poll. Convert both back to chart time before comparing windows.
    /// The length clamp is already in chart milliseconds.
    pub fn ln_tail_grade(
        &self,
        head_ref_delta: f32,
        release_delta: f32,
        ln_len_minus_1: f32,
        held: bool,
        dropped: bool,
    ) -> usize {
        let [w300g, w300, w200, w100, w50] = self.ln_int;
        let hr = head_ref_delta * self.rate;
        let rd = release_delta * self.rate;

        // A held poll can overshoot the 50 window without a miss.
        if !held && rd.abs() > w50 {
            return DEFAULT_JUDGEMENT;
        }
        let head_off = if hr < -w50 {
            ln_len_minus_1.abs()
        } else {
            hr.abs()
        };
        let total_off = head_off + rd.abs();
        let grade = if head_off <= w300g * 1.2 && total_off <= w300g * 2.4 {
            0
        } else if head_off <= w300 * 1.1 && total_off <= w300 * 2.2 {
            1
        } else if head_off <= w200 && total_off <= w200 * 2.0 {
            2
        } else if head_off <= w100 && total_off <= w100 * 2.0 {
            3
        } else {
            4
        };
        // 赎回线：曾掉落的优秀档（300g/300）压到 200（100/50 不动）。
        if dropped && grade <= 1 {
            2
        } else {
            grade
        }
    }

    /// Event → judgement index (ScoreProcessor.HandleEvent, mania rules).
    /// `None` = no judgement counted: LN heads (hit or missed) never score
    /// under CombineHeadAndTail, and drops/regrabs/ghost taps never do.
    pub fn judgement_of_event(&self, ev: &GameplayEvent) -> Option<usize> {
        if self.set == WindowSet::ScoreV2 {
            return self.stable_v2_judgement(ev);
        }
        match &ev.inner {
            EventInner::Hit { delta, missed, .. } => Some(if *missed {
                DEFAULT_JUDGEMENT
            } else {
                self.tier_of(*delta, false)
            }),
            EventInner::Hold {
                delta,
                missed,
                dropped_before,
                ..
            } => {
                if self.set != WindowSet::Lazer {
                    None
                } else if *missed {
                    Some(DEFAULT_JUDGEMENT)
                } else if *dropped_before {
                    None
                } else {
                    Some(self.tier_of(*delta, false))
                }
            }
            EventInner::Release {
                release_delta,
                head_ref_delta,
                ln_len_minus_1,
                held,
                dropped,
                missed,
                missed_head,
                tail_time,
            } => {
                let judgement = if self.set == WindowSet::Lazer {
                    if *missed {
                        DEFAULT_JUDGEMENT
                    } else {
                        self.lazer_release_grade(*tail_time, ev.column, *release_delta, *dropped || *missed_head)
                    }
                } else {
                    // V1：stable 和制单源（发射点填的 missed 只是同公式的
                    // 快照；判档一律现算，勿信字段）。
                    self.ln_tail_grade(*head_ref_delta, *release_delta, *ln_len_minus_1, *held, *dropped)
                };
                Some(judgement)
            }
            EventInner::DropHold
            | EventInner::RepeatDropHold
            | EventInner::RegrabHold
            | EventInner::GhostTap
            | EventInner::HoldTick
            | EventInner::ComboBreak => None,
        }
    }

    /// stable ScoreV2 的事件 → 判定（逐帧引擎发射的事件；stable 实机行为）：
    /// tap/头 = `|按下 − note|` 档梯（未按 = miss）；尾 =
    /// `|松键 − 尾| ÷ 1.5` 档梯，`dropped`（掉落史或头未判）时优于 50 的档
    /// 封顶为 50。头零贡献的按下由引擎发 `RegrabHold`（无判定）。
    fn stable_v2_judgement(&self, ev: &GameplayEvent) -> Option<usize> {
        match &ev.inner {
            EventInner::Hit { delta, missed, .. } => Some(if *missed {
                DEFAULT_JUDGEMENT
            } else {
                self.stable_v2_tier(self.chart_err(*delta))
            }),
            EventInner::Hold { delta, missed, dropped_before, .. } => {
                if *dropped_before {
                    None
                } else if *missed {
                    Some(DEFAULT_JUDGEMENT)
                } else {
                    Some(self.stable_v2_tier(self.chart_err(*delta)))
                }
            }
            EventInner::Release { release_delta, dropped, missed, .. } => {
                if *missed {
                    return Some(DEFAULT_JUDGEMENT);
                }
                let tier = self.stable_v2_tier(self.chart_err(*release_delta) / 1.5);
                Some(if *dropped && tier < 4 { 4 } else { tier })
            }
            EventInner::DropHold
            | EventInner::RepeatDropHold
            | EventInner::RegrabHold
            | EventInner::GhostTap
            | EventInner::HoldTick
            | EventInner::ComboBreak => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Note data (rows × keys)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoteCell {
    Nothing,
    Normal,
    HoldHead,
    HoldTail,
}

#[derive(Debug, Clone)]
pub struct NoteRow {
    /// Absolute chart time, ms (i32-exact in f32).
    pub time: f32,
    pub cells: Vec<NoteCell>,
}

#[derive(Debug, Clone)]
pub struct NoteData {
    pub keys: usize,
    pub rows: Vec<NoteRow>,
    /// Playable object ordinal per cell, in chart order. Both ends of
    /// a hold share the same ID. Empty cells are never queried.
    pub object_ids: Vec<u32>,
    /// For each (row, key) holding a HoldHead: the row index of its
    /// HoldTail (-1 = none). Precomputed so the renderer's LN body lookup
    /// is O(1) instead of a linear scan per head (dense-LN charts made
    /// that O(rows²) per frame).
    pub tail_row: Vec<Vec<i32>>,
    /// Duration of the chart's longest hold, ms. The renderer's visible-row
    /// lookback must cover it: an LN BODY outlives its head row (the tail
    /// keeps falling up to `max_hold_ms` longer), and a fixed cushion culled
    /// long LNs mid-air while their tail was still on screen.
    pub max_hold_ms: f32,
    /// Scrolling measure-line (barline) times, chart-axis ms ascending.
    /// Ported from lazer `BarLineGenerator` — see [`barline_times`].
    pub barlines: Vec<f64>,
    pub warning_arrows: Option<WarningArrows>,
    /// Piecewise time→distance map for SV charts (stable mania: segment
    /// speed ∝ red-line BPM × green-line multiplier, multiplier resets on
    /// every red line). Velocities are NORMALIZED (base speed factored
    /// out); callers scale by the session's `scroll_px_per_ms`. Uniform
    /// charts reduce to a single constant-velocity segment — the old
    /// linear model, bit for bit.
    pub scroll: ScrollModel,
}

#[derive(Debug, Clone)]
pub struct WarningArrows {
    pub(crate) start_ms: f64,
    pub(crate) line_times: Vec<f64>,
}

// ---------------------------------------------------------------------------
// SV scroll model (piecewise time→distance; stable mania semantics)
// ---------------------------------------------------------------------------

/// Pre-first-red-line green domain: the REWIND — stable scrolls this
/// domain BACKWARDS at `multiplier × PRE_RED_REWIND_SCALE (0.3) × base`
/// (stable replay footage: notes surface from BELOW the judgement
/// line and drift UP through it; surfacing lead time ∝ 1/multiplier —
/// ~2250ms @m≈0.4 vs ~125ms @m≈4 — i.e. speed ∝ multiplier
/// with a tiny coefficient: unhit notes mostly hide off-screen below and
/// only surface briefly at the line. "倒流/rewind" is literal here.)
pub const PRE_RED_REWIND_SCALE: f64 = 0.3;



/// One constant-velocity span of the scroll map.
#[derive(Debug, Clone)]
struct ScrollSegment {
    /// Segment start, chart ms.
    time: f64,
    /// Normalized speed (units/ms before the base speed scales it).
    velocity: f64,
    /// Cumulative normalized distance at `time`.
    dist: f64,
    /// Segment end (next segment's start; last segment: +inf).
    end_time: f64,
    /// Cumulative normalized distance at `end_time`.
    end_dist: f64,
}

/// Piecewise time→distance map driving every on-screen Y in an SV-aware
/// render. stable mania semantics (osu! wiki + lazer source agree;
/// reverse-scroll behaviour cross-checked on stable replay footage): each red line
/// (uninherited timing point) opens a NEW segment and RESETS the
/// green-line multiplier to 1.0; segment speed ∝ base × (segment BPM /
/// primary BPM) × green multiplier, where "primary BPM" is the
/// duration-weighted most-common beat length. Primary is a display /
/// normalisation convention (NOT part of the engine formula) — dividing
/// by it only absorbs the constant the player's scroll-speed setting
/// carries, and makes uniform-BPM charts (segment BPM == primary) reduce
/// exactly to a constant-speed model.
///
/// NOT clamped: extreme red-line SV charts
/// must render in full — mega-BPM red lines (6E-96-style teleports) keep
/// their true (huge) segment velocity. Two stable reverse-scroll domains
/// are reproduced (stable replay footage; see osu-stable-issues#1316):
/// red lines with NEGATIVE beat length (negative BPM → negative velocity)
/// and green lines BEFORE the first red line (undefined-BPM domain →
/// the REWIND at −multiplier×0.3×base ([`PRE_RED_REWIND_SCALE`]): unhit
/// notes surface from below the line and drift up through it, surfacing
/// lead time ∝ 1/multiplier).
/// Negative-BPM red lines
/// ("0--∞" charts) and NaN/±inf reds are a ZERO-SPEED STOP — stable's
/// BPM readout shows the negative range but the scroll freezes
/// (stable replay footage). The distance map may be
/// NON-monotonic — placement goes through [`ScrollModel::dist_between`]
/// (localized walk, immune to the 1E-61-style huge-number cancellation
/// that pinned every note to the judgement line), and visible-window
/// bounds use TIME-domain estimates (see `NoteData::first_visible_row`).
#[derive(Debug, Clone)]
pub struct ScrollModel {
    segments: Vec<ScrollSegment>,
}

impl ScrollModel {
    /// Build from the chart's timing points. `last_hit_ms` truncates the
    /// primary-beat-length weighting (the "time the BPM is on screen for
    /// the longest" convention; only finite positive beat lengths take
    /// part — negative/inf red segments are the reverse/stop domain).
    pub fn build(
        timing_points: &[crate::osu::TimingPoint],
        last_hit_ms: f32,
    ) -> ScrollModel {
        // Red lines as (time, beat_length) in time order.
        let mut reds: Vec<(f64, f64)> = timing_points
            .iter()
            .filter_map(|tp| match tp {
                crate::osu::TimingPoint::Uninherited { time_ms, beat_length, .. } => {
                    Some((*time_ms, *beat_length))
                }
                _ => None,
            })
            .collect();
        reds.sort_by(|a, b| a.0.total_cmp(&b.0));

        // Duration-weighted most-common POSITIVE beat length (exact-value
        // merge; red segment i weighs [t_i, t_{i+1}), the last one up to
        // last_hit). Negative/inf reds are the reverse/stop domain and are
        // excluded — stable's "(195)" style dominant-BPM readout is a
        // normal positive value on those charts.
        let mut primary = f64::NAN;
        if !reds.is_empty() {
            let mut weights: Vec<(u64, f64)> = reds
                .iter()
                .filter(|&(_, bl)| bl.is_finite() && *bl > 0.0)
                .map(|&(_, bl)| (bl.to_bits(), 0.0))
                .collect();
            for (i, &(t, bl)) in reds.iter().enumerate() {
                if !(bl.is_finite() && bl > 0.0) {
                    continue;
                }
                let end = reds.get(i + 1).map_or(last_hit_ms as f64, |&(t2, _)| t2);
                let key = bl.to_bits();
                if let Some(w) = weights.iter_mut().find(|(k, _)| *k == key) {
                    w.1 += (end - t).max(0.0);
                }
            }
            let mut best_w = -1.0f64;
            for &(key, w) in &weights {
                if w > best_w {
                    best_w = w;
                    primary = f64::from_bits(key);
                }
            }
        }

        // Control-point walk: red lines set the beat length and reset SV;
        // green lines only touch SV; green lines before the first red line
        // form the REVERSE domain (velocity = −multiplier). Same-instant
        // points merge (last wins, red first at ties).
        #[derive(Clone, Copy)]
        struct Ctrl {
            time: f64,
            beat: f64,   // current red-line beat length (NAN in the pre-red domain)
            sv: f64,
            pre_red: bool,
        }
        let mut pts: Vec<Ctrl> = Vec::new();
        let mut cur_beat = f64::NAN;
        let mut sv = 1.0f64;
        let mut seen_red = false;
        let mut ctrls: Vec<(f64, bool, f64, f64)> = timing_points
            .iter()
            .filter_map(|tp| match tp {
                crate::osu::TimingPoint::Uninherited { time_ms, beat_length, .. } => {
                    Some((*time_ms, true, *beat_length, 1.0))
                }
                crate::osu::TimingPoint::Inherited { time_ms, multiplier, .. } => {
                    Some((*time_ms, false, f64::NAN, *multiplier as f64))
                }
            })
            .collect();
        ctrls.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1))); // red first at ties
        for &(t, red, bl, m) in &ctrls {
            let pre_red = if red {
                seen_red = true;
                cur_beat = bl;
                sv = 1.0; // reset on every red line
                false
            } else if !seen_red {
                // Green line before the first red line: the reverse domain.
                sv = m;
                true
            } else {
                sv = m;
                false
            };
            if let Some(last) = pts.last_mut() {
                if (last.time - t).abs() < f64::EPSILON {
                    last.beat = cur_beat;
                    last.sv = sv;
                    last.pre_red = pre_red;
                    continue;
                }
            }
            pts.push(Ctrl { time: t, beat: cur_beat, sv, pre_red });
        }

        // Segment velocities (normalized, base factored out):
        // - pre-red green domain: velocity = −multiplier×0.3 — the
        //   REWIND (notes surface from below the line, drift up; see
        //   PRE_RED_REWIND_SCALE);
        // - red/green domain: multiplier × primary/beat. NEGATIVE red beat
        //   lengths ("0--∞" BPM charts) are a STOP in stable — the BPM
        //   readout shows the negative range but the scroll freezes
        //   (stable replay footage); so do NaN/±inf reds. Only finite positive
        //   beat lengths scroll.
        let ratio = |beat: f64| -> f64 {
            if beat.is_finite() && beat > 0.0 && primary.is_finite() && primary > 0.0 {
                primary / beat
            } else {
                0.0
            }
        };
        let mut segments = Vec::with_capacity(pts.len());
        let mut dist = 0.0f64;
        for (i, p) in pts.iter().enumerate() {
            let v = if p.pre_red {
                -p.sv * PRE_RED_REWIND_SCALE
            } else {
                p.sv * ratio(p.beat)
            };
            let end_time = pts.get(i + 1).map_or(f64::INFINITY, |n| n.time);
            segments.push(ScrollSegment {
                time: p.time,
                velocity: v,
                dist,
                end_time,
                end_dist: if end_time.is_infinite() { f64::INFINITY } else { dist + v * (end_time - p.time) },
            });
            if !end_time.is_infinite() {
                dist += v * (end_time - p.time);
            }
        }
        if segments.is_empty() {
            // No timing points at all: uniform chart, velocity 1 (×base at
            // the call sites) — a constant velocity.
            segments.push(ScrollSegment {
                time: 0.0,
                velocity: 1.0,
                dist: 0.0,
                end_time: f64::INFINITY,
                end_dist: f64::INFINITY,
            });
        }
        ScrollModel { segments }
    }

    /// Segment index covering chart time `t` (first segment extrapolates
    /// backwards).
    fn locate(&self, t: f64) -> usize {
        let idx = self.segments.partition_point(|s| s.time <= t);
        if idx == 0 { 0 } else { idx - 1 }
    }

    /// SIGNED scroll distance from `a` to `b`, accumulated by WALKING the
    /// segment list — never two absolute distances subtracted. Teleport
    /// segments (huge red-line BPM) accumulate huge values only when the
    /// walk actually crosses them; same-side small spans stay precise,
    /// which is what fixes the "every note pinned to the line" precision
    /// washout (Chilli Daddy's 1E-61 red line).
    pub fn dist_between(&self, a: f64, b: f64) -> f64 {
        let i0 = self.locate(a);
        let i1 = self.locate(b);
        if i0 == i1 {
            let s = &self.segments[i0];
            return s.velocity * (b - a);
        }
        let (lo, hi, sign) = if i0 < i1 { (i0, i1, 1.0) } else { (i1, i0, -1.0) };
        let mut acc = self.segments[lo].velocity * (self.segments[lo].end_time - if lo == i0 { a } else { b });
        for k in lo + 1..hi {
            let s = &self.segments[k];
            acc += s.velocity * (s.end_time - s.time);
        }
        let sh = &self.segments[hi];
        acc += sh.velocity * (if hi == i1 { b } else { sh.time } - sh.time);
        sign * acc
    }

    /// Distance from a warning arrow's line time towards the frame time.
    /// Stop at the first exit in that direction, even if a later SV reversal
    /// would bring the extrapolated arrow back into view.
    pub(crate) fn warning_distance(&self, line_ms: f64, now_ms: f64, limit: f64) -> Option<f64> {
        let target = self.locate(now_ms);
        let mut index = self.locate(line_ms);
        let mut time = line_ms;
        let mut distance = 0.0;
        while index != target {
            let segment = &self.segments[index];
            let next = if index < target {
                index += 1;
                segment.end_time
            } else {
                index -= 1;
                segment.time
            };
            distance += segment.velocity * (next - time).abs();
            if distance >= limit {
                return None;
            }
            time = next;
        }
        distance += self.segments[target].velocity * (now_ms - time).abs();
        let direction = if now_ms < line_ms { -1.0 } else { 1.0 };
        (distance < limit).then_some(distance * direction)
    }

    /// Cumulative normalized distance at chart time `t` (may be
    /// non-monotonic on reverse-scroll charts — prefer [`Self::dist_between`]
    /// for placement).
    pub fn dist_at(&self, t: f64) -> f64 {
        let seg = &self.segments[self.locate(t)];
        seg.dist + seg.velocity * (t - seg.time)
    }

    /// Peak |normalized velocity| across segments (window lookbacks scale
    /// by it so no SV segment can slip out of the window).
    pub fn peak_velocity(&self) -> f64 {
        self.segments.iter().map(|s| s.velocity.abs()).fold(0.0, f64::max)
    }

    /// Start time of the earliest reverse-scroll segment (None on charts
    /// without one) — the visible-window lookback must include those rows
    /// in full (their distance decreases, breaking the monotonic bound).
    pub fn reverse_start_time(&self) -> Option<f64> {
        self.segments
            .iter()
            .find(|s| s.velocity < 0.0)
            .map(|s| s.time)
    }

    /// Smallest POSITIVE normalized velocity (the forward window's time
    /// extent scales with it; zero-speed stops divide nothing).
    pub fn min_positive_velocity(&self) -> f64 {
        self.segments
            .iter()
            .map(|s| s.velocity)
            .filter(|v| *v > 0.0)
            .fold(f64::INFINITY, f64::min)
    }
}

/// Port of lazer `BarLineGenerator` (MIT,
/// osu.Game/Rulesets/Objects/BarLineGenerator.cs) minus its lazer-only
/// `Major` flag: one line per measure (`beat_length × time signature
/// numerator`) per uninherited timing-point segment, the first aligned
/// from `min(0, first hit time)`, each segment ending at its next timing
/// point (last segment: last hit + one measure). A timing point with the
/// OmitFirstBarLine effect bit (0b1000) drops its segment's first line.
/// Times round to whole ms (lazer rounds AwayFromZero too). lazer states
/// the sole stable divergence is a first timing point at t<0 far from the
/// first object.
fn barline_times(
    timing_points: &[crate::osu::TimingPoint],
    first_hit_ms: f32,
    last_hit_ms: f32,
) -> Vec<f64> {
    let bars: Vec<(f64, f64, bool)> = timing_points
        .iter()
        .filter_map(|tp| match tp {
            crate::osu::TimingPoint::Uninherited { time_ms, beat_length, meter, effects, .. } => {
                let bar_len = beat_length * *meter as f64;
                // Sub-millisecond measures (6E-96-style teleport red lines)
                // are physically invisible AND would loop ~1e96 times in the
                // generator below (OOM at 32 GB) — skip the segment.
                // Scroll SPEED is untouched (ScrollModel keeps them).
                if bar_len < 1.0 {
                    return None;
                }
                Some((*time_ms, bar_len, effects & 0b1000 != 0))
            }
            _ => None,
        })
        .collect();
    if bars.is_empty() {
        return Vec::new();
    }
    let gen_start = 0.0f64.min(first_hit_ms as f64);
    let mut out = Vec::new();
    for (i, &(tp_time, bar_len, omit_first)) in bars.iter().enumerate() {
        let end = bars
            .get(i + 1)
            .map_or(last_hit_ms as f64 + bar_len, |&(t, _, _)| t);
        let mut t = if tp_time > gen_start {
            tp_time
        } else {
            tp_time + ((gen_start - tp_time) / bar_len).ceil() * bar_len
        };
        if omit_first {
            t += bar_len;
        }
        while t < end {
            out.push(t.round());
            t += bar_len;
        }
    }
    out.sort_unstable_by(|a, b| a.total_cmp(b));
    out.dedup();
    out
}

fn warning_arrows(timing_points: &[crate::osu::TimingPoint], first_hit_ms: f32) -> Option<WarningArrows> {
    let (time, measure) = timing_points.iter().find_map(|point| match point {
        crate::osu::TimingPoint::Uninherited { time_ms, beat_length, meter, .. } => {
            Some((*time_ms, beat_length * f64::from(*meter)))
        }
        _ => None,
    })?;
    if measure.is_nan() || measure <= 0.0 {
        return None;
    }
    // Extend the first measure grid backwards to the second line before zero.
    let start_ms = if time >= 0.0 && measure.is_finite() {
        time.rem_euclid(measure) - 2.0 * measure
    } else {
        time - measure
    };
    let line_times: Vec<f64> = [1000.0, 2000.0, 3000.0]
        .into_iter()
        .map(|offset| f64::from(first_hit_ms) - offset)
        .take_while(|&time| time > start_ms)
        .collect();
    (!line_times.is_empty()).then_some(WarningArrows { start_ms, line_times })
}

impl NoteData {
    pub fn object_id(&self, row: usize, column: usize) -> usize {
        debug_assert_ne!(self.rows[row].cells[column], NoteCell::Nothing);
        self.object_ids[row * self.keys + column] as usize
    }

    /// Mirror / Random mod：把谱面列换到回放实际游玩的列（`order[谱面列]` =
    /// 游玩列，见 `Replay::column_order`）。载入时对谱面做一次，判定、渲染、
    /// 对账都读换列后的谱面——回放键位本身不动（stable 实机行为：MR 只翻谱面
    /// 列，不翻回放键位；RD 用真实回放的按键对账，同样如此）。
    pub fn reorder_columns(&mut self, order: &[usize]) {
        for (row, ids) in self.rows.iter_mut().zip(self.object_ids.chunks_exact_mut(self.keys)) {
            let cells = row.cells.clone();
            let mut original = [0; MAX_KEYS];
            original[..self.keys].copy_from_slice(ids);
            for (source, (cell, &column)) in cells.into_iter().zip(order).enumerate() {
                row.cells[column] = cell;
                ids[column] = original[source];
            }
        }
        for row in &mut self.tail_row {
            let tails = row.clone();
            for (tail, &column) in tails.into_iter().zip(order) {
                row[column] = tail;
            }
        }
    }
}

/// Build note rows from a mania beatmap: taps become NORMAL cells, holds
/// become a HOLDHEAD row at the head time and a HOLDTAIL row at the end
/// time (prelude `NoteData` semantics). Same-column collisions produce
/// additional rows at the same timestamp, preserving chart order.
pub fn note_data(map: &Beatmap) -> Result<NoteData, String> {
    if map.mode != 3 {
        return Err(format!("not a mania chart (mode {})", map.mode));
    }
    let keys = map.circle_size.round() as usize;
    if keys == 0 {
        return Err("circle size decodes to 0 keys".to_string());
    }
    check_keys(keys)?;

    // Keep the chart index on both ends. A stable sort keeps the head
    // before its own tail even when the hold lasts zero milliseconds.
    let mut cells = Vec::with_capacity(map.hit_objects.len() * 2);
    // chart_samples indexes only circles and holds, in this same order.
    let mut id = 0;
    for obj in &map.hit_objects {
        let col = map.column_of(obj) as usize;
        match &obj.kind {
            crate::osu::ObjectKind::Circle { .. } => {
                cells.push((obj.time_ms, id, col, NoteCell::Normal));
            }
            crate::osu::ObjectKind::Hold { end_ms, .. } => {
                cells.push((obj.time_ms, id, col, NoteCell::HoldHead));
                cells.push((*end_ms, id, col, NoteCell::HoldTail));
            }
            // Sliders/spinners are not valid mania objects; ignore rather
            // than fail (some sloppily converted maps contain them).
            _ => continue,
        }
        id += 1;
    }
    cells.sort_by_key(|&(time, id, _, _)| (time, id));

    let mut rows: Vec<NoteRow> = Vec::new();
    let mut tail_row = Vec::new();
    let mut head_rows = vec![None; id];
    let mut max_hold_ms = 0.0f32;
    let mut object_ids = Vec::new();
    for (time, id, col, cell) in cells {
        // Never backfill an earlier row: row order breaks ties between
        // objects when a column occurs twice at the same timestamp.
        if rows.last().is_none_or(|r| r.time != time as f32 || r.cells[col] != NoteCell::Nothing) {
            rows.push(NoteRow {
                time: time as f32,
                cells: vec![NoteCell::Nothing; keys],
            });
            tail_row.push(vec![-1; keys]);
            object_ids.resize(object_ids.len() + keys, 0);
        }
        let ri = rows.len() - 1;
        rows[ri].cells[col] = cell;
        object_ids[ri * keys + col] = id as u32;
        match cell {
            NoteCell::HoldHead => head_rows[id] = Some(ri),
            NoteCell::HoldTail => {
                // A malformed tail before its head stays unpaired.
                if let Some(head) = head_rows[id] {
                    tail_row[head][col] = ri as i32;
                    max_hold_ms = max_hold_ms.max(rows[ri].time - rows[head].time);
                }
            }
            _ => {}
        }
    }
    if rows.is_empty() {
        return Err("chart has no notes".to_string());
    }

    let first_hit = rows.first().map_or(0.0, |r| r.time);
    let last_hit = rows.last().map_or(0.0, |r| r.time);
    Ok(NoteData {
        keys,
        rows,
        object_ids,
        tail_row,
        max_hold_ms,
        barlines: barline_times(&map.timing_points, first_hit, last_hit),
        warning_arrows: warning_arrows(&map.timing_points, first_hit),
        scroll: ScrollModel::build(&map.timing_points, last_hit),
    })
}

// ---------------------------------------------------------------------------
// Replay decoding (prelude OsuReplay.decode + KeyPressReader)
// ---------------------------------------------------------------------------

/// Most columns a replay or Auto play can have: key events hold the pressed
/// columns in a 16-bit mask.
pub const MAX_KEYS: usize = u16::BITS as usize;

/// Refuses a chart whose presses would not fit the mask. Loaders ask before
/// anything is sized by the key count (a broken file can claim any).
pub(crate) fn check_keys(keys: usize) -> Result<(), String> {
    if keys > MAX_KEYS {
        return Err(format!("unsupported key count: {keys}K (at most {MAX_KEYS}K)"));
    }
    Ok(())
}

/// Port of prelude `OsuReplay.decode`: skip the seed marker and read the
/// pressed mask from the **x** field (docs/dev/pitfalls §1).
fn osr_frames(replay: &osr::Replay) -> impl Iterator<Item = (i64, u16)> + '_ {
    let mut time = 0i64;
    replay.frames.iter().filter(|f| f.delta_ms != -12345).map(move |f| {
        time += i64::from(f.delta_ms);
        (time, f.x as u16)
    })
}

/// Deduplicate consecutive masks in recording order, starting at 256 as
/// in prelude `OsuReplay.decode`. Times are absolute chart milliseconds.
pub fn decode_osr_key_events(replay: &osr::Replay) -> Vec<(i64, u16)> {
    let mut last = 256;
    osr_frames(replay).filter(|&(_, mask)| {
        let changed = mask != last;
        last = mask;
        changed
    }).collect()
}

/// Both stable modes need the complete sequence, including unchanged masks.
/// Leading 256 markers position the clock and are not gameplay frames.
pub fn decode_stable_frames(replay: &osr::Replay) -> Vec<(i64, u16)> {
    match replay.native_score_mode() {
        "v1" | "v2" => osr_frames(replay).skip_while(|&(_, mask)| mask == 256).collect(),
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Auto-play key-event generation (port of lazer ManiaAutoGenerator, MIT,
// ppy/osu osu.Game.Rulesets.Mania/Replays/ManiaAutoGenerator.cs)
// ---------------------------------------------------------------------------

/// lazer `ManiaAutoGenerator.RELEASE_DELAY` — a tap holds its key this long
/// before releasing.
const AUTO_RELEASE_DELAY: i64 = 20;

/// Synthetic auto-play key events: (absolute chart ms, pressed-mask
/// snapshot) — the same shape [`decode_osr_key_events`] emits, so
/// [`Processor`] consumes it unchanged. Port of lazer `ManiaAutoGenerator`:
///
/// - tap: keydown @ the note's time, keyup 20 ms later;
/// - LN: keydown @ head, keyup EXACTLY at tail ("hold note releases must
///   be timed exactly"); a zero-length hold releases +1 ms instead;
/// - when the next same-column note falls within the delay window, the
///   keyup moves earlier to cover only 90% of the gap, keeping the next
///   keydown on a clean release.
///
/// Millisecond-domain note: lazer works on doubles, so the 10% gap always
/// exists; here `(gap*0.9) as i64` floors to 0 on a 1 ms jack, so the
/// keyup lands ON the next keydown. The event walk handles that by
/// emitting one snapshot per (time, phase) group with releases before
/// presses — `poll_replay`'s per-event processing then sees a real
/// keydown for the second note.
pub fn auto_key_events(notes: &NoteData) -> Vec<(i64, u16)> {
    // (time, 0 = release / 1 = press, column). Tails are not hits — only
    // Note/HoldNote heads produce keydowns (lazer GetNextObject semantics).
    let mut events: Vec<(i64, u8, usize)> = Vec::new();
    // Back-to-front walk carrying each column's next hit time (lazer's
    // GetNextObject(i) = next object in the SAME column).
    let mut next_hit_t: Vec<Option<i64>> = vec![None; notes.keys];
    for (ri, row) in notes.rows.iter().enumerate().rev() {
        for (k, &cell) in row.cells.iter().enumerate() {
            let is_head = matches!(cell, NoteCell::Normal | NoteCell::HoldHead);
            if !is_head {
                continue;
            }
            let t = row.time as i64;
            events.push((t, 1, k));
            let release = match cell {
                NoteCell::HoldHead => {
                    let tail_ri = notes.tail_row[ri][k];
                    let tail_t =
                        if tail_ri >= 0 { notes.rows[tail_ri as usize].time as i64 } else { t };
                    if tail_t > t {
                        tail_t // exact, never gap-compressed
                    } else {
                        compressed_release(t, 1, next_hit_t[k]) // zero-length hold: +1
                    }
                }
                _ => compressed_release(t, AUTO_RELEASE_DELAY, next_hit_t[k]),
            };
            events.push((release, 0, k));
            next_hit_t[k] = Some(t);
        }
    }
    events.sort_unstable_by_key(|&(t, phase, _)| (t, phase));

    // One snapshot per (time, phase) group — all same-instant releases (or
    // presses) settle into one mask, matching lazer's GroupBy(Time) walk.
    let mut out: Vec<(i64, u16)> = Vec::new();
    let mut mask: u16 = 0;
    let mut last: Option<u16> = None; // the first mask never collapses
    let mut i = 0;
    while i < events.len() {
        let (t, phase) = (events[i].0, events[i].1);
        while i < events.len() && events[i].0 == t && events[i].1 == phase {
            let (_, _, k) = events[i];
            if phase == 0 {
                mask &= !(1 << k);
            } else {
                mask |= 1 << k;
            }
            i += 1;
        }
        if last != Some(mask) {
            out.push((t, mask));
            last = Some(mask);
        }
    }
    out
}

/// lazer `calculateReleaseTime` for taps and zero-length holds (their
/// `GetEndTime()` is the note's own time): `end + delay`, compressed to
/// `end + 90% of the gap` when the next same-column note crowds it. The
/// floored 90% may reach 0 on a 1 ms gap — `max(1)` keeps the keyup at or
/// after `end` (a same-instant release sorts before the next press).
fn compressed_release(end: i64, delay: i64, next_t: Option<i64>) -> i64 {
    match next_t {
        Some(next) if next <= end + delay => {
            end + (((next - end) as f32 * 0.9) as i64).max(1)
        }
        _ => end + delay,
    }
}

#[derive(Debug, Clone)]
pub enum EventInner {
    Hit {
        delta: f32,
        missed: bool,
        /// Scheduled note time on the same chart-relative axis as the event.
        note_time: f32,
    },
    Hold {
        delta: f32,
        missed: bool,
        /// Scheduled LN head on the chart-relative axis, including for misses.
        head_time: f32,
        /// Scheduled tail on the chart-relative axis.
        tail_time: f32,
        /// 按下时刻该 LN 已有掉落史（或已过 head+w50 的未按过头——stable
        /// 的时间驱动掉落等价）——V2 头判的零贡献门；V1 不消费。
        dropped_before: bool,
    },
    Release {
        /// real 轴：rel_ref − tail 的原始值（held 时 = 判定帧 now − tail；
        /// 非 held 时 = 松键/掉落时刻 − tail）——判档见
        /// [`ManiaJudge::ln_tail_grade`]。
        release_delta: f32,
        /// real 轴：**最终** pressTime − head（regrab 覆盖后的头参照；
        /// 未按过时 pressTime = 0）。
        head_ref_delta: f32,
        /// 谱面轴：tail − head − 1（深早按的头参照钉值）。
        ln_len_minus_1: f32,
        /// 判定瞬间仍按住（到期路径 true；松键/掉落路径 false）。
        held: bool,
        /// 曾经掉落（赎回线：300g/300 → 200）。
        dropped: bool,
        /// 判定 = miss（发射点按同一和制公式算好，供 HP 曲线用）。
        missed: bool,
        missed_head: bool,
        /// Scheduled tail on the chart-relative axis.
        tail_time: f32,
    },
    DropHold,
    /// Lazer regrab ends visually after the body has already broken combo.
    RepeatDropHold,
    RegrabHold,
    GhostTap,
    /// A repeated stable drop breaks combo without another grade or HP change.
    ComboBreak,
    /// V1 only. A recorded held poll awards one combo unit, without a grade.
    HoldTick,
}

#[derive(Debug, Clone)]
pub struct GameplayEvent {
    /// Chart time, ms (0 = first note), scaled by rate like prelude.
    pub time: f32,
    pub column: usize,
    /// Tap or hold head row in the played column, including for tails,
    /// ticks and regrabs. A ghost tap has no object.
    pub object_row: Option<usize>,
    pub inner: EventInner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitFlag {
    Nothing,
    HitRequired,
    HitHoldRequired,
    HitAccepted,
    ReleaseRequired,
    ReleaseAccepted,
}

impl HitFlag {
    fn initial(cell: NoteCell) -> Self {
        match cell {
            NoteCell::Normal => Self::HitRequired,
            NoteCell::HoldHead => Self::HitHoldRequired,
            NoteCell::HoldTail => Self::ReleaseRequired,
            NoteCell::Nothing => Self::Nothing,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HoldStateInternal {
    Nothing,
    Holding,
    Dropped,
    Regrabbed,
    MissedHeadDropped,
    MissedHeadRegrabbed,
}

impl HoldStateInternal {
    fn is_dropped(self) -> bool {
        matches!(
            self,
            HoldStateInternal::Dropped
                | HoldStateInternal::Regrabbed
                | HoldStateInternal::MissedHeadDropped
                | HoldStateInternal::MissedHeadRegrabbed
        )
    }
    fn missed_head(self) -> bool {
        matches!(
            self,
            HoldStateInternal::MissedHeadDropped | HoldStateInternal::MissedHeadRegrabbed
        )
    }
}

struct RowState {
    deltas: Vec<f32>,
    status: Vec<HitFlag>,
}

/// 活跃 LN 对象的运行时状态（stable 的 note 字段组合镜像——**对象级**：
/// 同列多个 LN 可并存，press/release/掉落史/渲染 latch 互不污染。
/// 列级单 hold 状态机无法归属重叠超短 LN，不可用）。
#[derive(Debug, Clone)]
struct HoldRuntime {
    /// 头行（对象键）。
    head: usize,
    state: HoldStateInternal,
    /// 最终 pressTime（chart_time 轴；regrab 覆盖；未按过 = None）。
    press: Option<f32>,
    /// 最后松键时刻（chart_time 轴；掉落/判释放时记入）。
    release: Option<f32>,
    /// 渲染 latch（regrab 过又被释放）。
    latched: bool,
}

/// Port of the GameplayEventProcessor state machine (mania pathway),
/// including KeyPressReader's frame expansion and HitMechanics.osu_mania
/// note priority.
pub struct Processor {
    judge: ManiaJudge,
    notes: NoteData,
    rate: f32,
    first_note: f32,
    /// 窗口族：V1 = 经典链路；ScoreV2 = 尾误差 ÷1.5 判定、
    /// 无头尾合并/无赎回（stable ScoreV2 mod 的 mania 语义）。
    set: WindowSet,

    // Scaled windows (chart-axis ms).
    early_note_scaled: f32,
    late_note_scaled: f32,
    release_early_scaled: f32,
    ln_expiry_scaled: f32,

    rows_t: Vec<f32>,
    rows: Vec<RowState>,
    /// 活跃 LN 对象表（per column，按 head 行升序）——对象级状态机。
    holds: Vec<Vec<HoldRuntime>>,
    /// 尾行 → 头行反查（行×列；`note_data.tail_row` 的镜像）。
    tail_head: Vec<Vec<Option<usize>>>,
    expired_index: usize,
    ln_expired_index: usize,
    pressed: Vec<bool>,
    /// Rows+columns that expired unhit (missed) — the renderer keeps these
    /// visible (they fall past the line), unlike hit notes which vanish.
    missed: std::collections::HashSet<(usize, usize)>,

    key_events: Vec<(f32, u16)>, // chart-time (scaled), mask
    key_event_pos: usize,

    /// Per-column chart time of the last REAL hit (tap / hold head /
    /// accepted tail release) on the `update` axis — the lightingN flash
    /// driver. Misses (expiry auto-accepts, forced drops, overholds) never
    /// stamp it. Backward seeks rebuild these times by replaying from the start.
    last_hit: Vec<Option<f32>>,
    /// Per-column edges driving the light fades (same axis/rebuild rules
    /// as `last_hit`): hold start (head hit or re-grab — lazer restarts
    /// the lightingL animation and fades in on both), hold release (clean
    /// release, drop, forced kill), key release (stage-light fade/squash).
    hold_start: Vec<Option<f32>>,
    hold_release: Vec<Option<f32>>,
    key_release: Vec<Option<f32>>,

    /// All gameplay events, in the order they were generated.
    pub events: Vec<GameplayEvent>,
    // Only the session prepass records the input gate for each event.
    event_gates: Option<(f32, Vec<f32>)>,

    v1: Option<Box<v1::Engine>>,
    v2: Option<Box<v2::Engine>>,
}

impl Processor {
    /// `key_events`: key events in absolute chart milliseconds,
    /// UNSCALED — `.osr` frame timestamps live on the audio/chart axis.
    /// `rate` scales the *windows* (acceptance in chart axis) and divides
    /// the stored deltas: stable measures the player's timing error in the
    /// wall-clock axis, so a DT replay's chart-axis delta is judged as
    /// `delta / 1.5` against the OD windows.
    pub fn new(judge: ManiaJudge, notes: NoteData, rate: f32, key_events: &[(i64, u16)]) -> Self {
        Self::new_with_frames(judge, notes, rate, key_events, &[])
    }

    /// Supply original stable frames alongside the key edges when available.
    pub fn new_with_frames(
        mut judge: ManiaJudge,
        notes: NoteData,
        rate: f32,
        key_events: &[(i64, u16)],
        frames: &[(i64, u16)],
    ) -> Self {
        // 会话 rate 注入：窗口整数化（stable `(int)(公式×mode×rate)`）在
        // 此落定——界自 set_rate 起即**谱面轴值**（含 rate），下方字段
        // 不二次乘。
        judge.set_rate(rate);
        let judge_set = judge.set;
        let first_note = notes.rows[0].time;
        let first_note_ms = first_note as i64;
        let (note_early, note_late) = judge.note_windows();
        let (release_early, release_late) = judge.release_windows();
        let ln_expiry_scaled = release_late.max(note_late);
        let v1 = (judge_set == WindowSet::V1)
            .then(|| Box::new(v1::Engine::new(&judge, &notes, key_events, frames)));
        let v2 = (judge_set == WindowSet::ScoreV2)
            .then(|| Box::new(v2::Engine::new(&judge, &notes, key_events, frames)));

        let rows_t: Vec<f32> = notes.rows.iter().map(|r| r.time).collect();
        let rows: Vec<RowState> = notes
            .rows
            .iter()
            .map(|row| RowState {
                deltas: vec![note_late; notes.keys],
                status: row.cells.iter().copied().map(HitFlag::initial).collect(),
            })
            .collect();

        let key_events = if judge_set == WindowSet::Lazer {
            key_events.iter().map(|&(t, mask)| (t as f32 - first_note_ms as f32, mask)).collect()
        } else {
            Vec::new()
        };

        // 尾行 → 头行反查（由 note_data.tail_row 反推，保证与行配对一致）。
        let mut tail_head: Vec<Vec<Option<usize>>> = vec![vec![None; notes.keys]; rows_t.len()];
        for (ri, row) in notes.tail_row.iter().enumerate() {
            for (k, t) in row.iter().enumerate() {
                if *t >= 0 {
                    tail_head[*t as usize][k] = Some(ri);
                }
            }
        }

        let keys = notes.keys;
        Processor {
            judge,
            notes,
            rate,
            first_note,
            set: judge_set,
            early_note_scaled: note_early,
            late_note_scaled: note_late,
            release_early_scaled: release_early,
            ln_expiry_scaled,
            rows_t,
            rows,
            holds: vec![Vec::new(); keys],
            tail_head,
            expired_index: 0,
            ln_expired_index: 0,
            pressed: vec![false; keys],
            missed: std::collections::HashSet::new(),
            key_events,
            key_event_pos: 0,
            last_hit: vec![None; keys],
            hold_start: vec![None; keys],
            hold_release: vec![None; keys],
            key_release: vec![None; keys],
            events: Vec::new(),
            event_gates: None,
            v1,
            v2,
        }
    }

    /// Rewind the same V2 replay in place, keeping its frame schedule and buffers.
    /// Other rulesets still require a fresh processor.
    pub(crate) fn reset_v2(&mut self) -> bool {
        let Some(engine) = self.v2.as_mut() else { return false };
        engine.reset();
        for (state, row) in self.rows.iter_mut().zip(&self.notes.rows) {
            state.deltas.fill(self.late_note_scaled);
            for (flag, &cell) in state.status.iter_mut().zip(&row.cells) {
                *flag = HitFlag::initial(cell);
            }
        }
        for col in &mut self.holds {
            col.clear();
        }
        self.expired_index = 0;
        self.ln_expired_index = 0;
        self.key_event_pos = 0;
        self.pressed.fill(false);
        self.missed.clear();
        self.last_hit.fill(None);
        self.hold_start.fill(None);
        self.hold_release.fill(None);
        self.key_release.fill(None);
        self.events.clear();
        true
    }

    /// The exact input prefix consumed by the current ruleset. A recorded
    /// poll can block a later key change with an earlier timestamp.
    pub fn pressed_mask(&self) -> u16 {
        self.pressed.iter().enumerate().fold(0, |mask, (k, &down)| {
            mask | (u16::from(down) << k)
        })
    }

    /// Per-column elapsed ms since the lighting-relevant edges, on the same
    /// axis as [`Processor::update`]'s chart_time:
    /// `(since hold start, since hold release, since key release)` —
    /// `f32::MAX` = that edge never fired. Consumers: lightingL's fade-in
    /// and frame clock (hold start; a re-grab restarts both, matching
    /// lazer's ClearTransforms + GotoFrame(0)), its fade-out (hold
    /// release), and the stage-light fade/squash (key release).
    pub fn light_fx_elapsed(&self, now: f32) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
        let since = |t: &Option<f32>| t.map_or(f32::MAX, |t| now - t);
        (
            self.hold_start.iter().map(since).collect(),
            self.hold_release.iter().map(since).collect(),
            self.key_release.iter().map(since).collect(),
        )
    }

    /// Per-column elapsed ms since the last real hit, on the same axis as
    /// [`Processor::update`]'s chart_time. `None` = this column never hit.
    pub fn hit_elapsed(&self, now: f32) -> Vec<Option<f32>> {
        self.last_hit.iter().map(|t| t.map(|t| now - t)).collect()
    }

    pub fn judge(&self) -> &ManiaJudge {
        &self.judge
    }

    /// Rows+columns whose tap/head was accepted by a KEY PRESS (真正击中)
    /// — the renderer hides these notes. Missed (expired) notes stay
    /// visible, matching stable.
    pub fn accepted_notes(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (i, row) in self.rows.iter().enumerate() {
            for (k, st) in row.status.iter().enumerate() {
                if *st == HitFlag::HitAccepted
                    && !self.missed.contains(&(i, k))
                    && matches!(
                        self.notes.rows[i].cells[k],
                        NoteCell::Normal | NoteCell::HoldHead
                    )
                {
                    out.push((i, k));
                }
            }
        }
        out
    }

    /// The chart time the processor axis starts at (event times are
    /// relative to it).
    pub fn first_note(&self) -> f32 {
        self.first_note
    }

    /// The late window a tap or head misses after (chart axis).
    pub fn late_note_window(&self) -> f32 {
        self.late_note_scaled
    }

    /// All four render-facing state sets in one pass, restricted to rows
    /// the renderer will visit (`start_row..end_row` — see
    /// `NoteData::first_visible_row` / `NoteData::visible_end_row` over in
    /// render). The renderer only ever queries these sets for rows inside
    /// that range, so restricting the output is semantics-preserving; a
    /// full-chart walk per frame with four fresh HashSets would dominate the
    /// per-frame cost on high-object-count charts (thousands of rows scanned
    /// every single frame).
    ///
    /// Semantics (per-method docs preserved): `hidden` = head/tap hit and
    /// not missed; `held` = Holding; `reheld` = Regrabbed |
    /// MissedHeadRegrabbed (head never returns); `dropped` = Dropped, or
    /// MissedHeadDropped whose column latched a re-grab (plain-miss heads
    /// stay visible: the two paths land in the same
    /// state with opposite looks).
    pub fn render_sets(
        &self,
        now_rel: f32,
        start_row: usize,
        end_row: usize,
        hidden: &mut std::collections::HashSet<(usize, usize)>,
        held: &mut std::collections::HashSet<(usize, usize)>,
        reheld: &mut std::collections::HashSet<(usize, usize)>,
        dropped: &mut std::collections::HashSet<(usize, usize)>,
        missed: &mut std::collections::HashSet<(usize, usize)>,
    ) {
        hidden.clear();
        held.clear();
        reheld.clear();
        dropped.clear();
        missed.clear();
        let end = end_row.min(self.notes.rows.len());
        for i in start_row..end {
            // miss 灰化：该行 own-window miss 时刻（处理器轴）——
            // stable 在各自晚窗到期即判 miss/变灰，早于共享窗的强制收场。
            let miss_moment = self.rows_t[i] - self.first_note + self.late_note_scaled;
            let past = now_rel >= miss_moment;
            for k in 0..self.notes.keys {
                let is_cap = matches!(
                    self.notes.rows[i].cells[k],
                    NoteCell::Normal | NoteCell::HoldHead
                );
                if self.rows[i].status[k] == HitFlag::HitAccepted
                    && !self.missed.contains(&(i, k))
                    && is_cap
                {
                    hidden.insert((i, k));
                }
                // 视觉 miss 集合（渲染灰化依据，勿与 formal self.missed 混）：
                // - caps：未命中（hidden 排除命中与 held 头）且已过各自晚窗；
                // - HoldTail：防御位——judge 尾件只走 ReleaseAccepted/
                //   ReleaseRequired，永不入 formal missed（推晚/漏松的灰化由
                //   head_missed/dropped 承载），此支恒假；overhold 不入 formal
                //   missed → 钉线尾不灰（track-closing 语义保持）。
                if is_cap {
                    if past && !hidden.contains(&(i, k)) {
                        missed.insert((i, k));
                    }
                } else if self.missed.contains(&(i, k)) {
                    missed.insert((i, k));
                }
            }
        }
        for (k, col) in self.holds.iter().enumerate() {
            for rt in col {
                if rt.head < start_row || rt.head >= end {
                    continue;
                }
                let key = (rt.head, k);
                match rt.state {
                    HoldStateInternal::Holding => {
                        held.insert(key);
                    }
                    HoldStateInternal::Regrabbed | HoldStateInternal::MissedHeadRegrabbed => {
                        reheld.insert(key);
                    }
                    HoldStateInternal::Dropped => {
                        dropped.insert(key);
                    }
                    HoldStateInternal::MissedHeadDropped if rt.latched => {
                        dropped.insert(key);
                    }
                    _ => {}
                }
            }
        }
    }

    pub(crate) fn track_event_gates(&mut self) {
        debug_assert!(self.events.is_empty());
        self.event_gates = Some((f32::NEG_INFINITY, Vec::new()));
    }

    // Even a poll without a judgement gates subsequent backwards frames.
    fn record_gate(&mut self, time: f32) {
        if let Some((gate, gates)) = &mut self.event_gates {
            *gate = gate.max(time);
            gates.resize(self.events.len(), *gate);
        }
    }

    pub(crate) fn into_timed_events(self) -> (Vec<GameplayEvent>, Vec<f32>) {
        let (_, gates) = self.event_gates.expect("session prepass");
        debug_assert_eq!(gates.len(), self.events.len());
        (self.events, gates)
    }

    /// Process the entire replay: all key events, then all expirations.
    pub fn process_entire(&mut self) {
        self.update(f32::INFINITY);
    }

    /// Process all key events and expirations up to `chart_time` (ms).
    pub fn update(&mut self, chart_time: f32) {
        if let Some(mut engine) = self.v1.take() {
            engine.update(self, chart_time);
            self.v1 = Some(engine);
            return;
        }
        if let Some(mut engine) = self.v2.take() {
            engine.update(self, chart_time);
            self.v2 = Some(engine);
            return;
        }
        while let Some(&(time, mask)) = self.key_events.get(self.key_event_pos) {
            if time > chart_time {
                break;
            }
            self.key_event_pos += 1;
            for k in 0..self.notes.keys {
                let down = mask & (1 << k) != 0;
                if self.pressed[k] == down {
                    continue;
                }
                self.lazer_expire(time);
                if down {
                    self.lazer_press(time, k);
                } else {
                    self.key_up(time, k);
                }
                self.record_gate(time);
            }
            self.record_gate(time);
            for (k, pressed) in self.pressed.iter_mut().enumerate() {
                *pressed = mask & (1 << k) != 0;
            }
        }
        self.lazer_expire(chart_time);
    }

    fn key_up(&mut self, chart_time: f32, k: usize) {
        // Every release edge drives the stage-light fade, whether or not a
        // hold was involved.
        self.key_release[k] = Some(chart_time);
        let now = self.first_note + chart_time;

        // 判该列**所有** held 对象（stable 的对象遍历 :899-911——重叠 LN
        // 的松键可同时结算多个）。
        let heads: Vec<usize> = self.holds[k]
            .iter()
            .filter(|h| {
                matches!(
                    h.state,
                    HoldStateInternal::Holding
                        | HoldStateInternal::Regrabbed
                        | HoldStateInternal::MissedHeadRegrabbed
                )
            })
            .map(|h| h.head)
            .collect();
        for head in heads {
            self.release_or_drop(chart_time, k, head, now);
        }
    }

    /// Both V1 and lazer allow a dropped hold to be grabbed again.
    fn release_or_drop(&mut self, chart_time: f32, k: usize, head: usize, now: f32) {
        let Some(tail) = self.tail_of(k, head) else {
            // 孤儿头（无尾；配对残缺的防御）：直接关对象。
            self.close_hold(k, head);
            return;
        };
        if self.rows[tail].status[k] != HitFlag::ReleaseRequired {
            self.close_hold(k, head);
            return;
        }
        if now < self.rows_t[tail] + self.release_early_scaled {
            // Lazer source (MIT, 2026.1117.0-lazer):
            // osu.Game.Rulesets.Mania/Objects/Drawables/DrawableHoldNoteBody.cs
            // TriggerResult judges the body only once, independently of the head.
            let lazer = self.set == WindowSet::Lazer;
            let rt = self.open_hold(k, head);
            let repeated = lazer && rt.release.is_some();
            rt.release = Some(chart_time);
            rt.state = if rt.state.missed_head() {
                rt.latched = true;
                HoldStateInternal::MissedHeadDropped
            } else {
                HoldStateInternal::Dropped
            };
            self.hold_release[k] = Some(chart_time);
            self.events.push(GameplayEvent {
                time: chart_time,
                column: k,
                object_row: Some(head),
                inner: if repeated { EventInner::RepeatDropHold } else { EventInner::DropHold },
            });
            return;
        }
        // 判尾。
        let (st_dropped, st_missed_head) = self
            .hold(k, head)
            .map(|h| (h.state.is_dropped(), h.state.missed_head()))
            .unwrap_or((false, false));
        let head_ref = self.ln_head_ref(k, head);
        let len = self.rows_t[tail] - self.rows_t[head] - 1.0;
        let rd = (now - self.rows_t[tail]) / self.rate;
        let grade = if self.set == WindowSet::Lazer {
            self.judge.lazer_release_grade(self.rows_t[tail] - self.first_note, k, rd, st_dropped || st_missed_head)
        } else {
            self.judge.ln_tail_grade(head_ref, rd, len, false, st_dropped)
        };
        self.rows[tail].status[k] = HitFlag::ReleaseAccepted;
        self.rows[tail].deltas[k] = rd;
        self.hold_release[k] = Some(chart_time);
        if grade != DEFAULT_JUDGEMENT {
            // 尾命中 = 真实命中（lightingN 闪）。
            self.last_hit[k] = Some(chart_time);
        }
        self.events.push(GameplayEvent {
            time: chart_time,
            column: k,
            object_row: Some(head),
            inner: EventInner::Release {
                release_delta: rd,
                head_ref_delta: head_ref,
                ln_len_minus_1: len,
                held: false,
                dropped: st_dropped,
                missed: grade == DEFAULT_JUDGEMENT,
                missed_head: st_missed_head,
                tail_time: self.rows_t[tail] - self.first_note,
            },
        });
        self.close_hold(k, head);
    }


    // ---- 对象级 hold 状态机 helpers（stable note 字段的组合镜像）----

    /// 找 (列, 头行) 的对象。
    fn hold(&self, k: usize, head: usize) -> Option<&HoldRuntime> {
        self.holds[k].iter().find(|h| h.head == head)
    }

    /// 创建（若不存在）并取对象（按 head 升序插入）。
    fn open_hold(&mut self, k: usize, head: usize) -> &mut HoldRuntime {
        if !self.holds[k].iter().any(|h| h.head == head) {
            let pos = self.holds[k]
                .iter()
                .position(|h| h.head > head)
                .unwrap_or(self.holds[k].len());
            self.holds[k].insert(
                pos,
                HoldRuntime {
                    head,
                    state: HoldStateInternal::Nothing,
                    press: None,
                    release: None,
                    latched: false,
                },
            );
        }
        self.holds[k]
            .iter_mut()
            .find(|h| h.head == head)
            .expect("open_hold inserted")
    }

    /// 关闭对象（尾结算 / 强杀）。
    fn close_hold(&mut self, k: usize, head: usize) {
        self.holds[k].retain(|h| h.head != head);
    }

    /// 头行 → 尾行（`note_data` 配对；None = 无尾/孤儿）。
    fn tail_of(&self, k: usize, head: usize) -> Option<usize> {
        let t = self.notes.tail_row[head][k];
        (t >= 0).then_some(t as usize)
    }

    /// 尾行 → 头行。
    fn head_of(&self, k: usize, tail: usize) -> Option<usize> {
        self.tail_head[tail][k]
    }

    fn ln_head_ref(&self, k: usize, head_index: usize) -> f32 {
        let press_abs = self
            .hold(k, head_index)
            .and_then(|h| h.press)
            .map(|t| self.first_note + t)
            .unwrap_or(0.0);
        (press_abs - self.rows_t[head_index]) / self.rate
    }

    /// A held tail uses the actual poll, including any overshoot.
    fn settle_tail_expired(
        &mut self,
        chart_time: f32,
        k: usize,
        head: usize,
        tail: usize,
    ) {
        if self.rows[tail].status[k] != HitFlag::ReleaseRequired {
            return; // 已结算（重复调用）：幂等守卫。
        }
        let (held, st_dropped, st_missed_head) = self
            .hold(k, head)
            .map(|h| {
                (
                    matches!(
                        h.state,
                        HoldStateInternal::Holding
                            | HoldStateInternal::Regrabbed
                            | HoldStateInternal::MissedHeadRegrabbed
                    ),
                    h.state.is_dropped(),
                    h.state.missed_head(),
                )
            })
            .unwrap_or((false, false, false));
        let rd_chart = if held {
            self.first_note + chart_time - self.rows_t[tail]
        } else {
            let release_abs = self
                .hold(k, head)
                .and_then(|h| h.release)
                .map(|t| self.first_note + t)
                .unwrap_or(0.0);
            release_abs - self.rows_t[tail]
        };
        let head_ref = self.ln_head_ref(k, head);
        let len = self.rows_t[tail] - self.rows_t[head] - 1.0;
        let rd = rd_chart / self.rate;
        let grade = if self.set == WindowSet::Lazer {
            DEFAULT_JUDGEMENT
        } else {
            self.judge.ln_tail_grade(head_ref, rd, len, held, st_dropped)
        };
        self.rows[tail].deltas[k] = rd;
        self.rows[tail].status[k] = HitFlag::ReleaseAccepted;
        // 强制收场打点（否则 lightingL 的 120ms 淡出变瞬灭）。
        self.hold_release[k] = Some(chart_time);
        self.events.push(GameplayEvent {
            time: chart_time,
            column: k,
            object_row: Some(head),
            inner: EventInner::Release {
                release_delta: rd,
                head_ref_delta: head_ref,
                ln_len_minus_1: len,
                held,
                dropped: st_dropped,
                missed: grade == DEFAULT_JUDGEMENT,
                missed_head: st_missed_head,
                tail_time: self.rows_t[tail] - self.first_note,
            },
        });
        self.close_hold(k, head);
    }
}
