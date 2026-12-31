//! hub 数据层（HUD 的数字来源）——stable ScoreV1 计分、HP 曲线、combo/acc。
//!
//! 语义依据：lazer 源码 + osu 官方 wiki：
//!
//! - **ScoreV1 mania = 封顶 1M 的 base+bonus 制**，与 standard v1 的连乘
//!   公式完全不同（无 combo 项、无难度倍率）：
//!   `每判定对象 score += unit×(HitValue/320) + unit×(BonusValue×√bonus/320)`，
//!   `unit = 1e6 × mod倍率 × 0.5 / 总判定对象数`，bonus 初始 100、
//!   clamp[0,100]、**先更新 bonus 再按新 bonus 计分**。自检锚
//!   点：全 MAX FC = 恰 1,000,000；全 300 FC = 968,750（与物件数无关）
//!   ——两条单测封死。LN = 1 次结算（Release 携带合并判定）。
//! - HP has no passive drain. V1 applies the merged grade once and
//!   grants a separate, unscaled recovery for each sustained hold tick.
//! - V1 combo includes the tail and recorded ticks after a press or regrab.
//!   Ticks count towards bonus recovery but have no judgement of their own.

use crate::judge::{
    EventInner, GameplayEvent, ManiaJudge, Processor, WindowSet, DEFAULT_JUDGEMENT,
};

/// ScoreV1 满分（1.0x mod）。
pub const SCORE_MAX: f64 = 1_000_000.0;

/// hub 判定档（稳定顺序 = judge 的 0..6 索引序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubJudgement {
    Max,
    Hit300,
    Hit200,
    Hit100,
    Hit50,
    Miss,
}

impl HubJudgement {
    pub const ALL: [HubJudgement; 6] = [
        HubJudgement::Max,
        HubJudgement::Hit300,
        HubJudgement::Hit200,
        HubJudgement::Hit100,
        HubJudgement::Hit50,
        HubJudgement::Miss,
    ];

    pub fn index(self) -> usize {
        match self {
            HubJudgement::Max => 0,
            HubJudgement::Hit300 => 1,
            HubJudgement::Hit200 => 2,
            HubJudgement::Hit100 => 3,
            HubJudgement::Hit50 => 4,
            HubJudgement::Miss => 5,
        }
    }

    fn from_index(i: usize) -> Self {
        HubJudgement::ALL[i.min(5)]
    }

    /// ScoreV1 基准分权重（MAX 略高于 300）。
    fn hit_value(self) -> f64 {
        match self {
            HubJudgement::Max => 320.0,
            HubJudgement::Hit300 => 300.0,
            HubJudgement::Hit200 => 200.0,
            HubJudgement::Hit100 => 100.0,
            HubJudgement::Hit50 => 50.0,
            HubJudgement::Miss => 0.0,
        }
    }

    /// bonus 加成权重。
    fn bonus_value(self) -> f64 {
        match self {
            HubJudgement::Max => 32.0,
            HubJudgement::Hit300 => 32.0,
            HubJudgement::Hit200 => 16.0,
            HubJudgement::Hit100 => 8.0,
            HubJudgement::Hit50 => 4.0,
            HubJudgement::Miss => 0.0,
        }
    }

    /// bonus 状态增量（Miss 清零由调用方处理）。
    fn bonus_change(self) -> f64 {
        match self {
            HubJudgement::Max => 2.0,
            HubJudgement::Hit300 => 1.0,
            HubJudgement::Hit200 => -8.0,
            HubJudgement::Hit100 => -24.0,
            HubJudgement::Hit50 => -44.0,
            HubJudgement::Miss => 0.0,
        }
    }
}

/// 影响分数倍率的 mod（stable mania：DT/HR/HD/FI/FL 全部不改分）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HubMods {
    pub easy: bool,
    pub no_fail: bool,
    pub half_time: bool,
    /// xK 键数 mod 倍率（仅 convert 图生效；原生 mania 图 = None）。
    pub key_mod_multiplier: Option<f64>,
}

/// stable mania mod 倍率表（wiki ScoreV1/osu!mania + lazer
/// ManiaLegacyScoreSimulator 一致）：EZ/NF/HT = 0.5；xK 见键；其余 1.0。
pub fn mod_multiplier(mods: HubMods) -> f64 {
    let mut m = 1.0;
    if mods.easy {
        m *= 0.5;
    }
    if mods.no_fail {
        m *= 0.5;
    }
    if mods.half_time {
        m *= 0.5;
    }
    if let Some(k) = mods.key_mod_multiplier {
        m *= k;
    }
    m
}

/// lazer `IBeatmapDifficultyInfo.DifficultyRange(value, min, mid, max)`：
/// value 0→min、5→mid、10→max 线性插值。
fn difficulty_range(value: f64, min: f64, mid: f64, max: f64) -> f64 {
    if value <= 5.0 {
        min + (mid - min) * value / 5.0
    } else {
        mid + (max - mid) * (value - 5.0) / 5.0
    }
}

/// HP 调参迭代所需的三个门槛（随 HP 值插值，lazer LegacyDrainingHealthProcessor）。
struct HpThresholds {
    lowest_hp_ever: f64,
    lowest_hp_end: f64,
    hp_recovery_available: f64,
}

fn hp_thresholds(drain_rate: f64) -> HpThresholds {
    HpThresholds {
        lowest_hp_ever: difficulty_range(drain_rate, 0.975, 0.8, 0.3),
        lowest_hp_end: difficulty_range(drain_rate, 0.99, 0.9, 0.4),
        hp_recovery_available: difficulty_range(drain_rate, 0.04, 0.02, 0.0),
    }
}

/// 单判定的血量增量（正=回血，负=掉血；lazer ManiaHealthProcessor
/// GetHealthIncreaseFor 逐字语义；正值吃逐图乘数，负值不吃）。
fn hp_increase(j: HubJudgement, drain_rate: f64, hp_multiplier: f64) -> f64 {
    let dr = drain_rate;
    match j {
        HubJudgement::Miss => -(dr + 1.0) * 0.0075,
        HubJudgement::Hit50 => -(dr + 1.0) * 0.0016,
        HubJudgement::Hit100 => 0.0,
        HubJudgement::Hit200 => hp_multiplier * (0.004 - dr * 0.0004),
        HubJudgement::Hit300 => hp_multiplier * (0.005 - dr * 0.0005),
        HubJudgement::Max => hp_multiplier * (0.0055 - dr * 0.0005),
    }
}

/// LN 头/尾半额 miss（lazer 把 stable 的 LN 单一 miss 判定拆成头尾各半）。
fn hp_ln_half_miss(drain_rate: f64) -> f64 {
    -(drain_rate + 1.0) * 0.00375
}

/// 逐图 HP 乘数预计算：满分模拟迭代（lazer LegacyDrainingHealthProcessor
/// 语义——mania 只取 HpMultiplierNormal，testDrop 丢弃；break 段不建模，
/// 本渲染器的回放时间轴无 break 概念）。
///
/// `events` = 完整判定事件流（载入时由 Processor 全时间轴跑出）。
/// 满分模拟 = 每个判定对象都按 PERFECT 计（lazer 按 beatmap 结构模拟，
/// 与玩家表现无关 → 确定性）。
pub fn hp_multiplier(events: &[GameplayEvent], drain_rate: f64) -> f64 {
    // V1 has a single recovery per LN in the perfect-play simulation.
    let objects = events
        .iter()
        .filter(|ev| matches!(ev.inner, EventInner::Hit { .. } | EventInner::Release { .. }))
        .count();
    hp_multiplier_for_objects(objects, drain_rate)
}

fn hp_multiplier_for_objects(objects: usize, drain_rate: f64) -> f64 {
    let thresholds = hp_thresholds(drain_rate);
    if objects == 0 {
        return 1.0;
    }

    let mut multiplier = 1.0;
    for _ in 0..1000 {
        let mut hp = 1.0f64;
        let mut min_hp = 1.0f64;
        let mut total_recovery = 0.0f64;
        for _ in 0..objects {
            let inc = hp_increase(HubJudgement::Max, drain_rate, multiplier);
            hp = (hp + inc).min(1.0);
            min_hp = min_hp.min(hp);
            total_recovery += inc;
        }
        let avg_recovery = total_recovery / objects as f64;
        let end_hp = hp;
        if min_hp >= thresholds.lowest_hp_ever
            && end_hp >= thresholds.lowest_hp_end
            && avg_recovery >= thresholds.hp_recovery_available
        {
            return multiplier;
        }
        multiplier *= 1.01;
    }
    multiplier
}

/// hub 预计算参数（seek 回拖重建计算器用）。
#[derive(Debug, Clone, Copy)]
pub struct HubParams {
    pub total_scoring_objects: usize,
    pub mod_multiplier: f64,
    pub drain_rate: f64,
    pub hp_multiplier: f64,
    pub keys: usize,
}

impl HubParams {
    /// 全时间轴判定预计算（确定性重放）→ 总对象数 + HP 乘数。
    pub fn precompute(
        judge: &ManiaJudge,
        notes: &crate::judge::NoteData,
        rate: f32,
        key_events: &[(i64, u16)],
        frames: &[(i64, u16)],
        drain_rate: f64,
        mod_multiplier: f64,
    ) -> Self {
        let mut pre = Processor::new_with_frames(judge.clone(), notes.clone(), rate, key_events, frames);
        pre.update(f32::MAX / 4.0);
        Self::from_events(judge, &pre.events, notes.keys, drain_rate, mod_multiplier)
    }

    /// Reuse the full replay pass when resolving rounded lazer releases.
    pub fn from_events(
        judge: &ManiaJudge,
        events: &[GameplayEvent],
        keys: usize,
        drain_rate: f64,
        mod_multiplier: f64,
    ) -> Self {
        let total_scoring_objects = events
            .iter()
            .filter(|e| {
                matches!(e.inner, EventInner::Hit { .. } | EventInner::Release { .. })
                    // V2/V3 的计分对象口径 = LN 头尾各 1（预演口径：每 LN
                    // 无条件两发——与实战的"头零贡献不计"解耦）。
                    || (judge.set != WindowSet::V1
                        && matches!(e.inner, EventInner::Hold { .. }))
            })
            .count();
        Self {
            total_scoring_objects,
            mod_multiplier,
            drain_rate,
            hp_multiplier: hp_multiplier_for_objects(total_scoring_objects, drain_rate),
            keys,
        }
    }

    pub fn calculator(&self) -> HubCalculator {
        HubCalculator::new(
            self.total_scoring_objects,
            self.mod_multiplier,
            self.drain_rate,
            self.hp_multiplier,
            self.keys,
        )
    }
}

/// mania rank（纯 acc 制）：SS=100% 精确 / S>95% / A>90% / B>80% /
/// C>70% / D 其余（wiki Gameplay/Grade；银 S/SS 仅 HD/FL/FI，mod 域）。
pub fn rank_of(acc: f64) -> &'static str {
    if (acc - 1.0).abs() < f64::EPSILON {
        "SS"
    } else if acc > 0.95 {
        "S"
    } else if acc > 0.90 {
        "A"
    } else if acc > 0.80 {
        "B"
    } else if acc > 0.70 {
        "C"
    } else {
        "D"
    }
}

/// stable song progress bar style (stable 实机行为): the pie dial
/// (default) or one of three thin horizontal bars.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProgressBar {
    #[default]
    Pie,
    TopRight,
    BottomRight,
    Bottom,
}

impl ProgressBar {
    /// Strict name -> style (CLI): pie | topright | bottomright | bottom.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "pie" => Some(Self::Pie),
            "topright" => Some(Self::TopRight),
            "bottomright" => Some(Self::BottomRight),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    /// Lenient name -> style (config / wasm): unknown names fall back to the pie.
    pub fn from_name(name: &str) -> Self {
        Self::parse(name).unwrap_or_default()
    }
}

/// 逐帧 HUD 快照（渲染层消费）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HubSnapshot {
    pub score: f64,
    pub combo: i32,
    pub max_combo: i32,
    pub acc: f64,
    pub hp: f64,
    pub counts: [u32; 6],
    /// 最近一次判定的档位索引与经过毫秒（判定显示的 220ms 生命周期时钟；
    /// None = 本图尚无判定或 hub 关闭）。
    pub judgement: Option<(usize, f32)>,
    /// 追赶/动画显示状态（None = 直绘目标值：测试 shorthand、结算快照）。
    /// 语义依据 = lazer 源码。
    pub display: Option<HubDisplay>,
    /// 进度盘 playable 边界（首物件时刻 / 末物件收尾时刻，歌曲轴 ms；
    /// 会话层预计算填入——lazer SongProgress 的 FirstHitTime/LastHitTime）。
    pub first_hit_ms: f32,
    pub last_hit_ms: f32,
    /// 游玩右上的 mod 图标行（会话层填入；空 = 无 mod / Auto）。
    pub mod_icons: Vec<crate::gpu::mod_icons::ModIconSlot>,
    /// 游玩段入场后经过的真实毫秒（mod 图标入场动画的时钟）。
    pub gameplay_elapsed_ms: f32,
    /// stable progress bar style (session fills it from its setting).
    pub progress_bar: ProgressBar,
}

/// HUD 计数器动画的逐帧显示状态（时刻全部换算成"经过毫秒"，与渲染
/// 时间轴解耦）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HubDisplay {
    /// 分数追赶显示值（1000ms Out 重定目标，lazer LegacyScoreCounter）。
    pub score: f64,
    /// acc 追赶显示值 0..1（375ms OutQuad，lazer PercentageCounter）。
    pub acc: f64,
    /// combo 显示值（断连后 20ms/单位线性滚降中，lazer
    /// LegacyManiaComboCounter；+1 瞬跳不滚——stable/lazer 一致）。
    pub combo: i32,
    /// combo 主数字 α（首现 FadeIn 120 / 断连压暗 0.5·300ms / 归零
    /// FadeOut 100 的合成结果）。
    pub combo_alpha: f32,
    /// 距最近一次 +1 的毫秒（弹跳 scaleY 1.4→1/300ms Out 时钟；None =
    /// 尚无命中）。
    pub pop_elapsed: Option<f32>,
    /// 断连红重影（距断连毫秒, 断连时 combo 值）——additive 1→4×/200ms
    /// 淡出；>200ms 后为 None。
    pub brk_ghost: Option<(f32, i32)>,
}

/// 追赶显示缓冲（lazer RollingCounter 语义：每次 push 以"当前显示值"为
/// 起点重起一段 dur 插值奔向新目标——重定目标，无队列；seek 重建时事件
/// 带原始时间戳全量重放 → 纯时间函数自动吸附，无需特殊标志）。
#[derive(Debug, Clone)]
struct ChaseBuffer {
    dur: f32,
    /// marks[0] 时刻之前的已结算显示值（裁剪锚）。
    anchor: f64,
    /// (Event time, target) in judgement order. Late events may have earlier timestamps.
    marks: Vec<(f32, f64)>,
}

impl ChaseBuffer {
    fn new(dur: f32) -> Self {
        ChaseBuffer { dur, anchor: 0.0, marks: Vec::new() }
    }

    fn push(&mut self, t: f32, v: f64) {
        self.marks.push((t, v));
    }

    /// Fold interrupted segments at their actual end, keeping their eased
    /// value. A dense chart may never leave a full animation between hits.
    fn value(&mut self, now: f32) -> f64 {
        let mut d = self.anchor;
        let mut consumed = 0;
        for (i, &(t, v)) in self.marks.iter().enumerate() {
            let next = self.marks.get(i + 1).map(|mark| mark.0);
            let seg_end = next.unwrap_or(now).min(now);
            if seg_end > t {
                let t01 = ((seg_end - t) / self.dur).clamp(0.0, 1.0) as f64;
                d += (v - d) * ease_out_quad(t01);
            }
            // Keep the last target and a small lookback for display sampling.
            if i == consumed && next.is_some_and(|end| end <= now - CHASE_LOOKBACK_MS) {
                self.anchor = d;
                consumed += 1;
            }
        }
        self.marks.drain(..consumed);
        d
    }
}

const CHASE_LOOKBACK_MS: f32 = 1.0;

/// lazer Easing.Out / OutQuad 的 ease-out-quad 近似——分数被连续重定
/// 目标时曲线差异不可辨（Wasm 会话每帧重算）。
pub(crate) fn ease_out_quad(t: f64) -> f64 {
    1.0 - (1.0 - t) * (1.0 - t)
}

/// combo 动画显示状态机（lazer LegacyManiaComboCounter 语义）：
/// +1 瞬跳 + 弹跳 + 首现淡入；断连红重影 + 压暗 + 线性滚降 + 归零淡出。
#[derive(Debug, Clone, Default)]
struct ComboDisplayState {
    pop_since: Option<f32>,
    /// 首现时刻（combo 从 0 起第一次命中 / 断连后再命中）——FadeIn 120 时钟。
    appear_since: Option<f32>,
    brk: Option<(f32, i32)>,
}

impl ComboDisplayState {
    fn on_event(&mut self, t: f32, prev: i32, new: i32) {
        if new > prev {
            if prev == 0 {
                self.appear_since = Some(t);
            }
            self.pop_since = Some(t);
            self.brk = None; // 滚降被新命中打断：跳回新值 + 弹跳
        } else if new == 0 && prev > 0 {
            self.brk = Some((t, prev));
        }
    }

    /// (显示值, 主数字 α, 弹跳经过 ms, 红重影)。
    fn display(&self, now: f32, target: i32) -> (i32, f32, Option<f32>, Option<(f32, i32)>) {
        let ghost = self
            .brk
            .filter(|(tb, _)| now - tb < 200.0)
            .map(|(tb, from)| (now - tb, from));
        if let Some((tb, from)) = self.brk {
            // 断连：数值 20ms/单位线性滚降；α = 压暗(1→0.5/300ms) 到归零
            // 时刻接 FadeOut(100)（从当前压暗值续降，避免跳变）。
            let e = now - tb;
            let val = (from as f32 - e / 20.0).floor().max(0.0) as i32;
            let zero_at = from as f32 * 20.0;
            let alpha = if e < zero_at {
                1.0 - 0.5 * (e / 300.0).min(1.0)
            } else {
                (1.0 - (e - zero_at) / 100.0).max(0.0)
                    * (1.0 - 0.5 * (zero_at / 300.0).min(1.0))
            };
            return (val, alpha, self.pop_since.map(|t| now - t), ghost);
        }
        let alpha = match self.appear_since {
            Some(ta) => ((now - ta) / 120.0).clamp(0.0, 1.0),
            None => 0.0, // 从未命中：combo 区不可见（stable 观感）
        };
        (target, alpha, self.pop_since.map(|t| now - t), ghost)
    }
}

/// hub 计算器：消费判定事件流，维护 ScoreV1 分数 / combo / acc / HP。
///
/// `total_notes` = 判定对象总数（Hit+Release 事件总数 = tap 数 + LN 数，
/// stable 的 LN 合并判定记一个对象）；`unit` 在载入时由预计算给出。
/// 计分体系：V1 = stable 经典；V2 = stable 的 ScoreV2 mod
/// （200k 组合份 + 800k acc^(2+2acc) 进度份）；Lazer = V3（同构，150k/850k）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreMode {
    V1,
    V2,
    Lazer,
}

/// V2/V3 组合权重：clamp(log₄ combo, 0.5, log₄400)（stable 实机行为；乘
/// hitValue 后累加）。
fn v2_combo_weight(combo: f64) -> f64 {
    let l = combo.max(1.0).log(4.0);
    l.clamp(0.5, 400f64.log(4.0))
}

/// V2/V3 的 combo 份 hitValue（300g 与 300 同为 300——与 acc 的 305 制不同）。
const V2_COMBO_HIT_VALUE: [f64; 6] = [300.0, 300.0, 200.0, 100.0, 50.0, 0.0];
/// V2/V3 的 acc 权重（305 制：300g = 305）。
const V2_ACC_WEIGHTS305: [f64; 6] = [305.0, 300.0, 200.0, 100.0, 50.0, 0.0];

pub struct HubCalculator {
    unit: f64,
    mode: ScoreMode,
    /// V2/V3 的组合加权和 Σ hitValue(j) × clamp(log₄ comboAfter)（判定后 combo）。
    v2_combo_sum: f64,
    /// 分母：满 300g 满连击预演的解析等价和 = Σ_{i=1..N} clamp(log₄ i)
    /// （N = 计分对象数口径；V2 的 LN 占 2 个单位）。
    v2_combo_full: f64,
    /// V2/V3 的 acc（305 制：300g 权重 305）——计分与显示共用；
    /// acc = v2_acc_points / (305 × v2_judged)。
    v2_acc_points: f64,
    /// 计分判定总数（AccProgress 分子；V2 口径 = LN 头尾各 1）。
    v2_judged: f64,
    /// 预演判定总数（AccProgress 分母；= 计分对象数）。
    v2_judged_full: f64,
    mod_multiplier: f64,
    drain_rate: f64,
    hp_multiplier: f64,
    bonus: f64,
    score: f64,
    combo: i32,
    max_combo: i32,
    counts: [u32; 6],
    points: f64,
    max_points: f64,
    hp: f64,
    /// 血量历史（事件时刻, hp）——结算页 Performance graph 数据源。
    pub curve: Vec<(f32, f64)>,
    /// 分数/acc 追赶显示缓冲（1000ms/375ms）。
    score_marks: ChaseBuffer,
    acc_marks: ChaseBuffer,
    combo_display: ComboDisplayState,
    /// V1 ticks emitted by the processor, used by replay-check.
    pub tick_granted: i64,
    /// 诊断：max_combo 最后一次刷新的判定轴时刻。
    pub max_combo_time: f32,
}

impl HubCalculator {
    pub fn new(
        total_scoring_objects: usize,
        mod_multiplier: f64,
        drain_rate: f64,
        hp_multiplier: f64,
        _keys: usize,
    ) -> Self {
        let objects = total_scoring_objects.max(1) as f64;
        // V2/V3 的满分预演分母（解析等价）：满 300g（hitValue 300）满连击
        // 的组合加权和 = Σ 300 × clamp(log₄ i)。
        let v2_combo_full: f64 = (1..=total_scoring_objects.max(1))
            .map(|i| 300.0 * v2_combo_weight(i as f64))
            .sum();
        HubCalculator {
            unit: SCORE_MAX * mod_multiplier * 0.5 / objects,
            mode: ScoreMode::V1,
            v2_combo_sum: 0.0,
            v2_combo_full,
            v2_acc_points: 0.0,
            v2_judged: 0.0,
            v2_judged_full: objects,
            mod_multiplier,
            drain_rate,
            hp_multiplier,
            bonus: 100.0,
            score: 0.0,
            combo: 0,
            max_combo: 0,
            counts: [0; 6],
            points: 0.0,
            max_points: 0.0,
            hp: 1.0,
            curve: Vec::new(),
            score_marks: ChaseBuffer::new(1000.0),
            acc_marks: ChaseBuffer::new(375.0),
            combo_display: ComboDisplayState::default(),
            tick_granted: 0,
            max_combo_time: 0.0,
        }
    }

    /// 切换计分体系（会话重判；默认 V1）。
    pub fn set_mode(&mut self, mode: ScoreMode) {
        self.mode = mode;
    }

    /// 消费一个判定事件（判定值由 judge 的 stable 合并语义给出）。
    pub fn apply(&mut self, judge: &ManiaJudge, ev: &GameplayEvent) {
        // ---- 计分对象：V1 = Hit/Release（LN 合并判定由 Release 携带）；
        //      V2/V3 = 另加 Hold 头（头尾各 1 个计分单位；头零贡献时判定
        //      为 None、自然流）。----
        let v2 = self.mode != ScoreMode::V1;
        let recovery = !v2 && self.combo > 0 && self.combo % 384 == 0;
        let scored = matches!(ev.inner, EventInner::Hit { .. } | EventInner::Release { .. })
            || (v2 && matches!(ev.inner, EventInner::Hold { .. }));
        let judgement = judge.judgement_of_event(ev);
        if scored {
            if let Some(j) = judgement {
                // 计数与 300 制点比（V1 的 acc/显示沿用；V2/V3 的显示走
                // display_acc 的 305 支）——各体系共用同一六桶累加。
                self.counts[j.min(5)] += 1;
                let w = crate::score::ACCURACY_WEIGHTS[j.min(5)];
                self.points += w;
                self.max_points += 1.0;
                if self.mode == ScoreMode::V1 {
                    let h = HubJudgement::from_index(j);
                    // ScoreV1：**先更新 bonus，后按新 bonus 计分**（stable
                    // 实机行为：按此序重算 988,139 与真实成绩精确一致；
                    // 先计后更则差 124.53）。miss 语义 = 清零（miss 后等效
                    // bonus ≈ 0）。全 MAX FC=1e6 锚不受顺序影响。
                    // ⚠ 官方 wiki ScoreV1 页 "Bonus = Bonus **before** this
                    // hit" 的字面与 stable 实测不符——勿据 wiki 措辞改回。
                    if h == HubJudgement::Miss {
                        self.bonus = 0.0;
                    } else {
                        self.bonus = (self.bonus + h.bonus_change()).clamp(0.0, 100.0);
                    }
                    // On the boundary itself recovery follows the grade change,
                    // even for a miss, and precedes both scoring and combo update.
                    if recovery {
                        self.bonus = 100.0;
                    }
                    self.score += self.unit * (h.hit_value() / 320.0)
                        + self.unit * (h.bonus_value() * self.bonus.sqrt() / 320.0);
                }
                // V2/V3 的 305 制 acc 与计分判定数（AccProgress 分子）。
                self.v2_acc_points += V2_ACC_WEIGHTS305[j.min(5)];
                self.v2_judged += 1.0;
            }
        }

        // Ticks are real combo events, not a display-time estimate. A break
        // in another column can never count previously earned ticks again.
        let prev_combo = self.combo;
        let change = match ev.inner {
            EventInner::HoldTick => {
                self.tick_granted += 1;
                1
            }
            EventInner::DropHold | EventInner::ComboBreak => -1,
            EventInner::Hold { missed: true, .. } if !v2 => -1,
            _ if scored => match judgement {
                Some(DEFAULT_JUDGEMENT) => -1,
                Some(_) => 1,
                None => 0,
            },
            _ => 0,
        };
        if recovery && !scored && change != 0 {
            self.bonus = 100.0;
        }
        if change < 0 {
            self.combo = 0;
        } else if change > 0 {
            self.combo += 1;
            if self.combo > self.max_combo {
                self.max_combo = self.combo;
                self.max_combo_time = ev.time;
            }
        }
        // ---- V2/V3 计分（每事件重算；stable 公式：组合份 + acc^(2+2acc) 份
        //      乘进度，两份相加得 double × mod 倍率后**一次性 round**
        //      （stable `(int)Math.Round((combo+accPart)*ModMult)` 同序）；
        //      DT/HR/HD/FL 不改 V2 mania 分数）。组合份累加用**判定后
        //      combo**。----
        if v2 {
            if let Some(j) = judgement {
                if scored && j != DEFAULT_JUDGEMENT {
                    self.v2_combo_sum +=
                        V2_COMBO_HIT_VALUE[j.min(5)] * v2_combo_weight(self.combo as f64);
                }
            }
            let acc = if self.v2_judged > 0.0 {
                self.v2_acc_points / (305.0 * self.v2_judged)
            } else {
                1.0
            };
            let combo_part = if self.v2_combo_full > 0.0 {
                self.v2_combo_sum / self.v2_combo_full
            } else {
                0.0
            };
            let acc_progress = if self.v2_judged_full > 0.0 {
                self.v2_judged / self.v2_judged_full
            } else {
                0.0
            };
            let (share_c, share_a) = match self.mode {
                ScoreMode::Lazer => (150000.0, 850000.0),
                _ => (200000.0, 800000.0),
            };
            let raw = share_c * combo_part + share_a * acc.powf(2.0 + 2.0 * acc) * acc_progress;
            // Lazer source (MIT, 2026.1117.0-lazer):
            // osu.Game/Rulesets/Scoring/ScoreProcessor.cs rounds the standardised
            // score before applying mods, then rounds the result to even again.
            self.score = if self.mode == ScoreMode::Lazer {
                (raw.round_ties_even() * self.mod_multiplier).round_ties_even()
            } else {
                (raw * self.mod_multiplier).round()
            };
        }
        // 追赶显示缓冲（1000ms Out / 375ms OutQuad 重定目标；push 在
        // score 最终确定之后——V2 的 score 在此刻才更新）。
        if scored {
            self.score_marks.push(ev.time, self.score);
        }
        self.combo_display.on_event(ev.time, prev_combo, self.combo);
        // acc 追赶目标 = 含本事件权重的 acc（push 必须在
        // points/max_points 累加之后，否则恒落后一个判定）。
        if scored {
            self.acc_marks.push(ev.time, self.display_acc());
        }

        // V1 uses the same merged grade as the score. Drops only break combo.
        // V2 and lazer keep their split head and tail penalties.
        let dr = self.drain_rate;
        let delta = match &ev.inner {
            EventInner::HoldTick if !v2 => (0.5 - 0.05 * dr) / 200.0,
            _ if !v2 && scored => judgement.map_or(0.0, |j| {
                hp_increase(HubJudgement::from_index(j), dr, self.hp_multiplier)
            }),
            _ if !v2 => 0.0,
            EventInner::Hit { missed, .. } => {
                let j = HubJudgement::from_index(judgement.unwrap_or(DEFAULT_JUDGEMENT));
                if *missed {
                    -(dr + 1.0) * 0.0075
                } else {
                    hp_increase(j, dr, self.hp_multiplier)
                }
            }
            EventInner::Hold { delta, missed, .. } => {
                if *missed {
                    hp_ln_half_miss(dr)
                } else {
                    let j = HubJudgement::from_index(judge.ms_to_judgement(*delta));
                    hp_increase(j, dr, self.hp_multiplier)
                }
            }
            EventInner::Release { missed, missed_head, .. } => {
                if *missed && *missed_head {
                    -(dr + 1.0) * 0.0075 // 整根 LN miss（头从未命中）
                } else if *missed {
                    hp_ln_half_miss(dr) // 尾 miss（overhold/掉落）
                } else {
                    let j = HubJudgement::from_index(judgement.unwrap_or(DEFAULT_JUDGEMENT));
                    hp_increase(j, dr, self.hp_multiplier)
                }
            }
            EventInner::DropHold => hp_ln_half_miss(dr),
            EventInner::HoldTick | EventInner::RepeatDropHold | EventInner::RegrabHold
            | EventInner::GhostTap | EventInner::ComboBreak => 0.0,
        };
        self.hp = (self.hp + delta).clamp(0.0, 1.0);
        self.curve.push((ev.time, self.hp));
    }

    /// acc 百分比两位小数（**round 语义**，stable 实机行为：94.997679→95.00、
    /// 97.1166→97.12；不能 floor——lazer FormatUtils 的取整是刻意偏离，
    /// 不是 stable 语义）。
    /// acc 权重 ×6 全整数 → (P6×10000/M6).round()/100。
    /// 显示 acc（mode-aware）：V1 = 300 制点比；V2/V3 = 305 制（stable
    /// 计数器 Accuracy() 在 V2 局走 305 支——300g 权重 305，计分与显示
    /// 共用）。
    fn display_acc(&self) -> f64 {
        if self.mode == ScoreMode::V1 {
            if self.max_points == 0.0 {
                1.0
            } else {
                self.points / self.max_points
            }
        } else if self.v2_judged > 0.0 {
            self.v2_acc_points / (305.0 * self.v2_judged)
        } else {
            1.0
        }
    }

    /// The two accuracy projections for the lazer HUD. Uses the score
    /// mode's existing numerator and maximum attainable points.
    pub(crate) fn accuracy_bounds(&self) -> [f64; 2] {
        let (score, judged, maximum) = if self.mode == ScoreMode::V1 {
            (self.points, self.max_points, self.v2_judged_full)
        } else {
            (self.v2_acc_points / 305.0, self.v2_judged, self.v2_judged_full)
        };
        [(score / maximum).clamp(0.0, 1.0), ((score + maximum - judged) / maximum).clamp(0.0, 1.0)]
    }

    pub fn acc_percent_round2(&self) -> f64 {
        let acc = self.display_acc();
        (acc * 10000.0).round() / 100.0
    }

    pub(crate) fn combo(&self) -> i32 {
        self.combo
    }

    /// 当前 HUD 快照（progress/judgement 由会话层按帧补填）。
    pub fn snapshot(&self) -> HubSnapshot {
        HubSnapshot {
            score: self.score,
            combo: self.combo,
            max_combo: self.max_combo,
            acc: self.display_acc(),
            hp: self.hp,
            counts: self.counts,
            judgement: None,
            display: None,
            first_hit_ms: 0.0,
            last_hit_ms: 0.0,
            mod_icons: Vec::new(),
            gameplay_elapsed_ms: 0.0,
            progress_bar: ProgressBar::Pie,
        }
    }

    pub fn display(&mut self, now: f32) -> HubDisplay {
        let target = self.combo;
        let (combo, combo_alpha, pop_elapsed, brk_ghost) =
            self.combo_display.display(now, target);
        HubDisplay {
            score: self.score_marks.value(now),
            acc: self.acc_marks.value(now),
            combo,
            combo_alpha,
            pop_elapsed,
            brk_ghost,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_bar_names_parse() {
        assert_eq!(ProgressBar::parse("pie"), Some(ProgressBar::Pie));
        assert_eq!(ProgressBar::parse("topright"), Some(ProgressBar::TopRight));
        assert_eq!(ProgressBar::parse("bottomright"), Some(ProgressBar::BottomRight));
        assert_eq!(ProgressBar::parse("bottom"), Some(ProgressBar::Bottom));
        assert_eq!(ProgressBar::parse("off"), None);
        assert_eq!(ProgressBar::from_name("garbage"), ProgressBar::Pie);
        let cfg: ProgressBar = serde_json::from_str("\"bottomright\"").unwrap();
        assert_eq!(cfg, ProgressBar::BottomRight);
    }

    #[test]
    fn score_display_chases_retargets_and_settles() {
        let mut c = ChaseBuffer::new(1000.0);
        c.push(100.0, 1000.0);
        // 段内中点前 1/4：easeOutQuad(0.25) = 0.4375 → 437.5
        assert!((c.value(350.0) - 437.5).abs() < 1e-9);
        // 中途重定目标：段终点 = 下一事件时刻，显示值即当时已追到的值
        c.push(350.0, 2000.0);
        assert!((c.value(350.0) - 437.5).abs() < 1e-9);
        // 新段从 437.5 续走（重定目标语义，非从旧目标出发）
        let expected = 437.5 + (2000.0 - 437.5) * ease_out_quad(0.5);
        assert!((c.value(850.0) - expected).abs() < 1e-9);
        // dur 之后完全结算
        assert!((c.value(1350.0) - 2000.0).abs() < 1e-9);
    }

    #[test]
    fn chase_buffer_trims_with_anchor_and_stays_causal() {
        // Reading a full stream in order must agree with replaying each prefix.
        let mut full = ChaseBuffer::new(1000.0);
        for i in 0..40 {
            full.push(i as f32 * 150.0, i as f64);
        }
        for step in 1..=40 {
            let mut inc = ChaseBuffer::new(1000.0);
            for i in 0..step {
                inc.push(i as f32 * 150.0, i as f64);
            }
            let now = (step - 1) as f32 * 150.0;
            assert!(
                (full.value(now) - inc.value(now)).abs() < 1e-9,
                "t={now} full={} inc={}",
                full.value(now),
                inc.value(now)
            );
        }
    }

    #[test]
    fn chase_buffer_trim_settles_anchor_and_matches_untrimmed() {
        // Check activation at and beyond the full duration.
        let mut trimmed = ChaseBuffer::new(1000.0);
        trimmed.push(0.0, 10.0);
        trimmed.push(2000.0, 20.0);
        // 新事件瞬间显示旧值；段内按 1000ms easeOut 从 10 续走
        assert!((trimmed.value(2000.0) - 10.0).abs() < 1e-9);
        assert!(
            (trimmed.value(2137.0) - (10.0 + 10.0 * ease_out_quad(0.137))).abs() < 1e-6,
            "f32 时刻轴转换容差"
        );
        assert!((trimmed.value(2999.0) - (10.0 + 10.0 * ease_out_quad(0.999))).abs() < 1e-9);
        trimmed.push(3000.0, 25.0);
        assert!((trimmed.value(3000.0) - 20.0).abs() < 1e-9);
        assert!((trimmed.value(4000.0) - 25.0).abs() < 1e-9, "dur 后完全结算");
        assert!((trimmed.value(6000.0) - 25.0).abs() < 1e-9, "静默期稳定");
    }

    #[test]
    fn chase_buffer_same_time_double_push_takes_last_target() {
        let mut c = ChaseBuffer::new(1000.0);
        c.push(100.0, 5.0);
        c.push(100.0, 9.0);
        // 同刻双 push：两段都零进度 → 显示中断前锚点值（5 从未显示过），
        // 随后从锚点直奔末目标 9。
        assert!((c.value(100.0) - 0.0).abs() < 1e-9);
        assert!((c.value(600.0) - 9.0 * ease_out_quad(0.5)).abs() < 1e-9);
        assert!((c.value(1100.0) - 9.0).abs() < 1e-9);
    }

    #[test]
    fn interrupted_chases_match_full_history_and_stay_bounded() {
        // Reference the original evaluation over every mark, without pruning.
        let reference = |marks: &[(f32, f64)], dur: f32, now: f32| {
            let mut d = 0.0;
            for (i, &(t, v)) in marks.iter().enumerate() {
                let end = marks.get(i + 1).map_or(now, |next| next.0.min(now));
                if end > t {
                    d += (v - d) * ease_out_quad(((end - t) / dur).clamp(0.0, 1.0) as f64);
                }
            }
            d
        };
        for dur in [375.0, 1000.0] {
            let mut buffer = ChaseBuffer::new(dur);
            let mut marks = Vec::new();
            for i in 0..10_000 {
                let t = i as f32 * 10.0;
                // Chords and a late judgement reported after a later timestamp.
                for offset in [0.0, 0.0, -3.0] {
                    let v = (marks.len() % 113) as f64 / 113.0;
                    marks.push((t + offset, v));
                    buffer.push(t + offset, v);
                }
                let shown = buffer.value(t);
                assert!(buffer.marks.len() <= 4);
                if i % 1000 == 0 || i == 9999 {
                    assert_eq!(shown, reference(&marks, dur, t));
                    for now in [t - CHASE_LOOKBACK_MS, t + 5.0] {
                        assert_eq!(buffer.value(now), reference(&marks, dur, now));
                    }
                }
            }
            assert_eq!(buffer.value(101_000.0), reference(&marks, dur, 101_000.0));
            assert_eq!(buffer.marks.len(), 1);
        }
    }

    #[test]
    fn hold_ticks_update_the_peak_without_advancing_score_chases() {
        let mut hub = HubCalculator::new(2, 1.0, 8.0, 1.0, 4);
        let judge = ManiaJudge::create(8.0, crate::judge::WindowMode::NoMod).unwrap();
        for time in [100.0, 200.0, 300.0] {
            hub.apply(&judge, &GameplayEvent { time, column: 0, object_row: None, inner: EventInner::HoldTick });
        }
        assert_eq!(hub.snapshot().max_combo, 3);
        assert_eq!(hub.max_combo_time, 300.0);
        assert!(hub.score_marks.marks.is_empty());
        assert!(hub.acc_marks.marks.is_empty());
        assert_eq!(hub.display(800.0).combo, 3);
    }

    #[test]
    fn v1_hp_recovers_on_ticks_and_applies_only_the_merged_grade() {
        let judge = ManiaJudge::create(8.0, crate::judge::WindowMode::NoMod).unwrap();
        let mut hub = HubCalculator::new(3, 1.0, 8.0, 4.0, 4);
        let mut check = |time, inner, hp: f64| {
            hub.apply(&judge, &GameplayEvent { time, column: 0, object_row: None, inner });
            assert!((hub.snapshot().hp - hp).abs() < 1e-10, "HP at {time} ms");
        };
        check(0.0, EventInner::Hit { delta: 400.0, missed: true, note_time: 0.0 }, 0.9325);
        check(200.0, EventInner::Hold {
            delta: 0.0, missed: false, head_time: 200.0, tail_time: 900.0, dropped_before: false,
        }, 0.9325);
        check(300.0, EventInner::HoldTick, 0.933);
        check(400.0, EventInner::DropHold, 0.933);
        check(500.0, EventInner::RegrabHold, 0.933);
        check(600.0, EventInner::RepeatDropHold, 0.933);
        check(700.0, EventInner::ComboBreak, 0.933);
        check(900.0, EventInner::Release {
            head_ref_delta: 0.0, release_delta: 0.0, ln_len_minus_1: 699.0,
            held: false, dropped: true, missed: false, missed_head: false, tail_time: 900.0,
        }, 0.9362);
        check(1200.0, EventInner::Hold {
            delta: 200.0, missed: true, head_time: 1000.0, tail_time: 1400.0, dropped_before: false,
        }, 0.9362);
        check(1600.0, EventInner::Release {
            head_ref_delta: 200.0, release_delta: 200.0, ln_len_minus_1: 399.0,
            held: false, dropped: true, missed: true, missed_head: true, tail_time: 1400.0,
        }, 0.8687);
    }

    #[test]
    fn split_modes_keep_their_head_penalty_and_ignore_v1_ticks() {
        for (mode, set) in [(ScoreMode::V2, WindowSet::ScoreV2), (ScoreMode::Lazer, WindowSet::Lazer)] {
            let judge = ManiaJudge::create_with(8.0, crate::judge::WindowMode::NoMod, set).unwrap();
            let mut hub = HubCalculator::new(2, 1.0, 8.0, 4.0, 4);
            hub.set_mode(mode);
            hub.apply(&judge, &GameplayEvent {
                time: 200.0, column: 0,
                object_row: None,
                inner: EventInner::Hold {
                    delta: 200.0, missed: true, head_time: 0.0, tail_time: 900.0, dropped_before: false,
                },
            });
            assert!((hub.snapshot().hp - 0.96625).abs() < 1e-10);
            hub.apply(&judge, &GameplayEvent { time: 300.0, column: 0, object_row: None, inner: EventInner::HoldTick });
            assert!((hub.snapshot().hp - 0.96625).abs() < 1e-10);
        }
    }

    #[test]
    fn combo_display_first_appearance_fades_in_then_stays() {
        let mut cs = ComboDisplayState::default();
        cs.on_event(1.0, 0, 1);
        let (v, a, pop, ghost) = cs.display(49.0, 1);
        assert_eq!(v, 1);
        assert!((a - 48.0 / 120.0).abs() < 1e-6, "FadeIn 120 中: {a}");
        assert_eq!(pop, Some(48.0));
        assert!(ghost.is_none());
        // 120ms 后全亮
        let (_, a2, _, _) = cs.display(121.0, 1);
        assert!((a2 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn combo_break_rolls_down_20ms_per_unit_ghost_and_cancel() {
        let mut cs = ComboDisplayState::default();
        for i in 1..=8 {
            cs.on_event(i as f32, i - 1, i);
        }
        let (v, a, pop, ghost) = cs.display(200.0, 8);
        assert_eq!(v, 8);
        assert!((a - 1.0).abs() < 1e-6);
        assert_eq!(pop, Some(192.0));
        assert!(ghost.is_none());

        // 断连（8→0）：红重影 200ms 内可见；数值 20ms/单位滚降
        cs.on_event(20.0, 8, 0);
        let (v, a, _, ghost) = cs.display(70.0, 0);
        assert_eq!(v, 5, "8 − 50/20 = 5.5 连续插值取整");
        assert_eq!(ghost, Some((50.0, 8)));
        assert!(a > 0.4 && a < 1.0, "压暗中: {a}");

        // 归零时刻（8×20=160ms）后接 FadeOut(100)→0
        let (v2, a2, _, ghost2) = cs.display(280.0, 0);
        assert_eq!(v2, 0);
        assert_eq!(ghost2, None, "重影 200ms 后消失");
        assert!((a2 - 0.0).abs() < 1e-6, "280ms ≥ 160+100 全隐: {a2}");

        // 滚降中被新命中打断：跳回新值 + 重现淡入，重影消失
        cs.on_event(310.0, 0, 1);
        let (v3, a3, pop3, ghost3) = cs.display(312.0, 1);
        assert_eq!(v3, 1);
        assert_eq!(ghost3, None);
        assert_eq!(pop3, Some(2.0));
        assert!(a3 > 0.0 && a3 < 1.0, "再现身 FadeIn 中: {a3}");
    }
}
