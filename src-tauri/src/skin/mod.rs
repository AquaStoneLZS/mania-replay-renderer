//! Skin loading.
//!
//! Turns a skin directory into a [`LoadedSkin`]: the resolved
//! [`ManiaLayout`] for one key count plus every element image path, with a
//! `missing` report for the non-blocking fallback UI (fallback layer 3;
//! layer 2 — rendering placeholders — lives in the renderer, and
//! layer 1 — the element-level fallback chain — is the search order in
//! [`elements::search_texture`]).

pub mod anim;
#[cfg(not(target_arch = "wasm32"))]
pub mod builtin;
pub mod elements;
#[cfg(not(target_arch = "wasm32"))]
mod stable_effects;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod hits;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use stable_effects::stable_aller;
pub mod layout;
#[cfg(test)]
mod static_tests;

use std::path::{Path, PathBuf};

use crate::ini_reader;
pub use layout::ManiaLayout;

/// One loadable skin element, resolved to an image path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ElementKind {
    Key { column: usize },
    KeyDown { column: usize },
    Note { column: usize },
    NoteHead { column: usize },
    NoteBody { column: usize },
    NoteTail { column: usize },
    StageLeft,
    StageRight,
    StageBottom,
    StageHint,
    WarningArrow,
    StageLight,
    LightingN,
    LightingL,
    Hit0,
    Hit50,
    Hit100,
    Hit200,
    Hit300,
    Hit300g,
    // ---- hub HUD（[Fonts] 数字字体 + 血条）----
    /// 分数数字 `{ScorePrefix}-{0..9}`。
    ScoreDigit { digit: usize },
    ScoreComma,
    ScoreDot,
    ScorePercent,
    /// Optional `{ScorePrefix}-x` glyph for results counts and max combo.
    ScoreX,
    /// 连击数字 `{ComboPrefix}-{0..9}`（ComboPrefix 缺省 = "score"）。
    ComboDigit { digit: usize },
    /// 血条底/填充（mania 竖置 stage 右下、逆时针 90°、0.7x）。
    ScorebarBg,
    ScorebarColour,
    // ---- 结算场景（布局锚为 x768 值；坐标中冒号后为旧锚，仅参考）----
    /// 整页底图 @ (0, 102:74) TopLeft（Score 框/判定条/Graph 框/等级卡全烤在图里）。
    RankingPanel,
    /// "Ranking" 头图 @ TopRight (W−32, 0) + Fields=8 镜像。
    RankingTitle,
    /// 曲线框 @ (256, 608:576) TopLeft（框体内绘图区固定 (264,616) 298×137.6）。
    RankingGraph,
    /// The fixed root-level result icon, addressed by judgement bucket.
    RankingHit { judgement: usize },
    /// "Max Combo" 标签 @ (8, 500:480) TopLeft（固定不随面板走）。
    RankingMaxCombo,
    /// "Accuracy" 标签 @ (291, 500:480) TopLeft（同上）。
    RankingAccuracy,
    /// FC 徽记 @ Centre (416:320, 688)。
    RankingPerfect,
    /// 背景旋转 overlay @ Centre (W−300, 300:270) + Fields=8，additive，20s/圈。
    RankingBackgroundOverlay,
    /// 大 rank 徽章 `ranking-{X|XH|SH|S|A|B|C|D}` @ Centre (W−192, 320:272) +
    /// Fields=8 镜像（0=SS 1=S 2=A 3=B 4=C 5=D 对齐 hub rank 表；silver=
    /// HD/FI 银牌位 → XH/SH——stable 主名是 X 族，ranking-SS 系旧别名）。
    RankingGrade { grade: usize, silver: bool },
    /// retry 按钮 @ 屏幕右缘 y=576（wiki：回退 pause-retry）。
    RankingRetry,
    /// The replay button is reserved for spectator results. Player results show retry.
    RankingReplay,
    // ---- 选曲场景（锚点 = stable 实机反推 + 皮肤视频对照）----
    /// 顶部横幅（自然宽 1366px，右段 1px 竖条拉伸补满帧宽）。
    SongselectTop,
    /// 底栏横条 @(0,480) BottomLeft 拉满帧宽。
    SongselectBottom,
    /// 万用底板（按钮/排行榜行/tab）。
    MenuButtonBackground,
    /// 无成绩兜底盒。
    SelectionNorecords,
    /// 底栏四钮（+over 悬停帧，静帧只用底图）。
    SelectionMode,
    SelectionMods,
    SelectionRandom,
    SelectionOptions,
    /// 星标（难度行星级）。
    Star,
    /// mania 模式小图标：画在模式钮上方、中心锚（osu 官方 wiki）。投皮常把
    /// 整页顶栏装饰画进这张图（某投皮 @2x 达 4400×2900）。
    ModeManiaSmall,
    ModeMania,
    Countdown(usize),
    /// 前奏跳过钮（游玩右下角，可为动画帧）。
    PlaySkip,
    /// Optional `scoreentry-*` glyph: 0–9, comma, dot, percent, or x.
    ScoreEntryGlyph(usize),
    /// Optional overtake effect layer `scoreboard-explosion-{1,2}`.
    ScoreboardExplosion(usize),
    /// Score-meter arrow: read only from the stable install's built-in
    /// resources, never from a user skin (stable 实机行为).
    EditorRateArrow,
    /// mod 图标 `selection-mod-<枚举名小写>`（游玩右上与结算行；载荷 = mod 位，
    /// 见 `mods::STABLE_ENUM`）。可选元素：缺图不计入 missing，画面以缩写徽章代替。
    ModIcon(u32),
    /// 分组 tab（osu 官方 wiki：142×24、左上锚、按窗宽 4–5 个）。
    SelectionTab,
    /// Optional song-select art. Missing decorations never replace gameplay textures.
    SelectExtra(SelectExtra),
    /// 光标（选曲片头随点击动作移动）。
    Cursor,
    /// 返回钮（选曲/结算左下，粉底白字）。
    MenuBack,
    /// 排行榜行内小徽章 `ranking-{grade}-small`。
    RankingGradeSmall { grade: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum SelectExtra {
    Logo, BackLayer, Forum, CursorMiddle, StarBurst, LevelBar, LevelBackground, SilverX, SilverS,
}

impl SelectExtra {
    pub fn name(self) -> &'static str {
        match self {
            Self::Logo => "menu-osu",
            Self::BackLayer => "back-button-layer",
            Self::Forum => "rank-forum",
            Self::CursorMiddle => "cursormiddle",
            Self::StarBurst => "star2",
            Self::LevelBar => "levelbar",
            Self::LevelBackground => "levelbar-bg",
            Self::SilverX => "ranking-xh-small",
            Self::SilverS => "ranking-sh-small",
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LoadedSkin {
    /// Native display path. Only relative texture keys cross the handover.
    #[serde(skip)]
    pub skin_dir: PathBuf,
    pub layout: ManiaLayout,
    /// Elements found on disk (kind → image file name relative to the skin
    /// root, e.g. "mania/arrows/k_left@2x.png"). Frame-sequence elements
    /// contribute EVERY frame here — this list is the wasm preview's byte
    /// manifest, so a frame absent from `found` silently degrades the
    /// preview to another frame (see commands/preview.rs load_skin_payload).
    pub found: Vec<(ElementKind, PathBuf)>,
    /// Elements missing from the skin, with the file names that were
    /// probed — feeds the non-blocking "皮肤缺这些元素，将用保底渲染" hint.
    pub missing: Vec<(ElementKind, Vec<String>)>,
    /// Frame sequences (stable `-N` animation naming), ordered frame 0..n.
    /// An entry here takes draw priority over the same kind's `found`
    /// static (frames-only elements contribute no static entry).
    pub anims: Vec<(ElementKind, Vec<PathBuf>)>,
    /// Stacked loads only: elements none of the user's skins provide, so
    /// they come from the bottom layer (the built-in default skin).
    pub from_base: Vec<ElementKind>,
    /// The selected element comes from the local client, not a custom skin.
    pub from_stable: Vec<ElementKind>,
    /// First invalid local default file that ruled out each element.
    pub rejected_stable: Vec<(ElementKind, PathBuf)>,
    pub results_wide: bool,
    pub results_score_overlap: i32,
}

impl LoadedSkin {
    /// The image path for an element, if the skin provides it.
    pub fn path_of(&self, kind: &ElementKind) -> Option<&Path> {
        self.found
            .iter()
            .find(|(k, _)| k == kind)
            .map(|(_, p)| p.as_path())
    }
}

/// Load a skin directory for a given key count. A missing skin.ini (or a
/// missing `[Mania]` section for the key count) yields the default layout —
/// matching stable's fallback to the default skin — and all elements are
/// then resolved by their default names.
/// 皮肤目录递归文件索引（native）：键 = 相对路径小写，值 = 相对路径。
/// stable 按"皮肤根目录 + 相对路径"精确取图（Windows 不分大小写），不会
/// 到别的子目录按文件名找（stable 实机行为）——某皮肤 4K 段的
/// `mania-stage-bottom` 不会命中 7K 专用子目录 `mania/arrows7k/` 下的
/// 同名文件。
#[cfg(not(target_arch = "wasm32"))]
pub fn file_index(skin_dir: &Path) -> std::collections::HashMap<String, PathBuf> {
    let mut index = std::collections::HashMap::new();
    let mut queue = std::collections::VecDeque::new();
    queue.push_back((skin_dir.to_path_buf(), String::new()));
    while let Some((dir, rel)) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<_> = entries.flatten().collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if ft.is_dir() {
                queue.push_back((dir.join(&name), path));
            } else {
                index
                    .entry(path.to_lowercase())
                    .or_insert_with(|| PathBuf::from(&path));
            }
        }
    }
    index
}

/// 分批加载家族归属：0=游玩（构造批），1=结算（后台批 2），2=选曲
/// （后台批 3）。判据 = 元素种类，与解析解耦。**逐变体显式臂**（无 `_ =>`
/// 通配——新增 ElementKind 时此处在编译期报漏）。
pub fn family_of(kind: &ElementKind) -> u8 {
    match kind {
        // ---- 游玩族（0）：判定/轨道/字体/血条 ----
        ElementKind::Key { .. }
        | ElementKind::KeyDown { .. }
        | ElementKind::Note { .. }
        | ElementKind::NoteHead { .. }
        | ElementKind::NoteBody { .. }
        | ElementKind::NoteTail { .. }
        | ElementKind::StageLeft
        | ElementKind::StageRight
        | ElementKind::StageBottom
        | ElementKind::StageHint
        | ElementKind::WarningArrow
        | ElementKind::StageLight
        | ElementKind::LightingN
        | ElementKind::LightingL
        | ElementKind::Hit0
        | ElementKind::Hit50
        | ElementKind::Hit100
        | ElementKind::Hit200
        | ElementKind::Hit300
        | ElementKind::Hit300g
        | ElementKind::ScoreDigit { .. }
        | ElementKind::ScoreComma
        | ElementKind::ScoreDot
        | ElementKind::ScorePercent
        | ElementKind::ScoreX
        | ElementKind::ComboDigit { .. }
        | ElementKind::ScorebarBg
        | ElementKind::ScorebarColour
        | ElementKind::Countdown(_)
        | ElementKind::PlaySkip
        | ElementKind::ScoreEntryGlyph(_)
        | ElementKind::ScoreboardExplosion(_)
        | ElementKind::EditorRateArrow
        // The leaderboard needs the shared row texture on the first play frame.
        | ElementKind::MenuButtonBackground => 0,
        // ---- 结算族（1，后台批 2）----
        ElementKind::RankingPanel
        | ElementKind::RankingTitle
        | ElementKind::RankingGraph
        | ElementKind::RankingHit { .. }
        | ElementKind::RankingMaxCombo
        | ElementKind::RankingAccuracy
        | ElementKind::RankingPerfect
        | ElementKind::RankingBackgroundOverlay
        | ElementKind::RankingGrade { .. }
        | ElementKind::RankingRetry
        | ElementKind::RankingReplay
        | ElementKind::ModIcon(_) => 1,
        // ---- 选曲族（2，后台批 3）----
        ElementKind::SongselectTop
        | ElementKind::SongselectBottom
        | ElementKind::SelectionNorecords
        | ElementKind::SelectionMode
        | ElementKind::SelectionMods
        | ElementKind::SelectionRandom
        | ElementKind::SelectionOptions
        | ElementKind::Star
        | ElementKind::ModeManiaSmall
        | ElementKind::ModeMania
        | ElementKind::SelectionTab
        | ElementKind::SelectExtra(_)
        | ElementKind::Cursor
        // Results uses it too: the select batch always arrives first.
        | ElementKind::MenuBack
        | ElementKind::RankingGradeSmall { .. } => 2,
    }
}

/// Load a single directory without the default layers.
#[cfg(not(target_arch = "wasm32"))]
pub fn load(skin_dir: &Path, keys: usize) -> LoadedSkin {    let index = file_index(skin_dir);
    let read = |rel: &str| {
        // 探测名小写化后按相对路径查索引（大小写不敏感，同 stable）。
        let key = rel.to_lowercase().replace('\\', "/");
        index
            .get(&key)
            .and_then(|p| std::fs::read(skin_dir.join(p)).ok())
    };
    let mut skin = load_with(&read, keys);
    skin.skin_dir = skin_dir.to_path_buf();
    skin
}

/// Host-agnostic skin loading: element resolution runs against a `probe`
/// that maps a relative file name to its bytes (native filesystem or the
/// wasm preview's byte map).
pub fn load_with(probe: elements::Probe, keys: usize) -> LoadedSkin {
    let mut skin = load_elements(probe, keys, None);
    if let Some(name) = score_x_texture(probe, &skin.layout.score_prefix) {
        skin.found.push((ElementKind::ScoreX, PathBuf::from(name)));
    }
    skin
}

fn score_x_texture(probe: elements::Probe, score_prefix: &str) -> Option<String> {
    elements::search_texture(probe, &format!("{score_prefix}-x"), None).ok()
}

fn load_elements(probe: elements::Probe, keys: usize, results_wide: Option<bool>) -> LoadedSkin {
    let ini_text = probe("skin.ini")
        .map(|b| {
            // Legacy skins are often ANSI/GBK: lossy decoding keeps the
            // ASCII structure (all keys/values that matter) instead of
            // discarding the whole file on one invalid byte.
            String::from_utf8_lossy(&b).into_owned()
        })
        .unwrap_or_default();
    let sections = ini_reader::read_skin_ini_text(&ini_text);
    let layout = ManiaLayout::resolve(&sections, keys);
    // No skin.ini means the latest version; a skin.ini without `Version`
    // means 1.0 (stable 实机行为).
    let results_wide = results_wide.unwrap_or_else(|| ini_text.is_empty() || {
        sections.iter()
            .find(|s| s.section.eq_ignore_ascii_case("General"))
            .and_then(|s| s.keys.get("Version"))
            .is_some_and(|v| {
                let v = v.trim();
                v.eq_ignore_ascii_case("latest") || v.parse::<f32>().is_ok_and(|value| value > 1.0)
            })
    });
    let results_score_overlap = layout.score_overlap;
    // A [Mania] image path that fails to load falls back to the element's
    // default name, which then takes the normal lookup, frames included
    // (stable 实机行为). Example: a skin pointing `StageLeft:
    // mania/stage/70/stageleft` at an absent file shows the root
    // `mania-stage-left@2x.png`.
    let defaults = ManiaLayout::default_for(keys);
    let or_default = |custom: &str, default: &str| -> String {
        let missing = elements::normalise_key(custom) != elements::normalise_key(default)
            && elements::search_element(probe, custom, None).is_err();
        if missing { default } else { custom }.to_string()
    };

    let mut found = Vec::new();
    let mut missing = Vec::new();
    let mut anims = Vec::new();
    let mut resolve =
        |kind: ElementKind, name: &str, fallback: Option<&str>| {
            // osu 官方 wiki (Skinning/osu!mania, Skinning/Interface) and lazer 源码:
            // osu.Game.Rulesets.Mania/Skinning/Legacy/Legacy{StageBackground,HitTarget}.cs
            // and osu.Game/Screens/RankingV2/Legacy/LegacyRanking{Grade,Panel}.cs.
            // These lookups use the literal texture name, even if it ends in "-0".
            let source = match kind {
                ElementKind::StageLeft | ElementKind::StageRight | ElementKind::StageHint
                | ElementKind::RankingPanel | ElementKind::RankingTitle | ElementKind::RankingGraph
                | ElementKind::RankingGrade { .. }
                | ElementKind::RankingGradeSmall { .. } => elements::search_texture(probe, name, fallback)
                    .map(elements::ElementSource::Single),
                // osu 官方 wiki (Skinning/Interface, Ranking screen): only frame zero is shown.
                ElementKind::RankingMaxCombo | ElementKind::RankingAccuracy | ElementKind::RankingPerfect =>
                    elements::search_texture(probe, &format!("{name}-0"), Some(name))
                        .map(elements::ElementSource::Single),
                _ => elements::search_element(probe, name, fallback),
            };
            match source {
                Ok(elements::ElementSource::Single(path)) => {
                    found.push((kind, PathBuf::from(path)));
                }
                Ok(elements::ElementSource::Frames(frames)) => {
                    for name in &frames {
                        found.push((kind.clone(), PathBuf::from(name)));
                    }
                    anims.push((kind, frames.into_iter().map(PathBuf::from).collect()));
                }
                Err(tried) => missing.push((kind, tried)),
            }
        };

    for col in 0..keys {
        let key = or_default(&layout.key_image[col], &defaults.key_image[col]);
        let key_down = or_default(&layout.key_image_down[col], &defaults.key_image_down[col]);
        let note = or_default(&layout.note_image[col], &defaults.note_image[col]);
        let head = or_default(&layout.note_head[col], &defaults.note_head[col]);
        let body = or_default(&layout.note_body[col], &defaults.note_body[col]);
        let tail = or_default(&layout.note_tail[col], &defaults.note_tail[col]);
        resolve(ElementKind::Key { column: col }, &key, None);
        resolve(
            ElementKind::KeyDown { column: col },
            &key_down,
            Some(&key), // pressed falls back to idle
        );
        resolve(ElementKind::Note { column: col }, &note, None);
        // LN elements fall back to their column's note image when absent
        // (the osu! wiki: "by default, the head notes are used instead");
        // the body additionally falls back to the head.
        resolve(ElementKind::NoteHead { column: col }, &head, Some(&note));
        resolve(ElementKind::NoteBody { column: col }, &body, Some(&head));
        resolve(ElementKind::NoteTail { column: col }, &tail, Some(&head));
    }
    // ---- hub HUD 元素（数字字体走 [Fonts] 前缀；血条为固定全局名）----
    for digit in 0..=9usize {
        resolve(
            ElementKind::ScoreDigit { digit },
            &format!("{}-{digit}", layout.score_prefix),
            None,
        );
    }
    resolve(
        ElementKind::ScoreComma,
        &format!("{}-comma", layout.score_prefix),
        None,
    );
    resolve(
        ElementKind::ScoreDot,
        &format!("{}-dot", layout.score_prefix),
        None,
    );
    resolve(
        ElementKind::ScorePercent,
        &format!("{}-percent", layout.score_prefix),
        None,
    );
    for digit in 0..=9usize {
        resolve(
            ElementKind::ComboDigit { digit },
            &format!("{}-{digit}", layout.combo_prefix),
            None,
        );
    }
    // 血条：全局元素（无 [Mania] 键、位置硬编码——stable 语义）。
    resolve(ElementKind::ScorebarBg, "scorebar-bg", None);
    resolve(ElementKind::ScorebarColour, "scorebar-colour", None);

    resolve(ElementKind::StageLeft, &layout.stage_left, Some(&defaults.stage_left));
    resolve(ElementKind::StageRight, &layout.stage_right, Some(&defaults.stage_right));
    resolve(ElementKind::StageHint, &layout.stage_hint, Some(&defaults.stage_hint));
    for (kind, custom, default) in [
        (ElementKind::StageBottom, &layout.stage_bottom, &defaults.stage_bottom),
        (ElementKind::StageLight, &layout.stage_light, &defaults.stage_light),
        (ElementKind::LightingN, &layout.lighting_n, &defaults.lighting_n),
        (ElementKind::LightingL, &layout.lighting_l, &defaults.lighting_l),
        (ElementKind::Hit0, &layout.hit_0, &defaults.hit_0),
        (ElementKind::Hit50, &layout.hit_50, &defaults.hit_50),
        (ElementKind::Hit100, &layout.hit_100, &defaults.hit_100),
        (ElementKind::Hit200, &layout.hit_200, &defaults.hit_200),
        (ElementKind::Hit300, &layout.hit_300, &defaults.hit_300),
        (ElementKind::Hit300g, &layout.hit_300g, &defaults.hit_300g),
    ] {
        resolve(kind, &or_default(custom, default), None);
    }

    // ---- 结算场景：固定全局名（无 [Mania] 键——stable 语义）。
    // 缺元素走暗色 fallback 块，不阻塞。
    resolve(ElementKind::RankingPanel, "ranking-panel", None);
    resolve(ElementKind::RankingTitle, "ranking-title", None);
    resolve(ElementKind::RankingGraph, "ranking-graph", None);
    resolve(ElementKind::RankingMaxCombo, "ranking-maxcombo", None);
    resolve(ElementKind::RankingAccuracy, "ranking-accuracy", None);
    resolve(ElementKind::RankingPerfect, "ranking-perfect", None);
    resolve(
        ElementKind::RankingBackgroundOverlay,
        "ranking-background-overlay",
        None,
    );
    // 等第命名族：stable 主名 X/XH/SH/S/A–D（X=SS、XH=银 SS=SS+HD/FI、
    // SH=银 S）；ranking-SS 为旧别名（实机皮肤两族并存）。
    // 银牌位由场景装配按回放 mods 传入。
    let grade_name = |grade: usize, silver: bool| -> (String, Option<&'static str>) {
        match (grade, silver) {
            (0, false) => ("ranking-x".into(), Some("ranking-ss")),
            (0, true) => ("ranking-xh".into(), None),
            (1, false) => ("ranking-s".into(), None),
            (1, true) => ("ranking-sh".into(), None),
            (2, _) => ("ranking-a".into(), None),
            (3, _) => ("ranking-b".into(), None),
            (4, _) => ("ranking-c".into(), None),
            _ => ("ranking-d".into(), None),
        }
    };
    for (grade, silver) in [
        (0usize, false),
        (0, true),
        (1, false),
        (1, true),
        (2, false),
        (3, false),
        (4, false),
        (5, false),
    ] {
        let (name, fallback) = grade_name(grade, silver);
        resolve(ElementKind::RankingGrade { grade, silver }, &name, fallback);
    }

    // ---- 选曲场景：固定全局名。
    resolve(ElementKind::SongselectTop, "songselect-top", None);
    resolve(ElementKind::SongselectBottom, "songselect-bottom", None);
    resolve(
        ElementKind::MenuButtonBackground,
        "menu-button-background",
        None,
    );
    resolve(ElementKind::SelectionNorecords, "selection-norecords", None);
    resolve(ElementKind::SelectionMode, "selection-mode", None);
    resolve(ElementKind::SelectionMods, "selection-mods", None);
    resolve(ElementKind::SelectionRandom, "selection-random", None);
    resolve(ElementKind::SelectionOptions, "selection-options", None);
    resolve(ElementKind::Star, "star", None);
    resolve(ElementKind::ModeManiaSmall, "mode-mania-small", None);
    resolve(ElementKind::ModeMania, "mode-mania", None);
    for (index, name) in crate::intro::COUNTDOWN_IMAGES.into_iter().enumerate() {
        resolve(ElementKind::Countdown(index), name, None);
    }
    resolve(ElementKind::PlaySkip, "play-skip", None);
    for (index, name) in crate::gpu::scoreboard_draw::GLYPH_NAMES.into_iter().enumerate() {
        resolve(ElementKind::ScoreEntryGlyph(index), &format!("scoreentry-{name}"), None);
    }
    for n in [1, 2] {
        resolve(ElementKind::ScoreboardExplosion(n), &format!("scoreboard-explosion-{n}"), None);
    }
    for &(bit, name, acronym) in crate::mods::STABLE_ENUM.iter() {
        if acronym.is_some() {
            let file = format!("selection-mod-{}", name.to_lowercase());
            resolve(ElementKind::ModIcon(bit), &file, None);
        }
    }
    resolve(ElementKind::SelectionTab, "selection-tab", None);
    resolve(ElementKind::Cursor, "cursor", None);
    resolve(ElementKind::MenuBack, "menu-back", None);
    // 小徽章同族（排行榜行内）：SS 行主名 x-small、旧名 ss-small 作回退；
    // 行级银牌位需要 scores.db 的 mods，暂不支持。
    for (grade, name) in [
        (0usize, "x"),
        (1, "s"),
        (2, "a"),
        (3, "b"),
        (4, "c"),
        (5, "d"),
    ] {
        let fallback = (grade == 0).then_some("ranking-ss-small");
        resolve(
            ElementKind::RankingGradeSmall { grade },
            &format!("ranking-{name}-small"),
            fallback,
        );
    }
    // Optional static textures, including fully transparent skin overrides.
    use SelectExtra::*;
    for extra in [Logo, BackLayer, Forum, CursorMiddle, StarBurst, LevelBar, LevelBackground, SilverX, SilverS] {
        if matches!(extra, Logo | BackLayer) && ini_text.as_bytes() != STABLE_DEFAULT_INI {
            continue;
        }
        if let Ok(path) = elements::search_texture(probe, extra.name(), None) {
            found.push((ElementKind::SelectExtra(extra), PathBuf::from(path)));
        }
    }
    // The warning arrow uses a single image (osu! wiki).
    match elements::search_texture(probe, &layout.warning_arrow, Some(&defaults.warning_arrow)) {
        Ok(path) => found.push((ElementKind::WarningArrow, PathBuf::from(path))),
        Err(tried) => missing.push((ElementKind::WarningArrow, tried)),
    }
    for (judgement, suffix) in ["300g", "300", "200", "100", "50", "0"].into_iter().enumerate() {
        let name = format!("mania-hit{suffix}");
        let kind = ElementKind::RankingHit { judgement };
        match elements::search_texture(probe, &format!("{name}-0"), Some(&name)) {
            Ok(path) => found.push((kind, PathBuf::from(path))),
            Err(tried) => missing.push((kind, tried)),
        }
    }
    let (replay_name, replay_fallback) = if results_wide {
        ("pause-replay", None)
    } else {
        ("ranking-replay", Some("pause-replay"))
    };
    for (kind, name, fallback) in [
        (ElementKind::RankingRetry, "ranking-retry", Some("pause-retry")),
        (ElementKind::RankingReplay, replay_name, replay_fallback),
    ] {
        match elements::search_texture(probe, name, fallback) {
            Ok(path) => found.push((kind, PathBuf::from(path))),
            Err(tried) => missing.push((kind, tried)),
        }
    }
    // These elements are optional and do not appear in the missing-assets report.
    missing.retain(|(kind, _)| !matches!(
        kind,
        ElementKind::ModIcon(_) | ElementKind::ScoreEntryGlyph(_) | ElementKind::ScoreboardExplosion(_)
    ));

    LoadedSkin {
        skin_dir: PathBuf::new(),
        layout,
        found,
        missing,
        anims,
        from_base: Vec::new(),
        from_stable: Vec::new(),
        rejected_stable: Vec::new(),
        results_wide,
        results_score_overlap,
    }
}

/// Byte-map key of `rel` inside skin layer `layer` (0 = highest priority).
pub fn layer_key(layer: usize, rel: &str) -> String {
    format!("skin{layer}/{rel}")
}

pub(crate) const SELECTION: &str = "__skin_selection__";

/// Raw maps can still be resolved directly. A reduced map must use its
/// selection: a shared first frame cannot prove that an animation was valid.
pub(crate) fn load_selection(probe: elements::Probe, keys: usize) -> Result<LoadedSkin, String> {
    let Some(bytes) = probe(SELECTION) else {
        return Ok(load_stack(probe, keys));
    };
    let skin: LoadedSkin = serde_json::from_slice(&bytes)
        .map_err(|e| format!("invalid skin selection: {e}"))?;
    if skin.layout.keys != keys {
        return Err(format!("skin selection is for {} keys, expected {keys}", skin.layout.keys));
    }
    Ok(skin)
}

/// (kind, resource name, source dll part). The part selects
/// `osu!{part}.dll` and its `osu_{part}.ResourcesStore.resources`.
const STABLE_EFFECTS: [(ElementKind, &str, &str); 4] = [
    (ElementKind::RankingBackgroundOverlay, "ranking-background-overlay", "ui"),
    (ElementKind::ScoreboardExplosion(1), "scoreboard-explosion-1", "gameplay"),
    (ElementKind::ScoreboardExplosion(2), "scoreboard-explosion-2", "gameplay"),
    (ElementKind::EditorRateArrow, "editor-rate-arrow", "ui"),
];

// Identify the local default layer while probing the complete stack.
const STABLE_DEFAULT_INI: &[u8] = b"[General]\nName: osu!stable (local resources)\nVersion: latest\n";

/// Load a skin stack (like resource packs: the top layer wins). Each
/// element resolves inside one layer with that layer's own skin.ini names
/// and in-skin fallbacks, so an animation never mixes frames from two
/// skins; a layer lacking the element hands it to the next one. The
/// `[Mania]` layout (with the rest of the ini settings) comes whole from
/// the first layer that has a section for this key count, else from the
/// bottom layer. Found names carry their layer prefix, so the renderer
/// reads them through the same `probe`. A map without layer keys loads as
/// one unlayered skin.
/// The results suffix keeps the top layer's score prefix in every lookup.
pub fn load_stack(probe: elements::Probe, keys: usize) -> LoadedSkin {
    resolve_stack(probe, keys, |_| true)
}

// The native host probes the DLL index cheaply, then validates only images
// that won against all user skins. A bad frame rejects the entire animation.
fn resolve_stack(probe: elements::Probe, keys: usize, valid: impl Fn(&str) -> bool) -> LoadedSkin {
    let count = (0..)
        .take_while(|&i| probe(&layer_key(i, "skin.ini")).is_some())
        .count();
    if count == 0 {
        return load_with(probe, keys);
    }
    let mut stable_layer = None;
    let mut active_text = None;
    let mut inactive_text = None;
    let mut results_wide = None;
    let layers: Vec<(LoadedSkin, bool)> = (0..count)
        .map(|i| {
            let layer_probe = |rel: &str| probe(&layer_key(i, rel));
            let ini = probe(&layer_key(i, "skin.ini")).unwrap_or_default();
            if i + 2 == count && ini == STABLE_DEFAULT_INI {
                stable_layer = Some(i);
            }
            let sections = ini_reader::read_skin_ini_text(&String::from_utf8_lossy(&ini));
            let skin = load_elements(&layer_probe, keys, results_wide);
            // Global colours belong to the first layer specifying each
            // value, independently of the first matching Mania layout.
            if let Some(colours) = sections.iter().find(|s| s.section.eq_ignore_ascii_case("Colours")) {
                if colours.keys.contains_key("SongSelectActiveText") {
                    active_text.get_or_insert(skin.layout.song_select_active_text);
                }
                if colours.keys.contains_key("SongSelectInactiveText") {
                    inactive_text.get_or_insert(skin.layout.song_select_inactive_text);
                }
            }
            results_wide = Some(skin.results_wide);
            (skin, ManiaLayout::has_section(&sections, keys))
        })
        .collect();
    let user_layers = stable_layer.unwrap_or(count - 1);
    let layout_from = layers.iter().position(|(_, has)| *has).unwrap_or(count - 1);
    let mut layout = layers[layout_from].0.layout.clone();
    if let Some(colour) = active_text { layout.song_select_active_text = colour; }
    if let Some(colour) = inactive_text { layout.song_select_inactive_text = colour; }
    let prefixed = |i: usize, name: &Path| PathBuf::from(layer_key(i, &name.to_string_lossy()));

    // Original effects travel outside the skin layers. Include them even
    // when the byte map omits the corresponding optional fallback texture.
    let stable_effects: Vec<_> = STABLE_EFFECTS.iter().filter_map(|(kind, name, _)| {
        elements::search_texture(probe, &format!("__stable_fx/{name}"), None)
            .ok().map(|path| (kind, PathBuf::from(path)))
    }).collect();

    // Keep the bottom layer's order and append effects without fallbacks.
    let bottom = &layers[count - 1].0;
    let mut kinds: Vec<ElementKind> = Vec::new();
    for kind in bottom.found.iter().map(|(k, _)| k)
        .chain(bottom.missing.iter().map(|(k, _)| k))
        .chain(stable_effects.iter().map(|(kind, _)| *kind))
    {
        if !kinds.contains(kind) {
            kinds.push(kind.clone());
        }
    }

    // Optional elements never enter `missing`. Include kinds provided
    // only by upper layers, preserving the bottom layer's order (§25).
    for (layer, _) in &layers[..count - 1] {
        for (kind, _) in &layer.found {
            if !kinds.contains(kind) {
                kinds.push(kind.clone());
            }
        }
    }

    let mut out = LoadedSkin {
        skin_dir: PathBuf::new(),
        layout,
        found: Vec::new(),
        missing: Vec::new(),
        anims: Vec::new(),
        from_base: Vec::new(),
        from_stable: Vec::new(),
        rejected_stable: Vec::new(),
        results_wide: layers[0].0.results_wide,
        results_score_overlap: layers[0].0.results_score_overlap,
    };
    for kind in kinds {
        if let Some((_, path)) = stable_effects.iter().find(|(effect, _)| **effect == kind) {
            out.found.push((kind, path.clone()));
            continue;
        }
        let first = if kind == ElementKind::RankingBackgroundOverlay { count - 1 } else { 0 };
        let source = (first..count).find(|&i| {
            let mut files = layers[i].0.found.iter().filter(|(k, _)| *k == kind).peekable();
            if files.peek().is_none() {
                return false;
            }
            if Some(i) == stable_layer
                && let Some((_, path)) = files.find(|(_, p)| !valid(&p.to_string_lossy()))
            {
                out.rejected_stable.push((kind.clone(), prefixed(i, path)));
                return false;
            }
            true
        });
        let Some(i) = source else {
            let tried = layers[count - 1]
                .0
                .missing
                .iter()
                .find(|(k, _)| *k == kind)
                .map(|(_, t)| t.clone())
                .unwrap_or_default();
            out.missing.push((kind, tried));
            continue;
        };
        // A custom cursor is complete without the client cross. The
        // client back mask is only used when no custom button was supplied.
        if Some(i) == stable_layer {
            let parent = match kind {
                ElementKind::SelectExtra(SelectExtra::CursorMiddle) => Some(ElementKind::Cursor),
                ElementKind::SelectExtra(SelectExtra::BackLayer) => Some(ElementKind::MenuBack),
                _ => None,
            };
            if parent.is_some_and(|p| layers[..i].iter().any(|(s, _)| s.path_of(&p).is_some())) {
                continue;
            }
        }
        let skin = &layers[i].0;
        for (k, name) in &skin.found {
            if *k == kind {
                out.found.push((kind.clone(), prefixed(i, name)));
            }
        }
        if let Some((_, frames)) = skin.anims.iter().find(|(k, _)| *k == kind) {
            out.anims.push((kind.clone(), frames.iter().map(|f| prefixed(i, f)).collect()));
        }
        // Optional elements stay out of the report, as in `load_with`.
        let optional = matches!(
            kind,
            ElementKind::ModIcon(_) | ElementKind::ScoreEntryGlyph(_) | ElementKind::ScoreboardExplosion(_)
                | ElementKind::RankingBackgroundOverlay | ElementKind::SelectExtra(_)
        );
        if Some(i) == stable_layer {
            out.from_stable.push(kind);
        } else if i == count - 1 && user_layers > 0 && !optional {
            out.from_base.push(kind);
        }
    }

    let score_prefix = &layers[0].0.layout.score_prefix;
    for i in 0..count {
        let layer_probe = |rel: &str| probe(&layer_key(i, rel));
        if let Some(name) = score_x_texture(&layer_probe, score_prefix) {
            if Some(i) == stable_layer {
                if !valid(&name) {
                    out.rejected_stable.push((ElementKind::ScoreX, prefixed(i, Path::new(&name))));
                    continue;
                }
                out.from_stable.push(ElementKind::ScoreX);
            }
            out.found.push((ElementKind::ScoreX, PathBuf::from(layer_key(i, &name))));
            break;
        }
    }
    out
}

/// Which skin to consult after the last user skin. Green remains the last resort.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StableSkinSource {
    #[default]
    Auto,
    Builtin,
}

#[cfg(not(target_arch = "wasm32"))]
impl std::str::FromStr for StableSkinSource {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "auto" => Ok(Self::Auto),
            "builtin" => Ok(Self::Builtin),
            _ => Err("--stable-skin-source needs auto|builtin"),
        }
    }
}

/// Resolved before skin discovery, independently of the output dimensions.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextureMode {
    #[default]
    Hd,
    /// Manual SD preference keeps HD-only custom sprites visible.
    Sd,
    /// osu 官方 wiki: Skinning/FAQ, HD images. Stable ignores external HD sprites in SD mode.
    SdStrict,
}

#[cfg(not(target_arch = "wasm32"))]
impl std::str::FromStr for TextureMode {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "hd" => Ok(Self::Hd),
            "sd" => Ok(Self::Sd),
            "sd-strict" => Ok(Self::SdStrict),
            _ => Err("--texture-mode needs hd|sd|sd-strict"),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl TextureMode {
    /// Restrict only the current external layer. The byte map keeps the exact
    /// selected path so WASM can resolve sprites and deferred frames identically.
    fn skip_hd(self, name: &str, index: &std::collections::HashMap<String, PathBuf>) -> bool {
        if self == Self::Hd {
            return false;
        }
        let Some(stem) = name.rsplit_once('.').and_then(|(stem, _)| stem.strip_suffix("@2x")) else {
            return false;
        };
        self == Self::SdStrict || ["png", "jpg", "tif", "tiff"].iter()
            .any(|ext| index.contains_key(&format!("{stem}.{ext}")))
    }
}

/// One native skin stack: user directories, optional local stable resources,
/// then the built-in default skin. [`SkinStack::read`] serves
/// the [`layer_key`] namespace that [`load_stack`] probes.
#[cfg(not(target_arch = "wasm32"))]
pub struct SkinStack {
    dirs: Vec<(PathBuf, std::collections::HashMap<String, PathBuf>)>,
    stable_effects: std::collections::HashMap<String, Vec<u8>>,
    stable_defaults: Option<stable_effects::StableDefaults>,
    texture_mode: TextureMode,
}

#[cfg(not(target_arch = "wasm32"))]
impl SkinStack {
    /// Directories that do not exist are skipped.
    pub fn new(dirs: &[PathBuf]) -> SkinStack {
        SkinStack {
            dirs: dirs
                .iter()
                .filter(|d| d.is_dir())
                .map(|d| (d.clone(), file_index(d)))
                .collect(),
            stable_effects: Default::default(),
            stable_defaults: None,
            texture_mode: TextureMode::default(),
        }
    }

    pub fn with_texture_mode(mut self, mode: TextureMode) -> Self {
        self.texture_mode = mode;
        self
    }

    pub fn with_stable_effects(mut self, root: &Path) -> Self {
        self.stable_effects = stable_effects::load(root, self.texture_mode);
        self
    }

    pub fn with_default_source(mut self, root: &Path, source: StableSkinSource) -> Self {
        self.stable_defaults = match source {
            StableSkinSource::Auto => stable_effects::defaults(root),
            StableSkinSource::Builtin => None,
        };
        self
    }

    pub fn has_stable_defaults(&self) -> bool {
        self.stable_defaults.is_some()
    }

    /// Number of layers, the built-in default included.
    pub fn layers(&self) -> usize {
        self.dirs.len() + usize::from(self.has_stable_defaults()) + 1
    }

    /// Bytes for one `skinN/<rel>` key. A layer's `skin.ini` always reads
    /// (empty when the skin has none) so the layer count stays visible.
    pub fn read(&self, key: &str) -> Option<Vec<u8>> {
        self.lookup(key, false)
    }

    fn lookup(&self, key: &str, probe_only: bool) -> Option<Vec<u8>> {
        if let Some(bytes) = self.stable_effects.get(key) {
            return Some(bytes.clone());
        }
        let (layer, rel) = key.strip_prefix("skin")?.split_once('/')?;
        let layer: usize = layer.parse().ok()?;
        let rel = rel.to_lowercase().replace('\\', "/");
        match self.dirs.get(layer) {
            Some((dir, index)) => {
                let read = |p: &PathBuf| std::fs::read(dir.join(p)).ok();
                if rel == "skin.ini" {
                    return Some(index.get(&rel).and_then(read).unwrap_or_default());
                }
                let path = index.get(&rel)?;
                if self.texture_mode.skip_hd(&rel, index) {
                    return None;
                }
                read(path)
            }
            None if layer == self.layers() - 1 => {
                let bytes = builtin::read(&rel)?;
                Some(if probe_only && rel != "skin.ini" { Vec::new() } else { bytes.to_vec() })
            }
            None if layer == self.dirs.len() => {
                let defaults = self.stable_defaults.as_ref()?;
                if rel == "skin.ini" {
                    return Some(STABLE_DEFAULT_INI.to_vec());
                }
                if probe_only {
                    return defaults.contains(&rel, self.texture_mode).then(Vec::new);
                }
                defaults.read(&rel, self.texture_mode)
            }
            None => None,
        }
    }

    pub fn load(&self, keys: usize) -> LoadedSkin {
        resolve_stack(&|key| self.lookup(key, true), keys, |rel| {
            self.stable_defaults.as_ref().is_some_and(|s| s.validate(rel, self.texture_mode))
        })
    }

    /// The first file among `names` (skin-root level, tried in order) in
    /// the highest layer that has any of them, with the name that matched.
    /// Used for skin sounds; the built-in default ships none.
    pub fn find_file<'n>(&self, names: &[&'n str]) -> Option<(&'n str, PathBuf)> {
        self.dirs.iter().find_map(|(dir, index)| {
            names.iter().find_map(|name| {
                index.get(&name.to_lowercase()).map(|path| (*name, dir.join(path)))
            })
        })
    }
}

/// 全变体清单（测试辅助）：ElementKind 每个变体一个样本。显式臂 match
/// 的编译期完备性 + 本清单的对拍 = 双保险。
#[cfg(test)]
pub(crate) fn all_kinds() -> Vec<ElementKind> {
    use ElementKind::*;
    vec![
        Key { column: 0 },
        KeyDown { column: 0 },
        Note { column: 0 },
        NoteHead { column: 0 },
        NoteBody { column: 0 },
        NoteTail { column: 0 },
        StageLeft,
        StageRight,
        StageBottom,
        StageHint,
        WarningArrow,
        StageLight,
        LightingN,
        LightingL,
        Hit0,
        Hit50,
        Hit100,
        Hit200,
        Hit300,
        Hit300g,
        ScoreDigit { digit: 0 },
        ScoreComma,
        ScoreDot,
        ScorePercent,
        ScoreX,
        ComboDigit { digit: 0 },
        ScorebarBg,
        ScorebarColour,
        RankingPanel,
        RankingTitle,
        RankingGraph,
        RankingHit { judgement: 0 },
        RankingMaxCombo,
        RankingAccuracy,
        RankingPerfect,
        RankingBackgroundOverlay,
        RankingGrade { grade: 0, silver: false },
        RankingRetry,
        RankingReplay,
        SongselectTop,
        SongselectBottom,
        MenuButtonBackground,
        SelectionNorecords,
        SelectionMode,
        SelectionMods,
        SelectionRandom,
        SelectionOptions,
        Star,
        ModeManiaSmall,
        ModeMania,
        Countdown(0),
        PlaySkip,
        ScoreEntryGlyph(0),
        ScoreboardExplosion(1),
        EditorRateArrow,
        ModIcon(1),
        SelectionTab,
        SelectExtra(self::SelectExtra::Forum),
        Cursor,
        MenuBack,
        RankingGradeSmall { grade: 0 },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_keeps_layout_and_rejects_invalid_handover_without_probing_images() {
        let ini = b"[General]\nVersion: NaN\n[Mania]\nKeys: 4\nColumnStart: inf\nColumnWidth: 32.5,NaN,29,30";
        let original = load_with(&|key| (key == "skin.ini").then(|| ini.to_vec()), 4);
        let bytes = serde_json::to_vec(&original).unwrap();
        let probe = |key: &str| {
            assert_eq!(key, SELECTION);
            Some(bytes.clone())
        };
        let selected = load_selection(&probe, 4).unwrap();
        assert_eq!(selected.layout, original.layout);
        assert_eq!(selected.layout.column_width, [32.5, 0.0, 29.0, 30.0]);
        assert_eq!(selected.layout.column_start, ManiaLayout::default_for(4).column_start);
        assert_eq!(selected.layout.skin_version, f32::MAX);
        assert!(load_selection(&probe, 7).is_err());
        assert!(load_selection(&|_| Some(b"{".to_vec()), 4).is_err());
    }

    #[test]
    fn stable_layer_follows_user_layers_and_rejects_a_broken_animation_as_a_unit() {
        use ElementKind::*;
        let probe = |key: &str| match key {
            "skin0/skin.ini" | "skin1/skin.ini" | "skin3/skin.ini" => Some(vec![]),
            "skin2/skin.ini" => Some(STABLE_DEFAULT_INI.to_vec()),
            "skin0/songselect-top.png" => Some(tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap()),
            "skin1/selection-mode.png" | "skin2/selection-mode@2x.png" | "skin2/songselect-top@2x.png"
            | "skin2/selection-tab@2x.png" | "skin2/mania-note1l-0@2x.png" | "skin2/mania-note1l-1@2x.png"
            | "skin2/ranking-panel@2x.png" | "skin3/mania-note1l@2x.png" | "skin3/selection-tab@2x.png"
            | "skin3/selection-mode@2x.png" | "skin3/songselect-top@2x.png" => Some(vec![1]),
            _ => None,
        };
        let loaded = resolve_stack(&probe, 4, |rel| {
            assert!(!matches!(rel, "songselect-top@2x.png" | "selection-mode@2x.png"));
            rel != "mania-note1l-1@2x.png"
        });
        let body = NoteBody { column: 0 };
        assert_eq!(loaded.path_of(&SongselectTop), Some(Path::new("skin0/songselect-top.png")));
        assert_eq!(loaded.path_of(&SelectionMode), Some(Path::new("skin1/selection-mode.png")));
        assert_eq!(loaded.path_of(&body), Some(Path::new("skin3/mania-note1l@2x.png")));
        assert!(loaded.anims.iter().all(|(kind, _)| *kind != body));
        assert!(loaded.from_stable.contains(&SelectionTab));
        assert!(loaded.from_stable.contains(&RankingPanel));
        assert!(loaded.from_base.contains(&body));
    }

    /// family_of 归属对拍：结算族=1、选曲族=2、其余全 0。
    #[test]
    fn family_of_partitions_all_variants() {
        use ElementKind::*;
        let results: Vec<ElementKind> = vec![
            RankingPanel,
            RankingTitle,
            RankingGraph,
            RankingHit { judgement: 0 },
            RankingMaxCombo,
            RankingAccuracy,
            RankingPerfect,
            RankingBackgroundOverlay,
            RankingGrade { grade: 0, silver: false },
            RankingRetry,
            RankingReplay,
            ModIcon(1),
        ];
        let select: Vec<ElementKind> = vec![
            SongselectTop,
            SongselectBottom,
            SelectionNorecords,
            SelectionMode,
            SelectionMods,
            SelectionRandom,
            SelectionOptions,
            Star,
            ModeManiaSmall,
            ModeMania,
            SelectionTab,
            SelectExtra(self::SelectExtra::Forum),
            Cursor,
            MenuBack,
            RankingGradeSmall { grade: 0 },
        ];
        for k in all_kinds() {
            let expect = if results.contains(&k) {
                1
            } else if select.contains(&k) {
                2
            } else {
                0
            };
            assert_eq!(family_of(&k), expect, "{k:?}");
        }
    }
}
