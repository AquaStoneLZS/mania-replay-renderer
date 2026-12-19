//! Stable osu!mania judgement — B5.
//!
//! Port of YAVSRG prelude (F#, MIT):
//! - `Gameplay/Rulesets/osu!mania.fs` — hit windows + LN windows
//! - `Gameplay/Scoring/GameplayEventProcessor.fs` — the input→note state
//!   machine (mania pathway only)
//! - `Gameplay/Scoring/HitMechanics.fs` — `osu_mania` note priority
//! - `Gameplay/Scoring/OsuHolds.fs` — LN release judgement
//! - `Gameplay/Replays/KeyPressReader.fs` — replay frame → key events
//!
//! Every odd corner is copied verbatim — the 1ms-shorter late windows, the
//! +0.5ms clipping, the LN head/tail combining — because those ARE stable's
//! observable behaviour. Parity against real replays is proven in
//! `tests/judge.rs` (fixture replays judged to the exact counts stored in
//! their `.osr` headers).
//!
//! Time model (matches prelude): windows are chart-time milliseconds
//! (f32); the processor scales windows and replay event times by `rate`,
//! so a DT replay (rate 1.5) is judged on the chart timeline. Deltas kept
//! on events are chart-time ms (unscaled).

use crate::osr;
use crate::osu::Beatmap;

mod v2;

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

impl WindowMode {
    fn apply(self, window: f32) -> f32 {
        match self {
            WindowMode::Easy => window * 1.4,
            WindowMode::NoMod => window,
            WindowMode::HardRock => window / 1.4,
        }
    }
}

/// 判定窗口族（批次四·多记分体系）：V1 = 经典 stable 窗口（前述 prelude
/// 移植逐字节不动）；ScoreV2 = stable 的 ScoreV2 mod 窗口（三锚双段线性、
/// mod 缩放后 **(int) 截断**——V1 是 floor+0.5；其余五窗与 V1 同式）。
/// V2/V3(lazer) 共用本族窗口公式（lazer mania 默认窗与 V2 同值）。
/// - `ScoreV2` = stable 回放：判定走逐帧引擎（[`v2`] 子模块，stable 取证
///   2026-11-20）；窗口按 stable `(int)(公式 × mod)` 的 f64 链精确整数化，
///   提前按键的 miss 闸**不随 mod/rate 缩放**。
/// - `Lazer` = lazer 回放：保持批次四的 V2 分支原样（窗口与判定链不动）。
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
    /// 减一——即"晚窗短 1ms"的怪规则落在整数域；旧实现在 floor+0.5 域减
    /// 一，DT 下产生 1ms 级偏差）。判定比较（Processor，谱面域）与事件
    /// 判档（real 域 delta ÷rate 还原后）共用本表。
    windows: [(f32, f32); 6],
    /// 公式原值（mode/rate 缩放前；[300g,300,200,100,50,miss]）——
    /// [`Self::set_rate`] 重算 `windows` 的原料。
    formulas: [f32; 6],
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

    /// `create` + 窗口族选择（批次四）。窗口先按 rate=1 生成——会话 rate
    /// 由 [`Self::set_rate`] 注入重算（判定与判档统一走 stable 整数域链）。
    pub fn create_with(
        od: f32,
        mode: WindowMode,
        set: WindowSet,
    ) -> Result<ManiaJudge, String> {
        let od = (od * 10.0).round() / 10.0;
        if !(0.0..=10.0).contains(&od) {
            return Err(format!("overall difficulty must be 0..10, was {od}"));
        }
        // 公式原值（mode/rate 缩放前）：V1 = classic 公式；V2 = 三锚
        // (od0, od5, od10) 双段线性（实机取证 2026-10-10）。
        let formulas: [f32; 6] = match set {
            WindowSet::V1 => [
                16.0,
                64.0 - 3.0 * od,
                97.0 - 3.0 * od,
                127.0 - 3.0 * od,
                151.0 - 3.0 * od,
                188.0 - 3.0 * od,
            ],
            WindowSet::ScoreV2 | WindowSet::Lazer => {
                let raw_at = |a: f32, b: f32, c: f32| -> f32 {
                    if od <= 5.0 {
                        b - (b - a) * (5.0 - od) / 5.0
                    } else {
                        b + (c - b) * (od - 5.0) / 5.0
                    }
                };
                [
                    raw_at(22.4, 19.4, 13.9),
                    raw_at(64.0, 49.0, 34.0),
                    raw_at(97.0, 82.0, 67.0),
                    raw_at(127.0, 112.0, 97.0),
                    raw_at(151.0, 136.0, 121.0),
                    raw_at(188.0, 173.0, 158.0),
                ]
            }
        };
        let mut judge = ManiaJudge {
            windows: [(0.0, 0.0); 6],
            formulas,
            rate: 1.0,
            ln_int: [0.0; 5],
            note_early: 0.0,
            note_late: 0.0,
            release_early: 0.0,
            release_late: 0.0,
            od,
            mode,
            set,
        };
        judge.set_rate(1.0);
        Ok(judge)
    }

    /// 注入会话 rate 并按 stable 整数域链重算**谱面轴**窗口：
    /// `w = (int)(公式 × mode缩放 × rate)`；100/50/miss 的 late 界 =
    /// `w_ok − 1`（减一在**整数域**——旧实现落在 floor+0.5 域，DT 下产生
    /// 1ms 级偏差）。search/acceptance 界同源（miss 窗 / `w_ok − 1`）。
    /// LN 尾判的和制窗（`ln_int`）同走整数域；`windows` 供判定比较与
    /// 事件判档共用（判档侧 real delta 由 [`Self::ms_to_judgement`] 换算
    /// 回谱面轴）。
    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate;
        // stable 的 mod 缩放链（stable 取证 2026-11-20）：公式值进 double，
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
                // 后再进 double 链（HR/EZ 回放语料对账；全程 f32 在 OD 7.6
                // HR 下 200/miss 窗各差 1）。
                let n = (10.0f32 - self.od).clamp(0.0, 10.0);
                let f = |base: f32| scaled(f64::from(base + 3.0 * n));
                let w = [scaled(16.0), f(34.0), f(67.0), f(97.0), f(121.0), f(158.0)];
                (w, w[5])
            }
            WindowSet::ScoreV2 => {
                // stable ScoreV2：三锚插值在 double 上做；miss 闸直接 (int)
                // 插值，**不经 mod 缩放**（HT/DT+V2 回放语料 22/22 逐档一致，
                // 缩放口径 0/22）。
                let od = f64::from(self.od);
                let at = |a: f64, b: f64, c: f64| -> f64 {
                    if od > 5.0 {
                        b + (c - b) * (od - 5.0) / 5.0
                    } else if od < 5.0 {
                        b - (b - a) * (5.0 - od) / 5.0
                    } else {
                        b
                    }
                };
                let w = [
                    scaled(at(22.4, 19.4, 13.9)),
                    scaled(at(64.0, 49.0, 34.0)),
                    scaled(at(97.0, 82.0, 67.0)),
                    scaled(at(127.0, 112.0, 97.0)),
                    scaled(at(151.0, 136.0, 121.0)),
                    scaled(at(188.0, 173.0, 158.0)),
                ];
                (w, at(188.0, 173.0, 158.0) as i64 as f32)
            }
            WindowSet::Lazer => {
                // 批次四原链（f32），保持不动。
                let wi = |f: f32| -> f32 { (self.mode.apply(f) * rate).floor() };
                let w = self.formulas.map(wi);
                (w, w[5])
            }
        };
        self.windows = [
            (-wp, wp),
            (-wg, wg),
            (-wgo, wgo),
            (-wok, wok - 1.0),
            // 50 档只在早按侧可达（[−meh, −ok)）；晚侧与 100 共享 w_ok−1
            // 界 = stable 的 +100 过期截止。曾据"正常游玩无 tap-50"的
            // 推演死档化本档，被对账当场证伪（hehehe stable 真值 50×21），
            // 回滚。推演必须过对账（pitfalls §15）。
            (-wmeh, wok - 1.0),
            (-wmiss, wok - 1.0),
        ];
        // LN 和制窗（完整值，无晚界减一——LN 判档直比，到期闸另界）。
        self.ln_int = [wp, wg, wgo, wok, wmeh];
        self.note_early = -gate;
        self.note_late = wok - 1.0;
        match self.set {
            WindowSet::V1 => {
                // LN 释放的搜索/接受界（谱面轴整数域）：从 head 起搜索
                // 尾行的下界（`now − miss 窗`）；更早的松键按掉落处理。
                self.release_early = -wmiss;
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
    /// = 到期闸抢先，不是窗口本身减一（stable 取证 2026-10-11）。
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

    /// 判档单源（批次四）：事件 delta（chart 轴 ms）→ 判定档。V1 直比；
    /// ScoreV2 的**尾**判定 = 误差 ÷1.5 后比同表六窗（stable 尾慢判，
    /// 实机取证 2026-10-10）——`tail` 由事件类型决定（Release = 尾）。
    /// 渲染侧判定弹出、hub 计分、Processor 决策统一走此处。
    pub fn tier_of(&self, delta_chart: f32, tail: bool) -> usize {
        let d = if tail && self.set != WindowSet::V1 {
            delta_chart / 1.5
        } else {
            delta_chart
        };
        self.ms_to_judgement(d)
    }

    /// stable ScoreV2 的档梯（stable 取证 2026-11-20）：`err ≤ w` 对称直比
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

    /// LN 尾判 —— stable 的原式和制（stable 取证 2026-10-11；判定正文
    /// 逐行复刻，替代此前的 prelude 均值制 + R2'/R3 拟合规则）：
    ///
    /// ```text
    /// num2 = pressTime < head − w50 ? (tail−1)   // 深早按：头参照钉到尾−1
    ///      : pressTime ≥ head ? pressTime : head + (head − pressTime)  // 镜像
    /// num3 = held ? now : (releaseTime ≤ tail ? releaseTime : 镜像)
    /// num4 = |num2 − head|;  num5 = |num3 − tail|;  num6 = num4 + num5
    /// num3 < tail − w50                                → miss
    /// num4 ≤ 1.2·w300g ∧ num6 ≤ 2.4·w300g              → 300g
    /// num4 ≤ 1.1·w300  ∧ num6 ≤ 2.2·w300               → 300
    /// num4 ≤ w200      ∧ num6 ≤ 2·w200                 → 200
    /// num4 ≤ w100      ∧ num6 ≤ 2·w100                 → 100
    /// else                                             → 50
    /// grade > 200判定 ∧ 曾掉落                          → 200（赎回线）
    /// ```
    ///
    /// 镜像两次在 |·| 下不改变 num4/num5（只影响 miss 闸的符号），实现上
    /// 已折叠：miss 闸 ⇔ 非 held 且 |rd| > w50。到期按住（held）时
    /// num3 = now（判定帧）——档梯照常走（头准 → 200/100，头偏 → 50）；
    /// 深早按的头不打回 miss，只钉 num4 = LN 长 − 1 → 50 封顶。
    ///
    /// 参数：`head_ref_delta` = 最终 pressTime − head（regrab 覆盖后；
    /// 未按过时 pressTime = 0）、`release_delta` = num3 − tail 的原始值
    /// （held 到期 = 计划到期偏移）、`ln_len_minus_1` = tail − head − 1
    /// （谱面轴）、`held` = 判定瞬间仍按住、`dropped` = 曾掉落（含头未判
    /// 后重抓的 MissedHead* 态——赎回线对"头滑过再救回"的 LN 同样生效）。
    /// `head_ref_delta`/`release_delta` 为 real 轴（事件存储轴），
    /// `ln_len_minus_1` 为谱面轴；内部一律还原谱面轴整数域比较。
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

        // 前置 miss 闸：num3 < tail − w50。非 held 时镜像折叠为
        // |rd| > w50（晚松超 50 窗 / 掉落后到期）。本实现中 held 只出现在
        // 到期路径（判定帧 now ≥ tail + 100 窗 > tail + w50），恒不触发。
        if !held && rd.abs() > w50 {
            return DEFAULT_JUDGEMENT;
        }
        // 深早按（超 50 窗）：头参照钉到 tail−1——num4 = LN 长 − 1（谱面轴；
        // 零长 LN 会给出 -1，但该形态在 note_data 已塌缩为单行，不可达）。
        let num4 = if hr < -w50 {
            ln_len_minus_1
        } else {
            hr.abs()
        };
        let num6 = num4 + rd.abs();
        let grade = if num4 <= w300g * 1.2 && num6 <= w300g * 2.4 {
            0
        } else if num4 <= w300 * 1.1 && num6 <= w300 * 2.2 {
            1
        } else if num4 <= w200 && num6 <= w200 * 2.0 {
            2
        } else if num4 <= w100 && num6 <= w100 * 2.0 {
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
                // V1：LN 头不单独成判定（None，判定由尾的合并事件携带）。
                // Lazer：头 = 独立计分判定——仅"首次按下且无掉落史"给档；
                // 头到期/掉落后重抓/头滑过后的按下 → 零贡献（不给判定）。
                if self.set == WindowSet::Lazer {
                    if *missed || *dropped_before {
                        None
                    } else {
                        Some(self.tier_of(*delta, false))
                    }
                } else {
                    None
                }
            }
            EventInner::Release {
                release_delta,
                head_ref_delta,
                ln_len_minus_1,
                held,
                dropped,
                missed,
                ..
            } => {
                let judgement = if self.set == WindowSet::Lazer {
                    // Lazer：missed 标志即"尾 miss"（Processor 判定）；否则尾
                    // 误差 ÷1.5 比六窗（到期未释放的 50 档由 Processor 的
                    // 到期时刻误差值自然落在 50 带）。
                    if *missed {
                        DEFAULT_JUDGEMENT
                    } else {
                        self.tier_of(*release_delta, true)
                    }
                } else {
                    // V1：stable 和制单源（发射点填的 missed 只是同公式的
                    // 快照；判档一律现算，勿信字段）。
                    self.ln_tail_grade(*head_ref_delta, *release_delta, *ln_len_minus_1, *held, *dropped)
                };
                Some(judgement)
            }
            EventInner::DropHold
            | EventInner::RegrabHold
            | EventInner::GhostTap
            | EventInner::ComboBreak => None,
        }
    }

    /// stable ScoreV2 的事件 → 判定（逐帧引擎发射的事件；stable 取证
    /// 2026-11-20）：tap/头 = `|按下 − note|` 档梯（未按 = miss）；尾 =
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
            | EventInner::RegrabHold
            | EventInner::GhostTap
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
/// (user frame-series 2345-2440: notes surface from BELOW the judgement
/// line and drift UP through it; surfacing lead time ∝ 1/multiplier —
/// note3 ~2250ms @m≈0.4, note5/6 ~125ms @m≈4 — i.e. speed ∝ multiplier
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
/// render. stable mania semantics (memory §14; wiki + four generations of
/// forum archaeology + lazer source, three-way agreed): each red line
/// (uninherited timing point) opens a NEW segment and RESETS the
/// green-line multiplier to 1.0; segment speed ∝ base × (segment BPM /
/// primary BPM) × green multiplier, where "primary BPM" is the
/// duration-weighted most-common beat length. Primary is a display /
/// normalisation convention (NOT part of the engine formula) — dividing
/// by it only absorbs the constant the player's scroll-speed setting
/// carries, and makes uniform-BPM charts (segment BPM == primary) reduce
/// exactly to the old constant-speed model.
///
/// NOT clamped (user decision 2026-10-02): extreme red-line SV charts
/// must render in full — mega-BPM red lines (6E-96-style teleports) keep
/// their true (huge) segment velocity. Two stable reverse-scroll domains
/// are reproduced (user-verified on loved charts, osu-stable-issues#1316):
/// red lines with NEGATIVE beat length (negative BPM → negative velocity)
/// and green lines BEFORE the first red line (undefined-BPM domain →
/// the REWIND at −multiplier×0.3×base ([`PRE_RED_REWIND_SCALE`]): unhit
/// notes surface from below the line and drift up through it, surfacing
/// lead time ∝ 1/multiplier — 96-frame user recording of give's intro).
/// Negative-BPM red lines
/// ("0--∞" charts) and NaN/±inf reds are a ZERO-SPEED STOP — stable's
/// BPM readout shows the negative range but the scroll freezes
/// (user-verified). The distance map may be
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
                // - pre-red green domain: velocity = −multiplier×0.05 — the
        //   REWIND (notes surface from below the line, drift up; see
        //   PRE_RED_REWIND_SCALE);
        // - red/green domain: multiplier × primary/beat. NEGATIVE red beat
        //   lengths ("0--∞" BPM charts) are a STOP in stable — the BPM
        //   readout shows the negative range but the scroll freezes
        //   (user-verified); so do NaN/±inf reds. Only finite positive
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
            // the call sites) — the old linear model.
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
                // generator below (32GB OOM, MULA/Shuu) — skip the segment.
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
    /// Mirror mod：列左右翻转（列 k ↔ keys−1−k）。载入时对谱面做一次，判定、
    /// 渲染、对账都读翻转后的谱面——回放键位本身不动（stable 取证 2026-11-20：
    /// MR+V2 回放翻列后 22/23 逐档一致，不翻 0/23）。
    pub fn mirror(&mut self) {
        for row in &mut self.rows {
            row.cells.reverse();
        }
        for row in &mut self.tail_row {
            row.reverse();
        }
    }
}

/// Build note rows from a mania beatmap: taps become NORMAL cells, holds
/// become a HOLDHEAD row at the head time and a HOLDTAIL row at the end
/// time (prelude `NoteData` semantics). Degenerate zero-length holds
/// produce two rows at the same timestamp, head first — prelude's single
/// cell-per-row model cannot represent that case at all.
pub fn note_data(map: &Beatmap) -> Result<NoteData, String> {
    if map.mode != 3 {
        return Err(format!("not a mania chart (mode {})", map.mode));
    }
    let keys = map.circle_size.round() as usize;
    if keys == 0 {
        return Err("circle size decodes to 0 keys".to_string());
    }

    // (time, insertion order, column, cell)
    let mut cells: Vec<(i32, u32, usize, NoteCell)> = Vec::with_capacity(map.hit_objects.len() * 2);
    let mut seq = 0u32;
    for obj in &map.hit_objects {
        let col = map.column_of(obj) as usize;
        match &obj.kind {
            crate::osu::ObjectKind::Circle { .. } => {
                cells.push((obj.time_ms, seq, col, NoteCell::Normal));
                seq += 1;
            }
            crate::osu::ObjectKind::Hold { end_ms, .. } => {
                cells.push((obj.time_ms, seq, col, NoteCell::HoldHead));
                seq += 1;
                cells.push((*end_ms, seq, col, NoteCell::HoldTail));
                seq += 1;
            }
            // Sliders/spinners are not valid mania objects; ignore rather
            // than fail (some sloppily converted maps contain them).
            _ => {}
        }
    }
    cells.sort_by_key(|(t, s, _, _)| (*t, *s));

    let mut rows: Vec<NoteRow> = Vec::new();
    for &(t, _, col, cell) in &cells {
        // Precedence for a genuinely degenerate same-(row,key) collision:
        // HoldHead > Normal > HoldTail.
        match rows.last_mut() {
            Some(row) if row.time == t as f32 => {
                let existing = &mut row.cells[col];
                *existing = match (*existing, cell) {
                    (NoteCell::Nothing, _) => cell,
                    (NoteCell::HoldTail, NoteCell::Normal) => NoteCell::Normal,
                    (NoteCell::HoldTail, NoteCell::HoldHead) => NoteCell::HoldHead,
                    (current, _) => current,
                };
            }
            _ => {
                let mut row_cells = vec![NoteCell::Nothing; keys];
                row_cells[col] = cell;
                rows.push(NoteRow {
                    time: t as f32,
                    cells: row_cells,
                });
            }
        }
    }
    if rows.is_empty() {
        return Err("chart has no notes".to_string());
    }

    // Pair each HoldHead with its tail row: walk rows forward, per key the
    // nearest unmatched head; a tail assigns it. Same-(row,key) collisions
    // were already resolved above (a head overwrites a tail).
    let mut tail_row = vec![vec![-1i32; keys]; rows.len()];
    let mut open_head: Vec<Option<usize>> = vec![None; keys];
    let mut max_hold_ms = 0.0f32;
    for (ri, row) in rows.iter().enumerate() {
        for (k, cell) in row.cells.iter().enumerate() {
            match cell {
                NoteCell::HoldHead => open_head[k] = Some(ri),
                NoteCell::HoldTail => {
                    if let Some(head_ri) = open_head[k] {
                        tail_row[head_ri][k] = ri as i32;
                        max_hold_ms = max_hold_ms.max(row.time - rows[head_ri].time);
                        open_head[k] = None;
                    }
                }
                NoteCell::Normal => {
                    // A tap under an open head consumed the column lane;
                    // prelude keeps the head pending — mirror that (no-op).
                }
                NoteCell::Nothing => {}
            }
        }
    }

    let first_hit = rows.first().map_or(0.0, |r| r.time);
    let last_hit = rows.last().map_or(0.0, |r| r.time);
    Ok(NoteData {
        keys,
        rows,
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

/// Convert raw `.osr` frames into deduplicated key events: (absolute ms,
/// pressed mask). Port of prelude `OsuReplay.decode` quirks: the -12345
/// marker frame is skipped, the key mask is read from the **x** field
/// (docs/dev/pitfalls §1), and consecutive equal masks collapse (initial
/// "last state" is 256, mirroring prelude).
pub fn decode_osr_key_events(replay: &osr::Replay) -> Vec<(i64, u16)> {
    let mut out = Vec::new();
    let mut t: i64 = 0;
    let mut last: u16 = 256;
    for f in &replay.frames {
        if f.delta_ms == -12345 {
            continue;
        }
        t += f.delta_ms as i64;
        let mask = f.x as u16;
        if mask != last {
            out.push((t, mask));
            last = mask;
        }
    }
    out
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
    let mut last: u16 = u16::MAX; // != any mask: never collapse the first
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
        if mask != last {
            out.push((t, mask));
            last = mask;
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
        /// 该 LN 尾行的 chart 轴时刻（tick 的 `now ≤ tail` 门；missed
        /// 头到期口填 0.0）。
        tail_time: f32,
        /// 按下时刻该 LN 已有掉落史（或已过 head+w50 的未按过头——stable
        /// 的时间驱动掉落等价）——V2 头判的零贡献门（判定 :149 的
        /// `!KyWyYKNxuqsE` 门的等价）；V1 不消费。
        dropped_before: bool,
    },
    Release {
        /// real 轴：num3 − tail 的原始值（held 时 = 判定帧 now − tail；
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
        /// 尾行的 chart 轴时刻（hub hold tick 网格的尾门 `now ≤ tail`）。
        tail_time: f32,
    },
    DropHold,
    RegrabHold,
    GhostTap,
    /// 只断连、不计判定、不动血（stable 取证 2026-11-20：V2 中每次掉落判定
    /// 返回都断连——松键帧之外的重复掉落由 V2 引擎发本事件）。
    ComboBreak,
}

#[derive(Debug, Clone)]
pub struct GameplayEvent {
    /// Chart time, ms (0 = first note), scaled by rate like prelude.
    pub time: f32,
    pub column: usize,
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

/// `Processor::find_hit` 的候选（stable 的**对象级**候选语义）：
/// - `New` = 命中一个真正的新对象（tap / 未按过的 LN 头）；
/// - `Relive` = 按到"活 LN"（头已判、尾未结算的对象仍占该列候选位）
///   ——按下即 regrab，本帧按键被吞。
enum PressTarget {
    New(usize, f32),
    Relive(usize),
}

/// 活跃 LN 对象的运行时状态（stable 的 note 字段组合镜像——**对象级**：
/// 同列多个 LN 可并存，press/release/掉落史/渲染 latch 互不污染；
/// 取代旧的列级单 hold 状态机——重叠超短 LN 的归属开口根因）。
#[derive(Debug, Clone)]
struct HoldRuntime {
    /// 头行（对象键）。
    head: usize,
    state: HoldStateInternal,
    /// 最终 pressTime（chart_time 轴；regrab 覆盖；未按过 = None）。
    press: Option<f32>,
    /// 最后松键时刻（chart_time 轴；掉落/判释放时记入）。
    release: Option<f32>,
    /// 渲染 latch（regrab 过又被释放——原 `regrab_latched` 列级集合对象化）。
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
    /// 窗口族（批次四）：V1 = 既有链路；ScoreV2 = 尾误差 ÷1.5 判定、
    /// 无头尾合并/无赎回（stable ScoreV2 mod 的 mania 语义）。
    set: WindowSet,

    // Scaled windows (chart-axis ms).
    early_note_scaled: f32,
    late_note_scaled: f32,
    /// LN 释放的搜索/接受界（谱面轴整数域）：从 head 起搜索尾行的下界
    /// （`now − miss 窗`）——更早的松键按掉落处理。
    release_early_scaled: f32,
    /// LN 到期界（谱面轴）：V1 = 100 窗完整值（= [`ManiaJudge::expiry_100`]）；
    /// V2 = 尾容差 1.5×w50。
    ln_expiry_scaled: f32,

    rows_t: Vec<f32>,
    rows: Vec<RowState>,
    /// 活跃 LN 对象表（per column，按 head 行升序）——对象级状态机。
    holds: Vec<Vec<HoldRuntime>>,
    /// 尾行 → 头行反查（行×列；`note_data.tail_row` 的镜像）。
    tail_head: Vec<Vec<Option<usize>>>,
    expired_index: usize,
    /// LN 头行指针：`head + w50` 到期（stable 的时间驱动处理——短 LN 直接
    /// 判尾 miss、长 LN 掉落；未按过的头在此之前可被 regrab）。
    head_expired_index: usize,
    /// LN 尾行指针：`tail + ln_expiry` 到期（尾结算）。与头指针分开推进
    /// （同行可混有头列与尾列）。⚠ V1 下 ln_expiry（100 窗 103）< w50
    /// （50 窗 127）——短 LN 的尾行先于头行到点，故尾循环带"头未处理则
    /// break 等下帧"护栏（否则未按过的对象尚不存在、会被头循环二次结算）。
    ln_expired_index: usize,
    /// 到期闸界（谱面轴，= 100 窗整数界；见 [`ManiaJudge::expiry_100`]）。
    /// tap 与 LN 共用（LN 尾在到期帧结算）。
    expiry_100_scaled: f32,
    pressed: Vec<bool>,
    /// Rows+columns that expired unhit (missed) — the renderer keeps these
    /// visible (they fall past the line), unlike hit notes which vanish.
    missed: std::collections::HashSet<(usize, usize)>,

    key_events: Vec<(f32, u16)>, // chart-time (scaled), mask
    key_event_pos: usize,

    /// Per-column chart time of the last REAL hit (tap / hold head /
    /// accepted tail release) on the `update` axis — the lightingN flash
    /// driver. Misses (expiry auto-accepts, forced drops, overholds) never
    /// stamp it. Rebuilds naturally when the processor is recreated on a
    /// backward seek: poll_replay replays every key event from index 0.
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

    /// stable ScoreV2 的逐帧引擎（`WindowSet::ScoreV2` 时存在；V1/Lazer
    /// 为 None、走下方事件+时间阈值状态机）。
    v2: Option<Box<v2::Engine>>,
}

impl Processor {
    /// `key_events`: key events in CHART-RELATIVE ms (0 = first note),
    /// UNSCALED — `.osr` frame timestamps live on the audio/chart axis.
    /// `rate` scales the *windows* (acceptance in chart axis) and divides
    /// the stored deltas: stable measures the player's timing error in the
    /// wall-clock axis, so a DT replay's chart-axis delta is judged as
    /// `delta / 1.5` against the OD windows.
    pub fn new(mut judge: ManiaJudge, notes: NoteData, rate: f32, key_events: &[(i64, u16)]) -> Self {
        // 会话 rate 注入：窗口整数化（stable `(int)(公式×mode×rate)`）在
        // 此落定——界自 set_rate 起即**谱面轴值**（含 rate），下方字段
        // 不再二次乘（旧"chart 值 × rate"由此保持乘积等价）。
        judge.set_rate(rate);
        let judge_set = judge.set;
        let expiry_100_scaled = judge.expiry_100();
        let first_note = notes.rows[0].time;
        let first_note_ms = first_note as i64;
        let (note_early, note_late) = judge.note_windows();
        let (release_early, release_late) = judge.release_windows();
        let ln_expiry_scaled = match judge_set {
            WindowSet::V1 => judge.ln_int[3],
            WindowSet::ScoreV2 | WindowSet::Lazer => release_late.max(note_late),
        };
        let v2 = (judge_set == WindowSet::ScoreV2)
            .then(|| Box::new(v2::Engine::new(&judge, &notes, key_events)));

        let rows_t: Vec<f32> = notes.rows.iter().map(|r| r.time).collect();
        let rows: Vec<RowState> = notes
            .rows
            .iter()
            .map(|row| RowState {
                deltas: vec![note_late; notes.keys],
                status: row
                    .cells
                    .iter()
                    .map(|c| match c {
                        NoteCell::Normal => HitFlag::HitRequired,
                        NoteCell::HoldHead => HitFlag::HitHoldRequired,
                        NoteCell::HoldTail => HitFlag::ReleaseRequired,
                        NoteCell::Nothing => HitFlag::Nothing,
                    })
                    .collect(),
            })
            .collect();

        let key_events = key_events
            .iter()
            .map(|&(t, mask)| (t as f32 - first_note_ms as f32, mask))
            .collect();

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
            head_expired_index: 0,
            ln_expired_index: 0,
            expiry_100_scaled,
            pressed: vec![false; keys],
            missed: std::collections::HashSet::new(),
            key_events,
            key_event_pos: 0,
            last_hit: vec![None; keys],
            hold_start: vec![None; keys],
            hold_release: vec![None; keys],
            key_release: vec![None; keys],
            events: Vec::new(),
            v2,
        }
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
    /// that range, so restricting the output is semantics-preserving; the
    /// old four full-chart walks per frame were the dominant per-frame
    /// cost on high-object-count charts (thousands of rows scanned + four
    /// fresh HashSets allocated, every single frame).
    ///
    /// Semantics (per-method docs preserved): `hidden` = head/tap hit and
    /// not missed; `held` = Holding; `reheld` = Regrabbed |
    /// MissedHeadRegrabbed (head never returns); `dropped` = Dropped, or
    /// MissedHeadDropped whose column latched a re-grab (plain-miss heads
    /// stay visible -- review finding, the two paths land in the same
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
            // §18 miss 灰化：该行 own-window miss 时刻（处理器轴）——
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
                // - HoldTail：防御位——现 judge 尾件只走 ReleaseAccepted/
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

    /// Process the entire replay: all key events, then all expirations.
    pub fn process_entire(&mut self) {
        self.update(f32::INFINITY);
    }

    /// Process all key events and expirations up to `chart_time` (ms).
    pub fn update(&mut self, chart_time: f32) {
        if let Some(mut engine) = self.v2.take() {
            engine.update(self, chart_time);
            self.v2 = Some(engine);
            return;
        }
        self.poll_replay(chart_time);
        self.miss_expired(chart_time);
    }

    fn poll_replay(&mut self, chart_time: f32) {
        while self.key_event_pos < self.key_events.len()
            && self.key_events[self.key_event_pos].0 <= chart_time
        {
            let (t, mask) = self.key_events[self.key_event_pos];
            self.key_event_pos += 1;
            // KeyPressReader.HandleReplayFrame: per key, releases before
            // presses (elif chain).
            for k in 0..self.notes.keys {
                let was = self.pressed[k];
                let is = (mask >> k) & 1 == 1;
                if was && !is {
                    self.key_up(t, k);
                } else if !was && is {
                    self.key_down(t, k);
                }
            }
            for (k, pressed) in self.pressed.iter_mut().enumerate() {
                *pressed = (mask >> k) & 1 == 1;
            }
        }
    }

    /// HitMechanics.osu_mania 的**对象级**候选：该列最早未判对象（tap /
    /// 未按过的 LN 头 / 头已判但**尾未结算**的活 LN——stable 的候选按对象
    /// 存活，头滑过的 LN 仍占候选位 → 按下 = regrab）。held 中的对象跳过
    /// （stable 的 !held 门，继续找更晚的 note）。V1 保留"已判未来 tap
    /// 锁列"（stable :838-844）；V2 不锁列（stable :840 的 !flag）。
    fn find_hit(&self, k: usize, start: usize, now: f32) -> Result<PressTarget, ()> {
        let end_of_window = now - self.early_note_scaled;
        let mut i = start;
        while i < self.rows_t.len() && self.rows_t[i] <= end_of_window {
            let delta = now - self.rows_t[i];
            let status = self.rows[i].status[k];
            let cell = self.notes.rows[i].cells[k];
            if status == HitFlag::HitAccepted
                && delta < 0.0
                && cell == NoteCell::Normal
                && self.set == WindowSet::V1
            {
                return Err(());
            }
            match cell {
                NoteCell::Normal => {
                    if status == HitFlag::HitRequired {
                        return Ok(PressTarget::New(i, delta));
                    }
                }
                NoteCell::HoldHead => {
                    if status == HitFlag::HitHoldRequired {
                        return Ok(PressTarget::New(i, delta));
                    }
                    if status == HitFlag::HitAccepted {
                        let Some(t) = self.tail_of(k, i) else {
                            i += 1;
                            continue;
                        };
                        if self.rows[t].status[k] != HitFlag::ReleaseRequired {
                            i += 1;
                            continue;
                        }
                        let sticky = self.hold(k, i).is_some_and(|h| {
                            matches!(
                                h.state,
                                HoldStateInternal::Holding
                                    | HoldStateInternal::Regrabbed
                                    | HoldStateInternal::MissedHeadRegrabbed
                            )
                        });
                        if !sticky {
                            return Ok(PressTarget::Relive(i));
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
        Err(())
    }

    fn key_down(&mut self, chart_time: f32, k: usize) {
        self.miss_expired(chart_time);
        let now = self.first_note + chart_time;

        // 起扫点：过期指针与"该列最早的活对象头行"取较小者（对象存活与
        // 行时间无关——头滑过的活 LN 仍占候选位）。
        let earliest_hold = self.holds[k].first().map(|h| h.head);
        let mut start = self.ln_expired_index;
        if let Some(h0) = earliest_hold {
            start = start.min(h0);
        }
        while start < self.rows_t.len() && self.rows_t[start] < now - self.late_note_scaled {
            if earliest_hold == Some(start) {
                break;
            }
            start += 1;
        }

        match self.find_hit(k, start, now) {
            Err(()) => {
                // 无对象可吃：空按（活 LN 各自挂在对象表上，无列级 regrab）。
                if chart_time > 0.0 {
                    self.events.push(GameplayEvent {
                        time: chart_time,
                        column: k,
                        inner: EventInner::GhostTap,
                    });
                }
            }
            Ok(PressTarget::Relive(index)) => {
                // 按到活 LN（头已判、尾未结算）：按下即 regrab，按键被吞。
                let rt = self.open_hold(k, index);
                rt.state = if rt.state.missed_head() {
                    HoldStateInternal::MissedHeadRegrabbed
                } else {
                    HoldStateInternal::Regrabbed
                };
                rt.press = Some(chart_time);
                self.hold_start[k] = Some(chart_time);
                self.events.push(GameplayEvent {
                    time: chart_time,
                    column: k,
                    inner: EventInner::RegrabHold,
                });
            }
            Ok(PressTarget::New(index, delta)) => {
                let was_head = self.rows[index].status[k] == HitFlag::HitHoldRequired;
                // V2 头判的零贡献门：New 头（HitHoldRequired）必为"从未按过
                // 且未过 head+w50"（过者已被头指针置 HitAccepted）——无掉落
                // 史；掉落后重抓走 Relive（不发头事件、V2 自然零贡献）。
                let dropped_before = false;
                self.rows[index].status[k] = HitFlag::HitAccepted;
                self.rows[index].deltas[k] = delta / self.rate;
                self.last_hit[k] = Some(chart_time);
                let inner = if was_head {
                    let (head_time, tail_time) = self.ln_head_tail_times(k, index);
                    EventInner::Hold {
                        delta: self.rows[index].deltas[k],
                        missed: false,
                        head_time,
                        tail_time,
                        dropped_before,
                    }
                } else {
                    EventInner::Hit {
                        delta: self.rows[index].deltas[k],
                        missed: false,
                        note_time: self.rows_t[index] - self.first_note,
                    }
                };
                self.events.push(GameplayEvent {
                    time: chart_time,
                    column: k,
                    inner,
                });
                if was_head {
                    let rt = self.open_hold(k, index);
                    rt.state = HoldStateInternal::Holding;
                    rt.press = Some(chart_time);
                    rt.release = None;
                    self.hold_start[k] = Some(chart_time);
                }
            }
        }
    }

    fn key_up(&mut self, chart_time: f32, k: usize) {
        self.miss_expired(chart_time);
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

    /// 松键帧对单个对象的尾处理（V1/V2 的门与档位在此分流）：
    /// 门内（V1 = now ≥ tail − miss 窗；V2 = now ≥ tail − w50，stable :215）
    /// → 判尾；否则 → 掉落（不消费尾、可重抓）。到期路径（判定帧仍按住 /
    /// 掉落未完）在 `miss_expired` 独立结算。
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
        let gate = if self.set != WindowSet::V1 {
            now >= self.rows_t[tail] - self.judge.ln_int[4]
        } else {
            now >= self.rows_t[tail] + self.release_early_scaled
        };
        if !gate {
            // 早松 → 掉落。
            let rt = self.open_hold(k, head);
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
                inner: EventInner::DropHold,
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
        let grade = if self.set != WindowSet::V1 {
            let mut tier = self.judge.tier_of(rd, true);
            if tier <= 3 && (st_dropped || st_missed_head) {
                tier = 4;
            }
            tier
        } else {
            self.judge
                .ln_tail_grade(head_ref, rd, len, false, st_dropped)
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

    /// LN 头行的 (head, tail) chart 轴时刻（尾 = 头后首个 HoldTail 单元；
    /// 找不到时退化为 head——防御）。供 Hold 事件携带（hub tick 网格门）。
    fn ln_head_tail_times(&self, k: usize, head_index: usize) -> (f32, f32) {
        let head = self.rows_t[head_index] - self.first_note;
        let mut i = head_index + 1;
        while i < self.notes.rows.len() {
            if matches!(self.notes.rows[i].cells[k], NoteCell::HoldTail) {
                return (head, self.rows_t[i] - self.first_note);
            }
            i += 1;
        }
        (head, head)
    }

    /// 头参照 = 最终 pressTime − head（real 轴；未按过/无对象时 pressTime
    /// = 0）。press 从**对象表**取（同列多 LN 互不污染）。
    fn ln_head_ref(&self, k: usize, head_index: usize) -> f32 {
        let press_abs = self
            .hold(k, head_index)
            .and_then(|h| h.press)
            .map(|t| self.first_note + t)
            .unwrap_or(0.0);
        (press_abs - self.rows_t[head_index]) / self.rate
    }

    /// 过期闸（stable 取证 2026-10-11，`zufJhW`）：**tap 在 `note.end + 100
    /// 窗` 整数界即判 miss**，且同帧先于按键执行 ⇒ 实际可命中晚界 = 100
    /// 窗−1（"晚窗短 1ms"的真机制=到期闸抢先，非窗口本身减一）。LN（头
    /// 尾到期）界：tap 与 V1 的 LN 尾共用 100 窗整数界（= [`ManiaJudge::expiry_100`]）；
    /// V2 的 LN 尾容差 ×1.5 在 `ln_expiry_scaled` 已并入。双指针各自单调
    /// 推进；find_hit 以较慢的 LN 指针为起扫点，防止漏掉未过期的 LN 头。
    fn miss_expired(&mut self, chart_time: f32) {
        let now = self.first_note + chart_time;
        // ---- tap：100 窗到期（含等号——stable 的 `≥ note.end + 100窗`）----
        let tap_end = now - self.expiry_100_scaled;
        while self.expired_index < self.rows_t.len()
            && self.rows_t[self.expired_index] <= tap_end
        {
            let i = self.expired_index;
            for k in 0..self.notes.keys {
                if self.rows[i].status[k] == HitFlag::HitRequired {
                    let delta = self.rows[i].deltas[k];
                    self.rows[i].status[k] = HitFlag::HitAccepted;
                    self.missed.insert((i, k));
                    self.events.push(GameplayEvent {
                            time: self.rows_t[i] - self.first_note + self.expiry_100_scaled,
                        column: k,
                        inner: EventInner::Hit {
                            delta,
                            missed: true,
                            note_time: self.rows_t[i] - self.first_note,
                        },
                    });
                }
            }
            self.expired_index += 1;
        }
        // ---- LN 头行：head + w50 的时间驱动处理（stable :211/:215 门）——
        // 短 LN（tail ≤ head+2·w50）在首帧即走尾判正文（miss）；长 LN 掉落
        // （不判、可重抓）。未按过的头在此前仍可被 press 抓取（regrab）。
        let w50 = self.judge.ln_int[4];
        let head_end = now - w50;
        while self.head_expired_index < self.rows_t.len()
            && self.rows_t[self.head_expired_index] <= head_end
        {
            let i = self.head_expired_index;
            for k in 0..self.notes.keys {
                if self.rows[i].status[k] != HitFlag::HitHoldRequired {
                    continue;
                }
                let short = self
                    .tail_of(k, i)
                    .is_some_and(|t| self.rows_t[t] <= self.rows_t[i] + w50 + w50);
                let delta = self.rows[i].deltas[k];
                self.rows[i].status[k] = HitFlag::HitAccepted;
                self.missed.insert((i, k));
                self.events.push(GameplayEvent {
                    time: self.rows_t[i] - self.first_note + w50,
                    column: k,
                    inner: EventInner::Hold {
                        delta,
                        missed: true,
                        head_time: self.rows_t[i] - self.first_note,
                        // Missed heads do not initialise hub hold ticks.
                        tail_time: 0.0,
                        dropped_before: true,
                    },
                });
                let Some(tail) = self.tail_of(k, i) else {
                    // 孤儿头（无尾；配对残缺）：不建对象——否则 earliest_hold
                    // 被永久钉死、find_hit 起扫点退化（深审 P1）。
                    continue;
                };
                let rt = self.open_hold(k, i);
                rt.press = None;
                rt.release = None;
                // 未按过的头一律 MissedHeadDropped（纯 miss 头仍下落可见；
                // latched 只在"重抓后又掉落"时置位——render_sets 语义）。
                rt.state = HoldStateInternal::MissedHeadDropped;
                if short {
                    // 短 LN：stable 在 head+w50 帧即判尾（num3 = releaseTime
                    // = 0 → miss）——对象直接结算（时间戳与判定同源）。
                    self.settle_tail_expired(
                        chart_time,
                        k,
                        i,
                        tail,
                        Some(self.rows_t[i] - self.first_note + w50),
                    );
                }
            }
            self.head_expired_index += 1;
        }
        // ---- LN 尾行：tail + ln_expiry 到期结算（V1 = 100 窗完整值；
        // V2 = 1.5×w50）----
        let ln_end = now - self.ln_expiry_scaled;
        while self.ln_expired_index < self.rows_t.len()
            && self.rows_t[self.ln_expired_index] <= ln_end
        {
            let i = self.ln_expired_index;
            // 头指针尚未处理到该尾的头行 → 本帧不结算：V1 下 ln_expiry
            // （100 窗）< w50（50 窗），短 LN 的尾行先于头行到点——若此时
            // 结算，未按过的对象尚不存在、头循环稍后会二次结算（深审 P0）。
            let mut head_pending = false;
            for k in 0..self.notes.keys {
                if self.rows[i].status[k] != HitFlag::ReleaseRequired {
                    continue;
                }
                let Some(head) = self.head_of(k, i) else {
                    continue; // 孤儿尾（配对残缺的防御）：跳过。
                };
                if head >= self.head_expired_index {
                    head_pending = true;
                    continue;
                }
                self.settle_tail_expired(chart_time, k, head, i, None);
            }
            if head_pending {
                break; // 下帧重试（头指针推进后；行序单调故安全）
            }
            self.ln_expired_index += 1;
        }
    }

    /// 到期帧的尾结算（对象级）：held（仍按住）→ num3 = 计划到期偏移
    /// （与事件时间戳同源，process_entire 与逐帧一致）；非 held（掉落未完
    /// /未按过）→ num3 = 最后松键（从未松过 = 0）。
    fn settle_tail_expired(
        &mut self,
        chart_time: f32,
        k: usize,
        head: usize,
        tail: usize,
        event_rel: Option<f32>,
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
            self.ln_expiry_scaled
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
        let grade = if self.set != WindowSet::V1 {
            let mut tier = self.judge.tier_of(rd, true);
            if tier <= 3 && (st_dropped || st_missed_head) {
                tier = 4;
            }
            tier
        } else {
            self.judge
                .ln_tail_grade(head_ref, rd, len, held, st_dropped)
        };
        self.rows[tail].deltas[k] = rd;
        self.rows[tail].status[k] = HitFlag::ReleaseAccepted;
        // 强制收场打点（lightingL 的 120ms 淡出否则瞬灭，review finding M1）。
        self.hold_release[k] = Some(chart_time);
        self.events.push(GameplayEvent {
            // 短 LN 的"提前判定"（head+w50 时刻）用与判定同源的时间戳，
            // 否则会把标记钉在未来（tail+ln_expiry）造成 HUD 乱序（深审 P1）。
            time: event_rel
                .unwrap_or(self.rows_t[tail] - self.first_note + self.ln_expiry_scaled),
            column: k,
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
