//! 选曲场景 draw-list builder（几何与动画按 stable 实机行为标定）。
//!
//! 几何锚 = x768 逻辑单位（统一逻辑坐标；屏高 = 768）；全部行为（静态
//! 形态 + 入场/展示/转场动画 + 光标）是**场景时间 t 的纯函数**——预览与
//! 导出同帧同画面（决策 D3 预览即所得）。
//!
//! 出处：常量注释里的"实机"= stable 实机录像反推；"wiki"
//! = osu 官方 wiki（Skinning/Interface 选曲段、skin.ini [Colours]）。
//!
//! Full-screen artwork in selection-mode and mode-*-small keeps its
//! original dimensions and anchors, as do the difficulty badges.
//! Draw order: carousel, bars, profile, skin tabs, mode buttons, mode-small,
//! client tabs, info / scores / dropdowns, back, scrollbar, cursor.
//!
//! After confirmation the select UI retires over gameplay for one second.

use super::{GpuSkin, Sprite, SpriteBlend, SLOT_WHITE};
use crate::skin::{ElementKind, SelectExtra};

mod controls;
pub(crate) use controls::draw_back;

/// 选曲布局锚（x768 逻辑单位，屏宽随纵横比）。
pub mod c {
    use crate::text::TextStyle;

    // ---- 信息栏五行（stable 实机行为）：左上锚、480 坐标、无投影；
    // 标题 18 号、作者 12 号、第 3 行 12 号粗体、第 4 行 12 号、第 5 行 8 号。
    pub const INFO_POS: [(f32, f32); 5] = [(21.0, -3.0), (23.0, 12.0), (1.0, 24.0), (1.0, 36.0), (1.0, 48.0)];
    pub const INFO_STYLES: [TextStyle; 5] = [
        TextStyle::new(18.0), TextStyle::new(12.0), TextStyle::new(12.0).bold(), TextStyle::new(12.0), TextStyle::new(8.0),
    ];
    /// Line 3 (length/BPM) under DT/HT and line 5 (OD/HP) under HR/EZ:
    /// pink when the mod raises the values, light blue when it lowers them
    /// (stable 实机行为).
    pub const INFO_RAISED: [u8; 3] = [246, 154, 161];
    pub const INFO_LOWERED: [u8; 3] = [173, 216, 230];
    /// ranked 状态图标（实机：标题左侧浅蓝双箭头；内置图，程序化近似）。
    pub const RANKED_ICON: (f32, f32, f32, f32) = (10.2, 8.5, 18.8, 18.8);
    pub const RANKED_COLOUR: [u8; 3] = [130, 220, 255];

    // ---- 排行榜：成绩范围下拉头 + 空态框（实机）----
    pub const LB_X: f32 = 4.8;
    /// 首行 J = 榜单裁剪框顶 92 + 4（x480；stable 实机行为）。
    pub const LB_ROW_Y: f32 = 155.0;
    pub const LB_ROW_SPACING: f32 = 52.8;
    /// 完整落在榜单裁剪框 (−5, 92, 290, 267)@480 里的行数。
    pub const LB_ROWS: usize = 7;
    /// 行内各元素相对行锚点 (LB_X, J) 的位置（x768 = 480 × 1.6；stable
    /// 实机行为）：等第居中 (46, 14.6)、名字左上 (58, 0)、分数行左上
    /// (58, 15)、右侧文字右上 (236, 0)、新成绩时间左中 (258, 15)。本地成绩
    /// 不画头像；名次数字建出时透明、只在悬停时淡入，成片里不可见。文字的
    /// 字号、投影/描边与折行见 session（stable 文字排版）。
    pub const LB_GRADE: (f32, f32) = (73.6, 23.4);
    pub const LB_NAME: (f32, f32) = (92.8, 0.0);
    pub const LB_LINE: (f32, f32) = (92.8, 24.0);
    pub const LB_RIGHT: (f32, f32) = (377.6, 0.0);
    pub const LB_AGE: (f32, f32) = (412.8, 24.0);
    /// 新成绩标记（stable 实机行为）：有时间文字（<96 小时）的行在
    /// (248, J+15)@480 处画一个白色"圆圈里向上箭头"图标——18 号图标文字、
    /// 中心锚、默认投影。墨迹圆直径 = 字形 1536/1792 em × 18 号 em 24 = 20.6；
    /// 文字框中心比墨迹中心低 1.7、偏右 0.3，墨迹中心取 (396.5, 22.3)。
    /// （x768，相对行锚点；中心 x、中心 y、直径。）
    pub const LB_ARROW: (f32, f32, f32) = (396.5, 22.3, 20.6);
    /// 图标贴图四周给投影留的余量（x768）。
    pub const LB_ARROW_MARGIN: f32 = 1.0;
    /// 行进场：按名次错开 50 ms（封顶 2500）、200 ms 淡入、400 ms 从左
    /// 200@480 滑入（OutBack）。
    pub const LB_STAGGER_MS: f32 = 50.0;
    pub const LB_FADE_MS: f32 = 200.0;
    pub const LB_SLIDE_MS: f32 = 400.0;
    pub const LB_SLIDE_X: f32 = 320.0;
    pub const LB_BAR_SCALE: f32 = 0.55;
    /// 行底精灵 α（构造色 α120 被随即清零、淡入到 0.3 覆盖）。
    pub const LB_BAR_ALPHA: f32 = 0.3;
    /// 行底随拍闪灰：黑 → (100,100,100) 150 ms（In）、回黑 900 ms（Out），
    /// 周期 = ceil(1050 / s) × s，s = clamp(2 × 拍长, 100, 5250)。
    pub const LB_PULSE_RISE_MS: f32 = 150.0;
    pub const LB_PULSE_FALL_MS: f32 = 900.0;
    pub const LB_PULSE_GREY: f32 = 100.0 / 255.0;
    /// 下拉头框（x, y, w, h）与框色（框底 = 色 ×0.2、α 180，边 = 色）。
    pub const LB_HEAD: (f32, f32, f32, f32) = (8.5, 117.7, 306.0, 22.8);
    pub const LB_HEAD_COLOUR: [u8; 3] = [31, 184, 255];
    /// 下拉头文字左上锚（480；stable：文字精灵与圆角框同位）。
    pub const LB_HEAD_TEXT: (f32, f32) = (5.0, 73.5);
    /// 空态框：深色半透明底 + 白边；奖杯 + 青色 "No records set!"。
    pub const LB_EMPTY: (f32, f32, f32, f32) = (20.5, 299.8, 335.9, 39.2);
    pub const LB_EMPTY_BORDER: f32 = 1.2;
    pub const TROPHY: (f32, f32, f32, f32) = (32.4, 310.7, 25.6, 20.5);
    /// （实机是细体；系统字体较宽，字号按墨迹宽 166 单位对齐。）
    pub const LB_EMPTY_TEXT: (f32, f32, f32) = (125.5, 328.8, 25.5);
    pub const LB_EMPTY_COLOUR: [f32; 3] = [120.0 / 255.0, 210.0 / 255.0, 230.0 / 255.0];

    // ---- 下拉框（分组 / 排序；实机：距右缘、y、宽、高）----
    pub const DROP_GROUP: (f32, f32, f32, f32) = (481.5, 29.3, 191.7, 23.9);
    pub const DROP_SORT: (f32, f32, f32, f32) = (206.3, 29.3, 191.0, 23.9);
    pub const GROUP_COLOUR: [u8; 3] = [146, 195, 230];
    pub const SORT_COLOUR: [u8; 3] = [174, 210, 139];
    /// 下拉框文字的 y（480；stable：文字精灵与圆角框同位，x = 框左缘）。
    pub const DROP_TEXT_Y: f32 = 18.0;
    /// 下拉箭头（宽、高、距框右）。
    pub const CHEVRON: (f32, f32, f32) = (16.0, 9.6, 8.0);
    pub const DROP_BORDER: f32 = 1.0;
    pub const DROP_RADIUS: f32 = 3.5;

    // ---- 分组 tab（wiki：selection-tab 142×24 左上锚、窗宽决定 4–5 个；
    // 中心 x 取实机皮肤装饰上的标签位，距右缘；y 中心）----
    pub const TAB_CENTRES_FROM_RIGHT: [f32; 5] = [559.3, 443.3, 320.5, 207.9, 85.2];
    pub const TAB_CENTRE_Y: f32 = 66.2;
    // stable 实机录像反推: the client's blank tab is tinted crimson.
    // At 1440 high the left edges are spaced 222 px apart.
    pub const CLIENT_TAB_RIGHT_INSET: f32 = 156.8;
    pub const CLIENT_TAB_STEP: f32 = 118.4;
    pub const CLIENT_TAB_TOP: f32 = 53.6;
    pub const TAB_TEXT: [&str; 5] = ["__ss_tab0", "__ss_tab1", "__ss_tab2", "__ss_tab3", "__ss_tab4"];
    pub const CLIENT_TAB_TINT: [f32; 4] = [220.0 / 255.0, 20.0 / 255.0, 60.0 / 255.0, 1.0];

    // ---- carousel（实机）----
    /// 收起的曲包行左缘距右 544（x480 340）；展开的难度行再左移 80（x480 50）。
    pub const SET_X_FROM_RIGHT: f32 = 544.0;
    pub const DIFF_X_FROM_RIGHT: f32 = 624.0;
    /// 弧形：行左缘右移 = 斜率 ×|行中心 − 屏幕竖直中线|（四行线性拟合残差
    /// < 0.05 单位；lazer 的圆弧公式与实机不符，不用）。
    pub const ARC_SLOPE: f32 = 0.1544;
    pub const ARC_CENTRE: f32 = 384.0;
    // stable 实机录像反推: focus at 220/480, arc centred at 240/480.
    pub const FOCUS_Y: f32 = 352.0;
    /// 行距：难度行之后 92.8、曲包行之后 76.8（x480 58 / 48）。
    pub const PITCH_AFTER_DIFF: f32 = 92.8;
    pub const PITCH_AFTER_SET: f32 = 76.8;
    /// 行板缺贴图回退：高 = 默认皮肤实测 82–83；宽 = wiki 最小 690 取整（固定
    /// 宽，行只平移不拉伸）。
    pub const PANEL_H_FALLBACK: f32 = 83.0;
    pub const PANEL_W_FALLBACK: f32 = 700.0;
    /// 缩略图（wiki：115×85、距贴图左缘 9；实机 114×83 中心对齐行中心）。
    pub const THUMB: (f32, f32, f32) = (9.0, 115.0, 85.0);
    /// 模式小图标（钢琴；内置图，程序化近似）：相对行左缘 x、相对行中心 y、宽、高。
    pub const ICON: (f32, f32, f32, f32) = (130.4, -31.6, 23.8, 21.1);
    /// 三行文字（stable 实机行为，480 坐标、左中锚、相对行锚点 =
    /// 行板左中）：x = T + 偏移 (+1 给第 2、3 行)，T = 缩略图开 75 / 关 5，
    /// 偏移 = (带模式图标 20 / 否则 3) + 5；y = −16 / −4 / +7。
    pub const CAR_TEXT_T: (f32, f32) = (75.0, 5.0);
    pub const CAR_TEXT_SHIFT: (f32, f32) = (25.0, 8.0);
    pub const CAR_TEXT_Y: [f32; 3] = [-16.0, -4.0, 7.0];
    /// 光标瞄准点（相对行左缘，x768）。
    pub const CURSOR_AIM_DX: f32 = 224.6;
    /// 行状态色：选中集兄弟蓝 / 选中白；收起曲包 玩过粉 / 未玩橙
    /// （stable 实机录像反推）。
    pub const COL_SIBLING: [f32; 4] = [0.0, 150.0 / 255.0, 236.0 / 255.0, 240.0 / 255.0];
    pub const COL_SELECTED: [f32; 4] = [1.0, 1.0, 1.0, 220.0 / 255.0];
    pub const COL_PLAYED: [f32; 4] = [1.0, 166.0 / 255.0, 173.0 / 255.0, 240.0 / 255.0];
    pub const COL_UNPLAYED: [f32; 4] = [1.0, 120.0 / 255.0, 0.0, 240.0 / 255.0];
    /// 兄弟难度行的标题/艺术家行压暗（实机：近乎隐没，难度名全亮）：文字色
    /// 与行色各半、α 0.45。
    pub const DIM_ALPHA: f32 = 0.45;
    /// Left edge and vertical centre (T+4, L+14 at 480, stable 实机录像反推).
    pub const CAR_BADGE_LEFT: (f32, f32) = (126.4, 22.4);
    /// 星行（stable 实机行为）：y = 行中心 +28.8；x 起点 = 三行文字左缘，
    /// 步距 = 星宽 ×0.6。底星 = 原图 ×0.21、加色 α 30/255；亮星 = 原图
    /// ×0.36 ×max(0.5, min(1, 星级 − j) + 0.04j)，乘该行文字色。
    pub const CAR_STAR_DY: f32 = 28.8;
    pub const CAR_STAR_STEP: f32 = 0.6;
    pub const CAR_STAR_BASE_SCALE: f32 = 0.21;
    pub const CAR_STAR_BASE_ALPHA: f32 = 30.0 / 255.0;
    pub const CAR_STAR_FILL_SCALE: f32 = 0.36;
    /// 星补间：第 j 颗 delay 50+80j ms、500ms OutBack。
    pub const STAR_TWEEN_MS: f32 = 500.0;
    pub const STAR_DELAY0_MS: f32 = 50.0;
    pub const STAR_DELAY_STEP_MS: f32 = 80.0;
    /// 缩略图开关的皮肤版本门（wiki：2.2+）。
    pub const THUMB_MIN_SKIN_VERSION: f32 = 2.2;

    // ---- 用户面板（实机：游戏文字在 selection-mode 大图的透明窗口里；
    // 标签右对齐到冒号位、数值从冒号位起）----
    pub const AVATAR: (f32, f32, f32, f32) = (631.0, 691.0, 72.3, 75.7);
    /// 用户面板原点（480；stable：头像中心 = 原点 + (23, 23)，由 AVATAR
    /// 反推）；名字 +(48, −2)、成绩行 +(48, 12)，均左上锚。
    pub const PANEL: (f32, f32) = ((631.0 + 72.3 / 2.0) / 1.6 - 23.0, (691.0 + 75.7 / 2.0) / 1.6 - 23.0);
    pub const PANEL_NAME: (f32, f32) = (48.0, -2.0);
    pub const PANEL_STATS: (f32, f32) = (48.0, 12.0);
    pub const LEVEL_BAR: (f32, f32, f32, f32) = (757.0, 763.3, 184.0, 2.7);
    pub const LEVEL_COLOUR: [f32; 3] = [185.0 / 255.0, 145.0 / 255.0, 55.0 / 255.0];

    // ---- 底栏：selection-mode @ x480 140、其后步进 57.6 / 48 / 48，左下锚贴屏底，
    // **自然尺寸、不裁剪**（某投皮的 1143×930 整页装饰左下角实测落在
    // (222.5–223.5, 767.5–768.3)）----
    pub const BAR_BTN_XS: [f32; 4] = [224.0, 316.16, 392.96, 469.76];
    pub const BAR_BTN_BOTTOM: f32 = 768.0;
    /// mode-*-small 中心（实机：4400×2900 装饰的中心匹配到 (269.5, 712.5)；
    /// wiki：画在 selection-mode 上方、中心锚）。混合 = 普通（实机误差 0.07
    /// vs Additive 0.48；wiki 表格写 Additive，以实机为准）。
    pub const MODE_ICON_CENTRE: (f32, f32) = (270.0, 712.5);

    /// 光标停靠点（stable 实机录像反推的鼠标停靠位）与移动时长。
    pub const CURSOR_REST: (f32, f32) = (539.0, 442.0);
    pub const CURSOR_MOVE_MS: f32 = 250.0;

    /// 背景压暗（stable 实机行为：默认皮肤亮度 0.59–0.61）。
    pub const BG_DIM_ALPHA: f32 = 0.4;

    // ---- 场景时间线 ----
    /// Confirmation in chart milliseconds, synchronized with core/segments.js.
    pub const CONFIRM_MS: f32 = 4200.0;
    /// Lifetime of the retired select layer, in wall-clock milliseconds.
    pub const TRANSITION_MS: f32 = 1000.0;
    pub const SEGMENT_MS: f32 = CONFIRM_MS + TRANSITION_MS;
    /// 转场：主上/下组滑离（x480 ±110 → ±176）、800ms OutQuad；
    /// 榜单/carousel 组淡出 500ms。
    pub const EXIT_SHIFT: f32 = 176.0;
    pub const EXIT_SHIFT_MS: f32 = 800.0;
    pub const EXIT_FADE_MS: f32 = 500.0;
    /// 转场：carousel 横拉 X+500（x480）→ +800、指数 0.95。
    pub const EXIT_CAR_PULL: f32 = 800.0;

    // ---- 入场动画（指数收敛 k^(dt/16.667)）----
    /// carousel 整组 X：从屏外右侧整行平移进来（stable 实机行为）；
    /// 出屏下界 = DIFF_X_FROM_RIGHT 624，取 700 留余量。
    pub const ENTER_X_PULL: f32 = 700.0;
    pub const ENTER_X_K: f32 = 0.95;
    /// 行 y 瀑布：从选中组位置摊开（0.875 速）。
    pub const ENTER_Y_K: f32 = 0.875;
    /// 基础精灵淡入 600ms；缩略图淡入 400ms。
    pub const ENTER_FADE_MS: f32 = 600.0;
    pub const THUMB_FADE_MS: f32 = 400.0;
}

const UV_FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// 选曲场景数据（payload 的 songselect 字段；native 由
/// `songselect_data::build` 装配）。
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct SsDiff {
    pub version: String,
    pub keys: i64,
    pub stars: Option<f64>,
    /// 是否当前选中（= 回放配对的那张，按 md5 对位标记）。
    #[serde(default)]
    pub selected: bool,
    /// 有游玩记录（osu!.db last played）。
    #[serde(default)]
    pub played: bool,
    /// Best local grade, from SS (0) to D (5).
    #[serde(default)]
    pub rank: Option<usize>,
    #[serde(default)]
    pub silver: bool,
    /// Dynamic texture name shared by the difficulties of an online set.
    #[serde(default)]
    pub thumb: Option<String>,
}

/// 收起的曲包行（选中组上下的邻居，按玩家的 osu! 排序）。
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct SsPanel {
    pub title: String,
    pub artist: String,
    pub creator: String,
    /// 单难度组显示难度名 + 模式图标；多难度组只有两行（实机）。
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub keys: i64,
    #[serde(default)]
    pub played: bool,
    #[serde(default)]
    pub thumb: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct SsScore {
    pub player: String,
    pub score: i64,
    pub combo: i64,
    pub acc: f64,
    /// 0=SS..5=D。
    pub grade: usize,
    /// Raw mods bitfield (scores.db).
    #[serde(default)]
    pub mods: i32,
    /// When the score was set, Unix ms.
    #[serde(default)]
    pub time_ms: i64,
    /// "3h"-style age for scores under 96 hours old (computed natively).
    #[serde(default)]
    pub age: Option<String>,
    /// The replay being played (first match only): listed on song select,
    /// dropped from the in-game board.
    #[serde(default)]
    pub current: bool,
}

/// 用户面板（名字缺省 = 回放玩家名；其余为设置里自填，空 = 不画）。
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct SsProfile {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub pp: Option<f64>,
    #[serde(default)]
    pub accuracy: Option<f64>,
    #[serde(default)]
    pub level: Option<f64>,
    #[serde(default)]
    pub rank: Option<u32>,
    /// 头像动态纹理名；None = 程序化默认头像。
    #[serde(default)]
    pub avatar: Option<String>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct SsCaptions {
    pub tabs: Vec<String>,
    pub group: String,
    pub sort: String,
    pub search: String,
    pub hint: String,
    pub local: String,
    pub back: String,
    pub mapper: String,
    pub length: String,
    pub bpm: String,
    pub objects: String,
    pub circles: String,
    pub sliders: String,
    pub spinners: String,
    pub score: String,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct SsData {
    #[serde(default)]
    pub info_title: String,
    #[serde(default)]
    pub set_title: String,
    #[serde(default)]
    pub set_artist: String,
    /// 谱师（难度行二级文本 `Artist // Creator`）。
    #[serde(default)]
    pub creator: String,
    #[serde(default)]
    pub diffs: Vec<SsDiff>,
    #[serde(default)]
    pub scores: Vec<SsScore>,
    /// `scores` minus the replay being played: the in-game board's rows
    /// (filled by `RenderSession::set_songselect`).
    #[serde(skip)]
    pub play_board: Vec<SsScore>,
    /// 选中组上方的曲包行，[0] 紧挨选中组。
    #[serde(default)]
    pub above: Vec<SsPanel>,
    /// 选中组下方的曲包行，[0] 紧挨选中组。
    #[serde(default)]
    pub below: Vec<SsPanel>,
    /// 下拉框文字（读玩家 osu! 设置 TreeSortMode / TreeSortMode2）。
    #[serde(default)]
    pub group_label: String,
    #[serde(default)]
    pub sort_label: String,
    #[serde(default)]
    pub captions: SsCaptions,
    /// osu! 设置 SongSelectThumbnails（与皮肤版本门一起决定缩略图）。
    #[serde(default)]
    pub thumbnails: bool,
    /// 选中谱面在整张列表里的位置（0..1，滚动条）。
    #[serde(default)]
    pub scroll_position: f32,
    #[serde(default)]
    pub ranked: bool,
    #[serde(default)]
    pub profile: SsProfile,
    /// 榜单建出时刻（场景 t = 0）的节拍：session 按试听起点与谱面拍点
    /// 填入；None = 行底不闪。
    #[serde(skip)]
    pub pulse: Option<Pulse>,
    /// Colours of info lines 3 and 5 when the mods change their values
    /// (filled by the session); None = white.
    #[serde(skip)]
    pub rate_colour: Option<[u8; 3]>,
    #[serde(skip)]
    pub difficulty_colour: Option<[u8; 3]>,
}

/// 场景时间单位下的拍长与 t = 0 时的拍内相位（0..1）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pulse {
    pub beat_ms: f32,
    pub phase: f32,
}

/// 第 i 行（自 0）行底在场景时刻 t 的灰度（0..LB_PULSE_GREY）：首个峰值
/// 落在行进场起点之后的第一个拍点（stable 实机行为）。
pub fn pulse_grey(pulse: Pulse, row: usize, t_ms: f32) -> f32 {
    if !(pulse.beat_ms > 0.0) {
        return 0.0;
    }
    let start = (row as f32 * c::LB_STAGGER_MS).min(2500.0);
    let rise_at = start + pulse.beat_ms * (1.0 - pulse.phase) - c::LB_PULSE_RISE_MS;
    if t_ms < rise_at {
        return 0.0;
    }
    let step = (2.0 * pulse.beat_ms).clamp(100.0, 5250.0);
    let period = ((c::LB_PULSE_RISE_MS + c::LB_PULSE_FALL_MS) / step).ceil() * step;
    let u = (t_ms - rise_at) % period;
    let level = if u < c::LB_PULSE_RISE_MS {
        let p = u / c::LB_PULSE_RISE_MS;
        p * p
    } else if u < c::LB_PULSE_RISE_MS + c::LB_PULSE_FALL_MS {
        1.0 - ease_out_quad((u - c::LB_PULSE_RISE_MS) / c::LB_PULSE_FALL_MS)
    } else {
        0.0
    };
    level * c::LB_PULSE_GREY
}

/// 程序化近似图的动态纹理名（session 生成，见 gpu::songselect_art）。
pub mod art {
    pub const DROP_LB: &str = "__ss_art_drop_lb";
    pub const DROP_GROUP: &str = "__ss_art_drop_group";
    pub const DROP_SORT: &str = "__ss_art_drop_sort";
    pub const CHEVRON: &str = "__ss_art_chevron";
    pub const RANKED: &str = "__ss_art_ranked";
    pub const NORECORDS: &str = "__ss_art_norecords";
    pub const TROPHY: &str = "__ss_art_trophy";
    pub const PIANO: &str = "__ss_art_piano";
    pub const AVATAR: &str = "__ss_art_avatar";
    pub const BACK_ICON: &str = "__ss_art_back_icon";
    pub const NEW_SCORE: &str = "__ss_art_new_score";
}

/// 直通纹理精灵（w/h 由调用方按最终像素给出）。
fn textured(meta: &super::GpuTextureMeta, x: f32, y: f32, w: f32, h: f32, alpha: f32) -> Sprite {
    Sprite {
        tex: meta.slot,
        tint: [alpha, alpha, alpha, alpha],
        dst: [x, y, w, h],
        uv: UV_FULL,
        angle: 0.0,
        mode: SpriteBlend::Normal,
    }
}

fn solid(x: f32, y: f32, w: f32, h: f32, tint: [f32; 4]) -> Sprite {
    Sprite { tex: SLOT_WHITE, tint, dst: [x, y, w, h], uv: UV_FULL, angle: 0.0, mode: SpriteBlend::Normal }
}

/// 逻辑宽/高（x768 单位；@2x ÷2）。
fn tex_w(meta: &super::GpuTextureMeta) -> f32 {
    meta.w as f32 / if meta.is2x { 2.0 } else { 1.0 }
}

fn tex_h(meta: &super::GpuTextureMeta) -> f32 {
    meta.h as f32 / if meta.is2x { 2.0 } else { 1.0 }
}

/// 动态纹理画进 x768 矩形（程序化近似图）。
fn push_art(out: &mut Vec<Sprite>, skin: &GpuSkin, name: &str, rect: (f32, f32, f32, f32), k: f32, alpha: f32) {
    if let Some(meta) = skin.meta_dynamic(name).filter(|m| m.decoded) {
        out.push(textured(meta, rect.0 * k, rect.1 * k, rect.2 * k, rect.3 * k, alpha));
    }
}

/// 基线锚文字（`SceneFont::rasterize_line`：位图顶 = 基线上方一个 em）。
/// `align_right` = x 为右端。
#[allow(clippy::too_many_arguments)]
fn push_line(
    out: &mut Vec<Sprite>,
    skin: &GpuSkin,
    name: &str,
    x: f32,
    baseline: f32,
    size: f32,
    k: f32,
    alpha: f32,
    rgb: [f32; 3],
    align_right: bool,
) {
    let Some(meta) = skin.meta_dynamic(name).filter(|m| m.decoded) else { return };
    let w = meta.w as f32;
    let left = if align_right { x * k - w } else { x * k };
    out.push(Sprite {
        tex: meta.slot,
        tint: [rgb[0] * alpha, rgb[1] * alpha, rgb[2] * alpha, alpha],
        dst: [left, baseline * k - (size * k).round().max(4.0), w, meta.h as f32],
        uv: UV_FULL,
        angle: 0.0,
        mode: SpriteBlend::Normal,
    });
}

/// 左上锚文字（榜单行；x/y 为屏幕像素），按 rgb 着色。
fn push_tinted(out: &mut Vec<Sprite>, skin: &GpuSkin, name: &str, x: f32, y: f32, alpha: f32, rgb: [f32; 3]) {
    if let Some(meta) = skin.meta_dynamic(name).filter(|m| m.decoded) {
        out.push(Sprite {
            tex: meta.slot,
            tint: [rgb[0] * alpha, rgb[1] * alpha, rgb[2] * alpha, alpha],
            dst: [x, y, meta.w as f32, meta.h as f32],
            uv: UV_FULL,
            angle: 0.0,
            mode: SpriteBlend::Normal,
        });
    }
}

/// stable 精灵原点（文字贴图按它挂到位置上）。
#[derive(Clone, Copy)]
enum Origin {
    TopLeft,
    TopRight,
    CentreLeft,
    Centre,
}

/// stable 排版的文字贴图（session `add_text`）挂到 480 坐标 (x, y)。
#[allow(clippy::too_many_arguments)]
fn push_text(out: &mut Vec<Sprite>, skin: &GpuSkin, name: &str, x: f32, y: f32, origin: Origin, k: f32, alpha: f32, rgb: [f32; 3]) {
    let Some(meta) = skin.meta_dynamic(name).filter(|m| m.decoded) else { return };
    let (px, py) = (x * 1.6 * k, y * 1.6 * k);
    let (w, h) = (meta.w as f32, meta.h as f32);
    let (left, top) = match origin {
        Origin::TopLeft => (px, py),
        Origin::TopRight => (px - w, py),
        Origin::CentreLeft => (px, py - h / 2.0),
        Origin::Centre => (px - w / 2.0, py - h / 2.0),
    };
    push_tinted(out, skin, name, left, top, alpha, rgb);
}

/// 指数收敛（stable pow(k, 帧) 的帧率无关形式）：从 1 衰减到 0。
fn approach(k: f32, dt_ms: f32) -> f32 {
    // Native and WASM powf can disagree by one f32 step. The 800-unit
    // carousel slide magnifies that into different texture samples.
    let frames = dt_ms.max(0.0) / 16.667;
    f64::from(k).powf(f64::from(frames)) as f32
}

fn ease_out_quad(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

/// OutBack（easing #30，c=1.70158）——星补间。
fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c = 1.70158_f32;
    let u = t - 1.0;
    1.0 + (c + 1.0) * u * u * u + c * u * u
}

fn rgb_of(c: [u8; 4]) -> [f32; 3] {
    [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0]
}

/// carousel 中的一行。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PanelKind {
    /// 选中组的第 i 个难度（展开）。
    Diff(usize),
    /// 选中组收起时的曲包行。
    Group,
    /// 上方 / 下方第 j 个邻居曲包。
    Above(usize),
    Below(usize),
}

#[derive(Debug, Clone, Copy)]
pub struct PanelPos {
    pub kind: PanelKind,
    /// 行贴图左缘（x768，含弧形，不含入场/退场横移）。
    pub x: f32,
    /// 行中心 y。
    pub y: f32,
    pub alpha: f32,
}

/// 弧形：行左缘 = 基准 + 斜率 ×|中心 − 屏幕竖直中线|。
fn arc_x(w768: f32, from_right: f32, y: f32) -> f32 {
    w768 - from_right + c::ARC_SLOPE * (y - c::ARC_CENTRE).abs()
}

/// The first row is at FOCUS_Y minus scroll.
/// 难度行间距 92.8，曲包行之后 76.8；入场时难度行自组首行位置摊开。
pub fn carousel_layout(
    n_diffs: usize,
    n_above: usize,
    n_below: usize,
    selection: crate::intro::Selection,
    t_ms: f32,
    w768: f32,
) -> Vec<PanelPos> {
    let fan = 1.0 - approach(c::ENTER_Y_K, t_ms);
    let reveal = selection.reveal.clamp(0.0, 1.0);
    let spread = reveal * fan;
    let first = c::FOCUS_Y - selection.scroll;
    let mut rows = Vec::with_capacity(n_diffs + n_above + n_below + 1);
    for j in (0..n_above).rev() {
        let y = first - c::PITCH_AFTER_SET * (j + 1) as f32;
        rows.push(PanelPos { kind: PanelKind::Above(j), x: arc_x(w768, c::SET_X_FROM_RIGHT, y), y, alpha: 1.0 });
    }
    if reveal < 0.985 {
        rows.push(PanelPos {
            kind: PanelKind::Group,
            x: arc_x(w768, c::SET_X_FROM_RIGHT, first),
            y: first,
            alpha: 1.0 - reveal,
        });
    }
    for i in 0..n_diffs {
        if reveal < 0.015 {
            break;
        }
        let y = first + i as f32 * c::PITCH_AFTER_DIFF * spread;
        rows.push(PanelPos { kind: PanelKind::Diff(i), x: arc_x(w768, c::DIFF_X_FROM_RIGHT, y), y, alpha: reveal });
    }
    let last = first + n_diffs.saturating_sub(1) as f32 * c::PITCH_AFTER_DIFF * spread;
    let mut y = last + c::PITCH_AFTER_SET + (c::PITCH_AFTER_DIFF - c::PITCH_AFTER_SET) * reveal;
    for j in 0..n_below {
        rows.push(PanelPos { kind: PanelKind::Below(j), x: arc_x(w768, c::SET_X_FROM_RIGHT, y), y, alpha: 1.0 });
        y += c::PITCH_AFTER_SET;
    }
    rows
}

/// 光标位置（纯函数）：停在 stable 实机录像反推的鼠标停靠位；每个片头动作前
/// `CURSOR_MOVE_MS` 起缓动移到被点那一行，到动作时刻抵达，之后停住。
pub fn cursor_at(
    t_ms: f32,
    target: usize,
    actions: &[crate::intro::Action],
    counts: (usize, usize, usize),
    w768: f32,
) -> (f32, f32) {
    let mut pos = c::CURSOR_REST;
    for action in actions {
        let before = crate::intro::Selection::at(action.time_ms - 0.01, target, actions);
        let rows = carousel_layout(counts.0, counts.1, counts.2, before, action.time_ms, w768);
        let aim = rows
            .iter()
            .find(|p| p.kind == PanelKind::Diff(action.row))
            .or_else(|| rows.iter().find(|p| p.kind == PanelKind::Group))
            .map(|p| (p.x + c::CURSOR_AIM_DX, p.y))
            .unwrap_or(pos);
        let start = action.time_ms - c::CURSOR_MOVE_MS;
        if t_ms >= action.time_ms {
            pos = aim;
        } else {
            if t_ms > start {
                let e = ease_out_quad((t_ms - start) / c::CURSOR_MOVE_MS);
                pos = (pos.0 + (aim.0 - pos.0) * e, pos.1 + (aim.1 - pos.1) * e);
            }
            break;
        }
    }
    pos
}

/// 构建选曲场景 draw list（无片头动作）。`t_ms` = 场景内时间 ∈ [0, SEGMENT_MS]。
pub fn build_select_draw_list(
    out: &mut Vec<Sprite>,
    gpu_skin: &GpuSkin,
    canvas_w: f32,
    canvas_h: f32,
    bg: Option<(&super::GpuTextureMeta, u32, u32)>,
    data: &SsData,
    t_ms: f32,
) {
    let selected = data.diffs.iter().position(|diff| diff.selected).unwrap_or(0);
    build_interactive_draw_list(out, gpu_skin, canvas_w, canvas_h, bg, data, t_ms,
        crate::intro::Selection::new(selected), &[]);
}

/// 转场分组（收尾统一施加位移/淡出）。
#[derive(Clone, Copy, PartialEq)]
enum Group {
    Up,
    Down,
    Carousel,
    Leaderboard,
    Scrollbar,
    Cursor,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_interactive_draw_list(
    out: &mut Vec<Sprite>,
    gpu_skin: &GpuSkin,
    canvas_w: f32,
    canvas_h: f32,
    bg: Option<(&super::GpuTextureMeta, u32, u32)>,
    data: &SsData,
    t_ms: f32,
    selection: crate::intro::Selection,
    actions: &[crate::intro::Action],
) {
    out.clear();
    let k = canvas_h / 768.0; // x768 逻辑 → 屏幕像素（唯一比例）
    let w768 = canvas_w / k;
    // stable 实机录像反推: at 4:3 the mode button starts at x=192
    // instead of 224. The profile shares its shift, the back button does not.
    let compact = w768 <= 1024.0;
    let bottom_dx = if compact { -32.0 } else { 0.0 };
    let t = t_ms.clamp(0.0, c::SEGMENT_MS);
    let layout = &gpu_skin.layout;

    // 入场/转场阶段值（纯函数）。
    let a = (t / c::ENTER_FADE_MS).min(1.0);
    let panel_pull = c::ENTER_X_PULL * approach(c::ENTER_X_K, t);
    let in_t = (t - c::CONFIRM_MS).max(0.0);
    let exiting = t >= c::CONFIRM_MS;
    let car_pull = if exiting { c::EXIT_CAR_PULL * (1.0 - approach(c::ENTER_X_K, in_t)) } else { 0.0 };
    let shift = if exiting { c::EXIT_SHIFT * ease_out_quad(in_t / c::EXIT_SHIFT_MS) } else { 0.0 };
    let fade = |duration: f32| 1.0 - (in_t / duration).min(1.0);
    let f = fade(c::EXIT_FADE_MS);

    let mut groups: Vec<(usize, usize, Group)> = Vec::new();
    let mut mark = |out: &Vec<Sprite>, start: usize, group: Group| groups.push((start, out.len(), group));

    // --- 背景 + 压暗（[0] = BG、[1] = 压暗：blend_select_exit 依赖此序）---
    let mut bg_drawn = false;
    if let Some((meta, bw, bh)) = bg {
        if meta.decoded && bw > 0 && bh > 0 {
            let (bw, bh) = (bw as f32, bh as f32);
            let cover = (canvas_w / bw).max(canvas_h / bh);
            out.push(textured(
                meta,
                (canvas_w - bw * cover) / 2.0,
                (canvas_h - bh * cover) / 2.0,
                bw * cover,
                bh * cover,
                1.0,
            ));
            bg_drawn = true;
        }
    }
    if !bg_drawn {
        out.push(solid(0.0, 0.0, canvas_w, canvas_h, [0.0, 0.0, 0.0, 1.0]));
    }
    out.push(solid(0.0, 0.0, canvas_w, canvas_h, [0.0, 0.0, 0.0, c::BG_DIM_ALPHA]));

    // stable 实机录像反推: natural size, +18 on a white watermark pixel.
    // The skin's transparent padding remains part of its centred footprint.
    if let Some(meta) = gpu_skin.meta(&ElementKind::ModeMania).filter(|m| m.decoded && m.paints_any) {
        let exit = in_t / 4000.0;
        let scale = k * if exiting {
            1.0 + ease_out_quad(exit)
        } else {
            (1.0 - approach(c::ENTER_X_K, t)).min(1.0)
        };
        let (w, h) = (tex_w(meta) * scale, tex_h(meta) * scale);
        let alpha = fade(c::TRANSITION_MS) * (18.0 / 255.0) * a;
        let colour = in_t / c::TRANSITION_MS;
        let mut sprite = textured(meta, (canvas_w - w) / 2.0, (canvas_h - h) / 2.0, w, h, alpha);
        sprite.mode = SpriteBlend::Additive;
        sprite.tint[0] *= 1.0 - colour * (1.0 - 135.0 / 255.0);
        sprite.tint[1] *= 1.0 - colour * (1.0 - 206.0 / 255.0);
        sprite.tint[2] *= 1.0 - colour * (1.0 - 235.0 / 255.0);
        sprite.angle = exit * exit;
        out.push(sprite);
    }

    // ================= carousel
    let start = out.len();
    if a > 0.001 {
        draw_carousel(out, gpu_skin, k, w768, t, data, selection, a);
        controls::star_burst(out, gpu_skin, k, w768, t, actions, a);
    }
    mark(out, start, Group::Carousel);

    // ================= 顶/底栏贴图
    let start = out.len();
    if let Some(meta) = gpu_skin.meta(&ElementKind::SongselectBottom).filter(|m| m.decoded) {
        let h = tex_h(meta) * k;
        out.push(textured(meta, 0.0, canvas_h - h, canvas_w, h, a));
    }
    mark(out, start, Group::Down);
    let start = out.len();
    if let Some(meta) = gpu_skin.meta(&ElementKind::SongselectTop).filter(|m| m.decoded) {
        // 自然尺寸 + 超出自然宽时以贴图右 1px 列补条到右缘（wiki：最右几
        // 像素重复）。
        let (tw, th) = (tex_w(meta) * k, tex_h(meta) * k);
        out.push(textured(meta, 0.0, 0.0, tw, th, a));
        if canvas_w > tw + 0.5 {
            let cols = meta.w as f32;
            out.push(Sprite {
                tex: meta.slot,
                tint: [a; 4],
                dst: [tw, 0.0, canvas_w - tw, th],
                uv: [(cols - 1.0) / cols, 0.0, 1.0, 1.0],
                angle: 0.0,
                mode: SpriteBlend::Normal,
            });
        }
    }
    mark(out, start, Group::Up);

    // ================= 用户面板（压在 selection-mode 大图之下）
    let start = out.len();
    draw_user_panel(out, gpu_skin, k, data, a);
    for sp in &mut out[start..] {
        sp.dst[0] += bottom_dx * k;
    }
    mark(out, start, Group::Down);

    // These controls sit behind screen-sized mode artwork. Its opaque
    // regions replace them while the transparent areas reveal the client.
    let start = out.len();
    controls::draw_underlay(out, gpu_skin, w768, k, compact, a);
    mark(out, start, Group::Up);
    let start = out.len();
    controls::draw_logo(out, gpu_skin, w768, k, t, data.pulse, a);
    mark(out, start, Group::Down);

    // ================= 底栏四钮 + 模式小图标（皮肤贴图原尺寸、不裁剪）
    let start = out.len();
    for (i, kind) in [
        ElementKind::SelectionMode,
        ElementKind::SelectionMods,
        ElementKind::SelectionRandom,
        ElementKind::SelectionOptions,
    ]
    .iter()
    .enumerate()
    {
        if let Some(meta) = gpu_skin.meta_anim(kind, t).filter(|m| m.decoded) {
            let (bw, bh) = (tex_w(meta), tex_h(meta));
            out.push(textured(meta, (c::BAR_BTN_XS[i] + bottom_dx) * k, (c::BAR_BTN_BOTTOM - bh) * k, bw * k, bh * k, a));
        }
    }
    if let Some(meta) = gpu_skin.meta(&ElementKind::ModeManiaSmall).filter(|m| m.decoded) {
        let (mw, mh) = (tex_w(meta), tex_h(meta));
        let (cx, cy) = c::MODE_ICON_CENTRE;
        out.push(textured(meta, (cx + bottom_dx - mw / 2.0) * k, (cy - mh / 2.0) * k, mw * k, mh * k, a));
    }
    mark(out, start, Group::Down);

    // The mode art may have an opaque backing underneath the client tabs.
    let start = out.len();
    controls::draw_headers(out, gpu_skin, w768, k, compact, a);
    // ================= 信息栏 + 下拉框（压在皮肤大图之上）
    if data.ranked {
        push_art(out, gpu_skin, art::RANKED, c::RANKED_ICON, k, a);
    }
    for i in 0..5 {
        let (x, y) = c::INFO_POS[i];
        let colour = match i {
            2 => data.rate_colour,
            4 => data.difficulty_colour,
            _ => None,
        };
        let rgb = colour.map_or([1.0; 3], |c| c.map(|v| f32::from(v) / 255.0));
        let right = if i == 0 { w768 } else { w768 - c::DROP_GROUP.0 - 72.0 };
        let key = format!("__ss_info{i}");
        controls::label(out, gpu_skin, &key, (x * 1.6, y * 1.6), right - x * 1.6, k, a, rgb);
    }
    for (rect_from_right, name, text) in [
        (c::DROP_GROUP, art::DROP_GROUP, "__ss_group"),
        (c::DROP_SORT, art::DROP_SORT, "__ss_sort"),
    ] {
        let (from_right, y, w, h) = rect_from_right;
        let x = w768 - from_right;
        push_art(out, gpu_skin, name, (x, y, w, h), k, a);
        controls::label(out, gpu_skin, text, (x, c::DROP_TEXT_Y * 1.6), w - 30.0, k, a, [1.0; 3]);
        let (cw, ch, inset) = c::CHEVRON;
        push_art(out, gpu_skin, art::CHEVRON, (x + w - inset - cw, y + (h - ch) / 2.0, cw, ch), k, a);
    }
    mark(out, start, Group::Up);

    // --- 榜单：成绩范围下拉头 + 空态框（或成绩行）---
    let start = out.len();
    if a > 0.001 {
        draw_leaderboard(out, gpu_skin, k, data, a, fade(80.0), t_ms);
    }
    mark(out, start, Group::Leaderboard);

    // ================= 返回钮（动画帧、自然尺寸、左下贴屏角）
    let start = out.len();
    draw_back(out, gpu_skin, t, k, a);
    mark(out, start, Group::Down);

    // ================= 滚动条（实机：屏幕右缘小白标；位置 = 选中谱面在列表中的比例）
    let start = out.len();
    if in_t < 100.0 {
        let scale = 1.6 * k;
        let alpha = a * fade(100.0);
        let position = data.scroll_position.clamp(0.0, 1.0);
        let x = canvas_w - 6.0 * scale;
        for (y, h, tint) in [
            (73.0, 330.0, [0.0, 0.0, 0.0, 0.5 * alpha]),
            (73.0 + 310.0 * position, 20.0, [alpha; 4]),
        ] {
            out.push(solid(x, y * scale, 3.0 * scale, h * scale, tint));
        }
    }
    mark(out, start, Group::Scrollbar);

    // ================= 光标（随片头动作移动；CursorCentre 决定锚点）
    let start = out.len();
    if let Some(meta) = gpu_skin.meta(&ElementKind::Cursor).filter(|m| m.decoded) {
        let target = data.diffs.iter().position(|d| d.selected).unwrap_or(0);
        let (px, py) = cursor_at(t, target, actions, (data.diffs.len(), data.above.len(), data.below.len()), w768);
        let (w, h) = (tex_w(meta), tex_h(meta));
        let (x, y) = if layout.cursor_centre { (px - w / 2.0, py - h / 2.0) } else { (px, py) };
        out.push(textured(meta, x * k, y * k, w * k, h * k, a));
        if let Some(middle) = controls::extra(gpu_skin, SelectExtra::CursorMiddle) {
            let (w, h) = (tex_w(middle) * k, tex_h(middle) * k);
            out.push(textured(middle, px * k - w / 2.0, py * k - h / 2.0, w, h, a));
        }
    }
    mark(out, start, Group::Cursor);

    // 收尾：主控件上下滑离、榜单淡出、carousel 入场平移 + 转场横拉淡出。
    let car_shift = (panel_pull + car_pull) * k;
    for (start, end, group) in groups {
        for sp in &mut out[start..end] {
            match group {
                Group::Up => sp.dst[1] -= shift * k,
                Group::Down => sp.dst[1] += shift * k,
                Group::Leaderboard => {
                    sp.dst[1] -= shift * k;
                    sp.tint = sp.tint.map(|ch| ch * f);
                }
                Group::Carousel => {
                    sp.dst[0] += car_shift;
                    sp.tint = sp.tint.map(|ch| ch * f);
                }
                Group::Cursor => sp.tint = sp.tint.map(|ch| ch * f),
                Group::Scrollbar => {}
            }
        }
    }
}

/// 榜单：成绩范围下拉头 + 本地成绩行（无成绩时画空态框）。
fn draw_leaderboard(out: &mut Vec<Sprite>, skin: &GpuSkin, k: f32, data: &SsData, a: f32, entries_alpha: f32, t_ms: f32) {
    let (hx, hy, hw, hh) = c::LB_HEAD;
    push_art(out, skin, art::DROP_LB, c::LB_HEAD, k, a);
    push_text(out, skin, "__ss_lb_title", c::LB_HEAD_TEXT.0, c::LB_HEAD_TEXT.1, Origin::TopLeft, k, a, [1.0; 3]);
    let (cw, ch, inset) = c::CHEVRON;
    push_art(out, skin, art::CHEVRON, (hx + hw - inset - cw, hy + (hh - ch) / 2.0, cw, ch), k, a);
    let entries_start = out.len();
    if data.scores.is_empty() {
        match skin.meta(&ElementKind::SelectionNorecords).filter(|m| m.decoded) {
            Some(meta) => {
                // 皮肤自带空态贴图：居中对齐到空态区。
                let (w, h) = (tex_w(meta), tex_h(meta));
                let (bx, by, bw, bh) = c::LB_EMPTY;
                out.push(textured(meta, (bx + (bw - w) / 2.0) * k, (by + (bh - h) / 2.0) * k, w * k, h * k, a));
            }
            None => {
                push_art(out, skin, art::NORECORDS, c::LB_EMPTY, k, a);
                push_art(out, skin, art::TROPHY, c::TROPHY, k, a);
                let (x, base, size) = c::LB_EMPTY_TEXT;
                push_line(out, skin, "__ss_lb_empty", x, base, size, k, a, c::LB_EMPTY_COLOUR, false);
            }
        }
    } else {
        // 行底：menu-button-background 左中锚于 (x, J+15)@480，缩放 0.55，
        // RGB 随拍闪灰、精灵 α 0.3（stable 实机行为）。
        for (i, score) in data.scores.iter().take(c::LB_ROWS).enumerate() {
            let since = t_ms - (i as f32 * c::LB_STAGGER_MS).min(2500.0);
            let row_a = a * (since / c::LB_FADE_MS).clamp(0.0, 1.0);
            if row_a <= 0.0 {
                continue;
            }
            let x = c::LB_X - c::LB_SLIDE_X * (1.0 - ease_out_back(since / c::LB_SLIDE_MS));
            let y = c::LB_ROW_Y + i as f32 * c::LB_ROW_SPACING;
            let mid = y + 15.0 * 1.6; // J+15@480
            let grey = data.pulse.map_or(0.0, |pulse| pulse_grey(pulse, i, t_ms));
            let bar_a = c::LB_BAR_ALPHA * row_a;
            let bar_tint = [grey * bar_a, grey * bar_a, grey * bar_a, bar_a];
            match skin.meta(&ElementKind::MenuButtonBackground).filter(|m| m.decoded) {
                Some(meta) => {
                    let (w, h) = (tex_w(meta) * c::LB_BAR_SCALE, tex_h(meta) * c::LB_BAR_SCALE);
                    out.push(Sprite {
                        tex: meta.slot,
                        tint: bar_tint,
                        dst: [x * k, (mid - h / 2.0) * k, w * k, h * k],
                        uv: UV_FULL, angle: 0.0, mode: SpriteBlend::Normal,
                    });
                }
                None => out.push(solid(x * k, (mid - c::PANEL_H_FALLBACK * c::LB_BAR_SCALE / 2.0) * k,
                    440.0 * k, c::PANEL_H_FALLBACK * c::LB_BAR_SCALE * k, bar_tint)),
            }
            if let Some(meta) = skin.meta(&ElementKind::RankingGradeSmall { grade: score.grade.min(5) }).filter(|m| m.decoded) {
                let (w, h) = (tex_w(meta), tex_h(meta));
                let (cx, cy) = c::LB_GRADE;
                out.push(textured(meta, (x + cx - w / 2.0) * k, (y + cy - h / 2.0) * k, w * k, h * k, row_a));
            }
            if score.age.is_some() {
                let (cx, cy, d) = c::LB_ARROW;
                let half = d / 2.0 + c::LB_ARROW_MARGIN;
                push_art(out, skin, art::NEW_SCORE, (x + cx - half, y + cy - half, 2.0 * half, 2.0 * half), k, row_a);
            }
            let at = |(dx, dy): (f32, f32)| ((x + dx) / 1.6, (y + dy) / 1.6);
            for (name, pos, origin) in [
                (format!("__ss_lb{i}_name"), c::LB_NAME, Origin::TopLeft),
                (format!("__ss_lb{i}_line"), c::LB_LINE, Origin::TopLeft),
                (format!("__ss_lb{i}_right"), c::LB_RIGHT, Origin::TopRight),
                (format!("__ss_lb{i}_age"), c::LB_AGE, Origin::CentreLeft),
            ] {
                let (tx, ty) = at(pos);
                push_text(out, skin, &name, tx, ty, origin, k, row_a, [1.0; 3]);
            }
        }
    }
    if data.scores.is_empty() {
        for sprite in &mut out[entries_start..] {
            sprite.tint = sprite.tint.map(|channel| channel * entries_alpha);
        }
    }
}

/// 用户面板：头像、名字、PP、准确率、等级（标签右对齐到冒号位）。
fn draw_user_panel(out: &mut Vec<Sprite>, skin: &GpuSkin, k: f32, data: &SsData, a: f32) {
    let profile = &data.profile;
    let avatar = profile.avatar.as_deref().filter(|n| skin.meta_dynamic(n).is_some()).unwrap_or(art::AVATAR);
    push_art(out, skin, avatar, c::AVATAR, k, a);
    let (px, py) = c::PANEL;
    if profile.rank.is_some() || profile.level.is_some() || profile.pp.is_some() || profile.accuracy.is_some() {
        controls::piano(out, skin, (912.0, 696.0, 30.0, 27.0), k, 0.28 * a, [1.0; 3]);
        push_text(out, skin, "__ss_user_rank", 594.0, 444.0, Origin::TopRight, k, 0.32 * a, [1.0; 3]);
    }
    for (name, (dx, dy)) in [("__ss_user_name", c::PANEL_NAME), ("__ss_user_stats", c::PANEL_STATS)] {
        push_text(out, skin, name, px + dx, py + dy, Origin::TopLeft, k, a, [1.0; 3]);
    }
    if let Some(level) = profile.level {
        if controls::level_bar(out, skin, k, level.fract() as f32, a) { return; }
        let (x, y, w, h) = c::LEVEL_BAR;
        let fill = level.fract() as f32;
        out.push(solid(x * k, y * k, w * k, h * k, [0.0, 0.0, 0.0, 0.5 * a]));
        if fill > 0.0 {
            let col = c::LEVEL_COLOUR;
            out.push(solid(x * k, y * k, w * fill * k, h * k, [col[0] * a, col[1] * a, col[2] * a, a]));
        }
    }
}

/// carousel 全部行（贴图行板 + 缩略图 + 模式图标 + 三行文字 + 星行）。
#[allow(clippy::too_many_arguments)]
fn draw_carousel(
    out: &mut Vec<Sprite>,
    skin: &GpuSkin,
    k: f32,
    w768: f32,
    t: f32,
    data: &SsData,
    selection: crate::intro::Selection,
    a: f32,
) {
    let layout = &skin.layout;
    let active = rgb_of(layout.song_select_active_text);
    let inactive = rgb_of(layout.song_select_inactive_text);
    let thumbs_on = data.thumbnails && layout.skin_version >= c::THUMB_MIN_SKIN_VERSION;
    let thumb_a = (t / c::THUMB_FADE_MS).min(1.0);
    let bar = skin.meta(&ElementKind::MenuButtonBackground).filter(|m| m.decoded);
    let bar_h = bar.map_or(c::PANEL_H_FALLBACK, tex_h);
    let rows = carousel_layout(data.diffs.len(), data.above.len(), data.below.len(), selection, t, w768);
    for row in rows {
        if row.y + bar_h / 2.0 < 0.0 || row.y - bar_h / 2.0 > 768.0 || row.alpha < 0.015 {
            continue;
        }
        let a = a * row.alpha;
        // 行内容：(状态色, 文字名前缀, 缩略图, 是否有难度名行, 星数, 段位, 文字色)
        let single = |p: &SsPanel| p.version.is_some();
        let (col, prefix, thumb, version_line, stars, rank, selected): (
            [f32; 4], String, Option<&str>, bool, Option<f64>, Option<usize>, bool,
        ) = match row.kind {
            PanelKind::Diff(i) => {
                let d = &data.diffs[i];
                let selected = i == selection.row;
                (
                    if selected { c::COL_SELECTED } else { c::COL_SIBLING },
                    format!("__ss_car{i}"),
                    d.thumb.as_deref(),
                    true,
                    d.stars,
                    d.rank,
                    selected,
                )
            }
            PanelKind::Group => {
                let played = data.diffs.iter().any(|d| d.played);
                let lead = data.diffs.first();
                (
                    if played { c::COL_PLAYED } else { c::COL_UNPLAYED },
                    "__ss_car0".to_string(),
                    lead.and_then(|d| d.thumb.as_deref()),
                    data.diffs.len() == 1,
                    None,
                    None,
                    false,
                )
            }
            PanelKind::Above(j) | PanelKind::Below(j) => {
                let (p, name) = match row.kind {
                    PanelKind::Above(_) => (&data.above[j], format!("__ss_up{j}")),
                    _ => (&data.below[j], format!("__ss_dn{j}")),
                };
                (
                    if p.played { c::COL_PLAYED } else { c::COL_UNPLAYED },
                    name,
                    p.thumb.as_deref(),
                    single(p),
                    None,
                    None,
                    false,
                )
            }
        };
        let x = row.x;
        let mut thumbnail = thumb.filter(|_| thumbs_on).and_then(|n| skin.meta_dynamic(n))
            .filter(|m| m.decoded).map(|meta| {
                let (dx, tw, th) = c::THUMB;
                textured(meta, (x + dx) * k, (row.y - th / 2.0) * k, tw * k, th * k, a * thumb_a)
            });
        // The collapsed panel tints its cover with the skin's own artwork.
        let expanded = matches!(row.kind, PanelKind::Diff(_));
        if !expanded {
            out.extend(thumbnail.take());
        }
        let bar_tint = [col[0] * col[3] * a, col[1] * col[3] * a, col[2] * col[3] * a, col[3] * a];
        match bar {
            Some(meta) => {
                let (bw, bh) = (tex_w(meta), tex_h(meta));
                out.push(Sprite {
                    tex: meta.slot,
                    tint: bar_tint,
                    dst: [x * k, (row.y - bh / 2.0) * k, bw * k, bh * k],
                    uv: UV_FULL,
                    angle: 0.0,
                    mode: SpriteBlend::Normal,
                });
            }
            None => out.push(solid(x * k, (row.y - c::PANEL_H_FALLBACK / 2.0) * k, c::PANEL_W_FALLBACK * k,
                c::PANEL_H_FALLBACK * k, bar_tint)),
        }
        out.extend(thumbnail);
        // 模式图标：带难度名的行才有（多难度收起组只有两行文字、无图标）。
        // 三行文字左缘（480）：T + (带模式图标 25 / 否则 8)。
        let text_t = if thumbs_on { c::CAR_TEXT_T.0 } else { c::CAR_TEXT_T.1 };
        let icon_shift = if thumbs_on { 0.0 } else { -112.0 };
        let shift = if version_line {
            let (dx, dy, iw, ih) = c::ICON;
            controls::piano(out, skin, (x + dx + icon_shift, row.y + dy, iw, ih), k, a, if selected { active } else { inactive });
            c::CAR_TEXT_SHIFT.0
        } else {
            c::CAR_TEXT_SHIFT.1
        };
        let (tx, ty) = (x / 1.6 + text_t + shift, row.y / 1.6);
        let text = if selected { active } else { inactive };
        // 兄弟难度行：标题/艺术家行压暗（文字色与行色各半）。
        let dim = matches!(row.kind, PanelKind::Diff(_)) && !selected;
        let (upper_rgb, upper_a) = if dim {
            ([(text[0] + col[0]) / 2.0, (text[1] + col[1]) / 2.0, (text[2] + col[2]) / 2.0], a * c::DIM_ALPHA)
        } else {
            (text, a)
        };
        let [y_title, y_sub, y_ver] = c::CAR_TEXT_Y;
        push_text(out, skin, &format!("{prefix}_title"), tx, ty + y_title, Origin::CentreLeft, k, upper_a, upper_rgb);
        push_text(out, skin, &format!("{prefix}_sub"), tx + 1.0, ty + y_sub, Origin::CentreLeft, k, upper_a, upper_rgb);
        if version_line {
            push_text(out, skin, &format!("{prefix}_ver"), tx + 1.0, ty + y_ver, Origin::CentreLeft, k, a, text);
        }
        if let (Some(rank), PanelKind::Diff(i)) = (rank, row.kind) {
            let silver = match (rank, data.diffs[i].silver) {
                (0, true) => skin.meta(&ElementKind::SelectExtra(SelectExtra::SilverX)),
                (1, true) => skin.meta(&ElementKind::SelectExtra(SelectExtra::SilverS)),
                _ => None,
            };
            let badge = silver.filter(|m| m.decoded)
                .or_else(|| skin.meta(&ElementKind::RankingGradeSmall { grade: rank }));
            if let Some(meta) = badge.filter(|m| m.decoded && m.paints_any) {
                // The leaderboard uses the centre of the same image. A tall
                // left-side badge can cover the piano drawn underneath it.
                let (dx, dy) = c::CAR_BADGE_LEFT;
                let (w, h) = (tex_w(meta), tex_h(meta));
                out.push(textured(meta, (x + dx + icon_shift) * k, (row.y + dy - h / 2.0) * k, w * k, h * k, a));
            }
        }
        // 星行（10 颗底星 + 按星级点亮，补间 50+80j/500ms OutBack；末颗按
        // 小数部分缩放）。
        if let (Some(stars), Some(star_meta)) = (stars, skin.meta(&ElementKind::Star).filter(|m| m.decoded)) {
            let n = stars.clamp(0.0, 10.0) as f32;
            let (sw, sh) = (tex_w(star_meta), tex_h(star_meta));
            let step = sw * c::CAR_STAR_STEP;
            for j in 0..10 {
                let sx = tx * 1.6 + (j as f32 + 0.5) * step;
                let sy = row.y + c::CAR_STAR_DY;
                let star = |scale: f32, alpha: f32| {
                    let (dw, dh) = (sw * scale * k, sh * scale * k);
                    textured(star_meta, sx * k - dw / 2.0, sy * k - dh / 2.0, dw, dh, alpha)
                };
                let mut base = star(c::CAR_STAR_BASE_SCALE, c::CAR_STAR_BASE_ALPHA * a);
                base.mode = SpriteBlend::Additive;
                out.push(base);
                if (j as f32) < n {
                    let delay = c::STAR_DELAY0_MS + c::STAR_DELAY_STEP_MS * j as f32;
                    let tt = ((t - delay) / c::STAR_TWEEN_MS).clamp(0.0, 1.0);
                    let prog = if t < delay { 0.0 } else { ease_out_back(tt) };
                    let target_scale = c::CAR_STAR_FILL_SCALE * 0.5_f32.max((n - j as f32).min(1.0) + j as f32 * 0.04);
                    let s = target_scale * prog;
                    if s > 0.01 {
                        let mut fill = star(s, a);
                        fill.tint = [text[0] * a, text[1] * a, text[2] * a, a];
                        out.push(fill);
                    }
                }
            }
        }
    }
}

/// 片头点击命中（预览交互）：Some(Some(i)) = 选难度 i；Some(None) = 展开/
/// 收起选中组（点选中行或收起的组行）；None = 未命中。
#[cfg(target_arch = "wasm32")]
pub(crate) fn hit_row(
    x: f32, y: f32, t_ms: f32, selection: crate::intro::Selection, data: &SsData, gpu_skin: &GpuSkin,
    w768: f32,
) -> Option<Option<usize>> {
    let bar_h = gpu_skin.meta(&ElementKind::MenuButtonBackground)
        .filter(|m| m.decoded).map(tex_h).unwrap_or(c::PANEL_H_FALLBACK);
    let pull = c::ENTER_X_PULL * approach(c::ENTER_X_K, t_ms);
    carousel_layout(data.diffs.len(), data.above.len(), data.below.len(), selection, t_ms, w768)
        .into_iter()
        .filter(|p| p.alpha >= 0.5 && x >= p.x + pull && (y - p.y).abs() <= bar_h / 2.0)
        .last()
        .and_then(|p| match p.kind {
            PanelKind::Diff(i) if i == selection.row => Some(None),
            PanelKind::Diff(i) => Some(Some(i)),
            PanelKind::Group => Some(None),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carousel_decay_rounds_to_the_same_sample_at_native_and_custom_rates() {
        assert_eq!(approach(c::ENTER_X_K, 122.0), 0.6869735_f32);
        assert_eq!(approach(c::ENTER_X_K, 122.0 / 1.25), 0.7405459_f32);
        assert_eq!(approach(c::ENTER_X_K, -1.0), 1.0);
    }

    #[test]
    fn row_pulse_peaks_on_the_first_beat_after_the_row_appears() {
        // 151 BPM, t = 0 a quarter into a beat: next beat 297.5 ms later.
        let pulse = Pulse { beat_ms: 397.0, phase: 0.25 };
        let peak = 397.0 * 0.75;
        assert_eq!(pulse_grey(pulse, 0, peak - 150.0), 0.0);
        assert!((pulse_grey(pulse, 0, peak) - c::LB_PULSE_GREY).abs() < 1e-6);
        assert!((pulse_grey(pulse, 0, peak - 75.0) - c::LB_PULSE_GREY * 0.25).abs() < 1e-6);
        assert_eq!(pulse_grey(pulse, 0, peak + 900.0), 0.0);
        // Rows trail by 50 ms each.
        assert!((pulse_grey(pulse, 2, peak + 100.0) - c::LB_PULSE_GREY).abs() < 1e-6);
        // Period = ceil(1050 / 794) × 794 = 1588 ms (four beats).
        assert!((pulse_grey(pulse, 0, peak + 1588.0) - c::LB_PULSE_GREY).abs() < 1e-4);
        assert_eq!(pulse_grey(Pulse { beat_ms: 0.0, phase: 0.0 }, 0, 500.0), 0.0);
    }
}
