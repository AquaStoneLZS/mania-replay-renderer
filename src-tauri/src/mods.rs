//! 回放 mod 的统一识别：`.osr` 头的 legacy mod 位掩码 → 判定/计分/画面所需
//! 的各项开关。位定义抄 lazer 源码 `osu.Game/Beatmaps/Legacy/LegacyMods.cs`
//! （MIT）；lazer 回放在 `.osr` 头里同样写 legacy 掩码，故两端共用。
//!
//! 判定与播放速率用到的 mod 位在这里统一解析（会话、`replay-check`、
//! `render-frame` 同源，预览 = 导出 = 对账）。

use crate::hub::{HubMods, ScoreMode};
use crate::judge::WindowMode;

/// legacy mod 位（lazer `LegacyMods`）。
pub mod bits {
    pub const NO_FAIL: u32 = 1 << 0;
    pub const EASY: u32 = 1 << 1;
    pub const HIDDEN: u32 = 1 << 3;
    pub const HARD_ROCK: u32 = 1 << 4;
    pub const SUDDEN_DEATH: u32 = 1 << 5;
    pub const DOUBLE_TIME: u32 = 1 << 6;
    pub const RELAX: u32 = 1 << 7;
    pub const HALF_TIME: u32 = 1 << 8;
    /// 总与 DT 位同置。
    pub const NIGHTCORE: u32 = 1 << 9;
    pub const FLASHLIGHT: u32 = 1 << 10;
    pub const AUTOPLAY: u32 = 1 << 11;
    pub const SPUN_OUT: u32 = 1 << 12;
    pub const AUTOPILOT: u32 = 1 << 13;
    /// 总与 SD 位同置。
    pub const PERFECT: u32 = 1 << 14;
    pub const KEY4: u32 = 1 << 15;
    pub const KEY5: u32 = 1 << 16;
    pub const KEY6: u32 = 1 << 17;
    pub const KEY7: u32 = 1 << 18;
    pub const KEY8: u32 = 1 << 19;
    pub const FADE_IN: u32 = 1 << 20;
    pub const RANDOM: u32 = 1 << 21;
    pub const CINEMA: u32 = 1 << 22;
    pub const TARGET: u32 = 1 << 23;
    pub const KEY9: u32 = 1 << 24;
    pub const KEY_COOP: u32 = 1 << 25;
    pub const KEY1: u32 = 1 << 26;
    pub const KEY3: u32 = 1 << 27;
    pub const KEY2: u32 = 1 << 28;
    pub const SCORE_V2: u32 = 1 << 29;
    pub const MIRROR: u32 = 1 << 30;
}

use bits::*;

/// 选曲榜单行右侧的 mod 缩写（mania）：stable 的拼接顺序，逗号分隔，NC 吞
/// DT、PF 吞 SD（stable 实机行为）。
pub fn short_string(mods: i32) -> String {
    let has = |bit: u32| mods as u32 & bit != 0;
    let mut out: Vec<&str> = Vec::new();
    if has(SCORE_V2) { out.push("ScoreV2"); }
    if has(CINEMA) { out.push("Cinema"); } else if has(AUTOPLAY) { out.push("Auto"); }
    for (bit, acronym) in [(EASY, "EZ"), (NO_FAIL, "NF"), (HIDDEN, "HD"), (FADE_IN, "FI")] {
        if has(bit) { out.push(acronym); }
    }
    if has(NIGHTCORE) { out.push("NC"); } else if has(DOUBLE_TIME) { out.push("DT"); }
    if has(HALF_TIME) { out.push("HT"); }
    if has(HARD_ROCK) { out.push("HR"); }
    if has(PERFECT) { out.push("PF"); } else if has(SUDDEN_DEATH) { out.push("SD"); }
    if has(FLASHLIGHT) { out.push("FL"); }
    for (bit, acronym) in [
        (KEY1, "1K"), (KEY2, "2K"), (KEY3, "3K"), (KEY4, "4K"), (KEY5, "5K"),
        (KEY6, "6K"), (KEY7, "7K"), (KEY8, "8K"), (KEY9, "9K"),
        (KEY_COOP, "2P"), (RANDOM, "RD"), (MIRROR, "MR"),
    ] {
        if has(bit) { out.push(acronym); }
    }
    out.join(",")
}

/// stable 的 mod 枚举，按位值升序（= `Enum.GetValues` 的遍历顺序，含三个
/// 组合值）：(位值, 枚举名, 显示缩写)。游玩与结算的 mod 图标按此表逐项
/// 取贴图 `selection-mod-<枚举名小写>`；组合值与回放位相交时也占一个位置
/// （贴图通常不存在，画面上是空位）——stable 实机行为。
pub const STABLE_ENUM: [(u32, &str, Option<&str>); 34] = [
    (NO_FAIL, "NoFail", Some("NF")),
    (EASY, "Easy", Some("EZ")),
    (1 << 2, "TouchDevice", Some("TD")),
    (HIDDEN, "Hidden", Some("HD")),
    (HARD_ROCK, "HardRock", Some("HR")),
    (SUDDEN_DEATH, "SuddenDeath", Some("SD")),
    (DOUBLE_TIME, "DoubleTime", Some("DT")),
    (RELAX, "Relax", Some("RX")),
    (HALF_TIME, "HalfTime", Some("HT")),
    (NIGHTCORE, "Nightcore", Some("NC")),
    (FLASHLIGHT, "Flashlight", Some("FL")),
    (AUTOPLAY, "Autoplay", Some("AT")),
    (SPUN_OUT, "SpunOut", Some("SO")),
    (AUTOPILOT, "Relax2", Some("AP")),
    (PERFECT, "Perfect", Some("PF")),
    (KEY4, "Key4", Some("4K")),
    (KEY5, "Key5", Some("5K")),
    (KEY6, "Key6", Some("6K")),
    (KEY7, "Key7", Some("7K")),
    (KEY8, "Key8", Some("8K")),
    (FADE_IN, "FadeIn", Some("FI")),
    (0x0010_0458, "ScoreIncreaseMods", None),
    (RANDOM, "Random", Some("RD")),
    (CINEMA, "Cinema", Some("CN")),
    (TARGET, "Target", Some("TP")),
    (KEY9, "Key9", Some("9K")),
    (KEY_COOP, "KeyCoop", Some("CO")),
    (KEY1, "Key1", Some("1K")),
    (KEY3, "Key3", Some("3K")),
    (KEY2, "Key2", Some("2K")),
    (0x1F0F_8000, "KeyMod", None),
    (SCORE_V2, "ScoreV2", Some("V2")),
    (MIRROR, "Mirror", Some("MR")),
    (0x5F1F_B4BB, "FreeModAllowed", None),
];

/// 一条回放的 mod 集合（legacy 位掩码的只读视图）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReplayMods(pub u32);

impl ReplayMods {
    pub fn has(self, bit: u32) -> bool {
        self.0 & bit != 0
    }

    /// osu 官方 wiki: only SS and S have silver variants under HD, FL or FI.
    pub fn silver_grades(self) -> bool {
        self.has(bits::HIDDEN | bits::FLASHLIGHT | bits::FADE_IN)
    }

    /// 判定窗口缩放：HR ÷1.4、EZ ×1.4（HR 优先，同 stable 的判定窗口链）。
    pub fn window_mode(self) -> WindowMode {
        if self.has(HARD_ROCK) {
            WindowMode::HardRock
        } else if self.has(EASY) {
            WindowMode::Easy
        } else {
            WindowMode::NoMod
        }
    }

    /// 显示用缩写（界面 mod 标签）：按 [`STABLE_ENUM`] 顺序，只取单个 mod，
    /// NC 吞掉 DT、PF 吞掉 SD（stable 图标同规则）。
    pub fn acronyms(self) -> Vec<&'static str> {
        STABLE_ENUM
            .iter()
            .filter(|&&(bit, _, _)| self.has(bit) && !self.shadowed(bit))
            .filter_map(|&(_, _, acronym)| acronym)
            .collect()
    }

    /// NC 存在时 DT 不单列、PF 存在时 SD 不单列。
    pub(crate) fn shadowed(self, bit: u32) -> bool {
        (bit == DOUBLE_TIME && self.has(NIGHTCORE)) || (bit == SUDDEN_DEATH && self.has(PERFECT))
    }

    /// 分数倍率用的 mod（stable 实机行为）：mania 的 V1 倍率只有
    /// NF/EZ/HT 各 ×0.5（HD/HR/DT/FL/FI 不改分）；ScoreV2 下 NF 不扣分。
    /// Also the fallback when no native lazer mod list is available.
    pub fn hub_mods(self, mode: ScoreMode) -> HubMods {
        HubMods {
            easy: self.has(EASY),
            no_fail: self.has(NO_FAIL) && mode != ScoreMode::V2,
            half_time: self.has(HALF_TIME),
            key_mod_multiplier: None,
        }
    }

    pub fn score_multiplier(self, mode: ScoreMode, lazer: Option<f64>) -> f64 {
        if mode == ScoreMode::Lazer {
            if let Some(factor) = lazer {
                return factor;
            }
        }
        crate::hub::mod_multiplier(self.hub_mods(mode))
    }

    /// 掉血难度：HR ×1.4（封顶 10）、EZ ×0.5（osu 官方 wiki：Game modifier）。
    /// The OD on the song-select info line follows the same formula.
    pub fn hp_drain(self, base: f32) -> f64 {
        let hp = f64::from(base);
        if self.has(HARD_ROCK) {
            (hp * 1.4).min(10.0)
        } else if self.has(EASY) {
            hp * 0.5
        } else {
            hp
        }
    }
}
