//! 结算场景 draw-list builder（工 A2：按规格 §8附录A「结算绘制规范 v2」
//! 重锚定——三源交叉定谳：stable 实机反推 × osu-wiki × danser-go）。
//!
//! 坐标系 = x768 统一逻辑空间：位置与尺寸同一比例，屏幕像素 = 逻辑 ×
//! frameH/768；贴图自然像素（@2x ÷2）即 x768 逻辑尺寸。废除旧
//! 「位置×frameH/480、贴图×frameH/768」双轨。坐标不随面板贴图走
//! （wiki 确证固定屏幕坐标）。
//!
//! 层序 = depth 升序（stable SpriteManager 二分插入序，附录A A.1），
//! 同 depth 按创建序（push 序）：BG → overlay .05 → panel .2 →
//! [.8 graph 框/Score/判定计数/combo·acc 计数] → [.81 maxcombo/acc 标签]
//! → [.85 HP 曲线] → [.9 grade/判定标签] → [.94 retry/replay] →
//! [.99 perfect + 顶部压暗条] → [.991 title + 标题三行] → [1.0 白闪]。
//! mod 图标行（.92）见 `mod_icons`。
//!
//! Fields=8 = X 镜像锚；附录A 表内 x768 值已含镜像（W−300 / W−192 直用）。
//! GPU-only（hub 同款纪律；CPU 管线场景缺席，前端停末帧+提示）。

use super::{GpuSkin, Sprite, SpriteBlend, SLOT_WHITE};
use crate::skin::ElementKind;

/// 结算布局锚（x768 逻辑单位；规格 §8附录A A.1 全表）。集中于此勿散落。
pub mod c {
    /// Repeating background overlay rotation in scene milliseconds.
    pub const OVERLAY_PERIOD_MS: f32 = 20_000.0;

    // ---- depth 0.8：数字组（graph 框 → Score → 判定计数 → combo/acc 计数）----
    /// Score 数字 Centre (352,150.4)，FontScore ×1.3，mania **7 位补零**；
    /// 等宽槽 = score-5 逻辑宽、槽内居中。
    pub const SCORE_POS: (f32, f32) = (352.0, 150.4);
    pub const SCORE_SCALE: f32 = 1.3;
    pub const SCORE_GAP: f32 = 2.0 * SCORE_SCALE;
    /// 判定标签槽位 Centre（depth 0.9）：左列 300/200/50 @ x=64，右列
    /// 300g/100/miss @ x=384；行 y=256/352/448。标签驻留 scale 0.5。
    pub const JUDGE_COL_X: [f32; 2] = [64.0, 384.0];
    pub const JUDGE_ROWS_Y: [f32; 3] = [256.0, 352.0, 448.0];
    pub const LABEL_SCALE: f32 = 0.5;
    /// Results counts use the same text scale in both skin layouts.
    pub const COUNT_SCALE: f32 = 1.12;
    /// combo/acc 计数 TopLeft (24,528)/(310.4,528)，FontScore ×1.12（depth 0.8）。
    pub const MAXCOMBO_TEXT_POS: (f32, f32) = (24.0, 528.0);
    pub const ACCURACY_TEXT_POS: (f32, f32) = (310.4, 528.0);

    // ---- depth 0.85：HP 曲线 ----
    pub const CURVE_SIZE: (f32, f32) = (297.6, 137.6);
    /// 线宽 2（x768）；**段终点 HP>0.5 YellowGreen / ≤0.5 Red**（stable 实机反推
    /// Graph.cs:58 的 XNA 色——工 A3 定谳，旧"段均+(0.2,1,0.2)"系 wiki
    /// 混入）；采样 ≤100 点。
    pub const CURVE_LINE_W: f32 = 2.0;
    pub const CURVE_GREEN: [f32; 3] = [154.0 / 255.0, 205.0 / 255.0, 50.0 / 255.0];
    pub const CURVE_RED: [f32; 3] = [1.0, 0.0, 0.0];
    pub const CURVE_MAX_PTS: usize = 100;

    // ---- depth 0.9 / 0.94 / 0.99 / 0.991 / 1.0 ----
    pub const BUTTON_Y: f32 = 576.0;
    /// 顶部黑压暗条 (0,0) 全宽 × 高 96、α0.8（标题可读性衬底——实机缺失已证）。
    pub const TOPBAR_H: f32 = 96.0;
    pub const TOPBAR_ALPHA: f32 = 0.8;
    /// ranking-title @ TopRight (W−32,0)；标题三行 TopLeft
    /// (0,0)/(1.6,32)/(1.6,54.4)（x768），stable 文字字号 22/16/16、无投影。
    pub const TITLE_RIGHT: f32 = 32.0;
    pub const TITLE_LINES_POS: [(f32, f32); 3] = [(0.0, 0.0), (1.6, 32.0), (1.6, 54.4)];
    pub const TITLE_SIZES: [f32; 3] = [22.0, 16.0, 16.0];
    /// 背景压暗（留白：danser 0.75 单源；暂沿视频实测 12%，附录A A.3）。
    pub const BG_DIM_ALPHA: f32 = 0.12;

    /// Base results animation clock starts 300 ms after screen initialization.
    pub const ANIMATION_START_MS: f32 = COVER_HOLD_UNTIL_MS + 300.0;
    pub const T0_MS: f32 = ANIMATION_START_MS + 300.0;
    pub const ROW_STAGGER_MS: f32 = 300.0;
    pub const ROW_FADE_MS: f32 = 300.0;
    pub const COUNT_DELAY_MS: f32 = 200.0;
    /// grade：Scale 2→1 + Fade /1000ms easing#2(QuadIn)；grade<C 叠回声
    /// Scale 1→1.05 Fade 1→0 @ +1000→+3400 easing#1(QuadOut)。
    pub const GRADE_ANIM_MS: f32 = 1000.0;
    pub const GRADE_ECHO_END_MS: f32 = 3400.0;
    /// grade 入场绝对时刻（视频实测 entry+3166；白闪 = 计分完成闪在后）。
    pub const GRADE_START_MS: f32 = 3150.0;
    /// 曲线生长 4000ms（Graph 构造第二参）。
    pub const GRAPH_DRAW_MS: f32 = 4000.0;
    /// 入场白闪：α0.5→0、1400ms，**计分完成闪**（stable 实机反推 entry+300+num2+
    /// 1000，mania num2=2700 → +4000；视频实测 +4250 吻合）。同层 Online
    /// Ranking 按钮挂账未立项。
    pub const FLASH_START_MS: f32 = 4000.0;
    pub const FLASH_ALPHA: f32 = 0.5;
    pub const FLASH_MS: f32 = 1400.0;
    // ---- 合成编排 v5（2026-10-06 定稿：stable 实机反推机制（GameBase 黑幕 10%/帧
    // ≈167ms 盖上→黑屏下换屏→417ms 揭开；R0=Initialize+300 起计数面板
    // 300ms 错峰；score 500ms/位；白闪=计分完成闪 entry+4000）× 视频逐帧
    // 实测互证。v3/v4 顺序错误方案作废）----
    /// 全局黑幕：淡入盖上时长（stable 10%/帧 @60fps）。
    pub const COVER_FADE_IN_MS: f32 = 167.0;
    /// 全黑保持截止（黑屏下"换屏"；stable 头 10 帧保持全黑）。
    pub const COVER_HOLD_UNTIL_MS: f32 = 337.0;
    /// 黑幕揭开时长（stable 4%/帧 ≈417ms；结算页已在底下就位）。
    pub const COVER_REVEAL_MS: f32 = 417.0;
    pub const SCORE_SETTLE_MS: f32 = 500.0;
    pub const SCORE_SPIN_PERIOD_MS: f32 = 1000.0 / 60.0;
    /// 计数文字入场左滑距离（x768；stable x480 40 ×1.6）。
    pub const COUNT_SLIDE_X: f32 = 64.0;
    /// BACK 按钮 @ TopLeft (21.3,700.8) 宽 121.6（stable 视频实测 ÷1.40625
    /// 备案；ranking-back → pause-back）。
    pub const BACK_POS: (f32, f32) = (21.3, 700.8);
    pub const BACK_W: f32 = 121.6;
    /// 游玩尾奏（最后物件命中后）：200ms 正常（判定字自然停留）→ 300ms
    /// 整帧交叉淡出揭示全亮 BG → 呼吸拍至段尾（wasm frame_prepare_gpu
    /// 消费；尾奏机制 = 亮 BG 打底 + 旧帧整体 alpha 淡出，品红安全）。
    pub const TAIL_HOLD_MS: f32 = 200.0;
    pub const TAIL_FADE_MS: f32 = 300.0;
    /// 结算段总长 **6500**（白闪 4000+1400=5400 收；与前端 core/segments.js
    /// 的 RESULTS_MS 同源同步——JS 单独调小会让白闪放不完即冻结）。
    pub const SEGMENT_MS: f32 = 6500.0;
}

/// UV 全幅。
const UV_FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// 结算场景快照（wasm 会话在进入场景时装配）。
pub struct ResultsScene<'a> {
    pub gpu_skin: &'a GpuSkin,
    /// 终局分数（7 位补零由绘制方处理——mania 位宽，附录A）。
    pub score: i64,
    /// 已 round2 的准确率（hub 语义）。
    pub acc: f64,
    pub max_combo: u32,
    /// [300g, 300, 200, 100, 50, miss]（hub 顺序）。
    pub counts: [u32; 6],
    /// 0=SS 1=S 2=A 3=B 4=C 5=D（hub rank 序）。
    pub grade: usize,
    /// 银牌位（回放带 HD/FL）→ 等第贴图取 XH/SH。
    pub silver: bool,
    pub full_combo: bool,
    pub watching_replay: bool,
    pub hp_curve: Option<&'a HpCurve>,
    /// 标题块三行文本（会话期栅格化进 gpu_skin 动态表的名字）。
    pub title_text_names: [&'a str; 3],
    /// mod 图标行（depth .92，见 [`super::mod_icons`]）。
    pub mod_icons: &'a [super::mod_icons::ModIconSlot],
}

/// easing #2 QuadIn（stable 实机反推枚举表）。
fn quad_in(x: f32) -> f32 {
    x * x
}

/// easing #1 QuadOut。
fn quad_out(x: f32) -> f32 {
    x * (2.0 - x)
}

fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

/// Derive unsettled digits from scene time for repeatable renders.
fn spin_digit(col: usize, bucket: u32) -> char {
    let h = (col as u32).wrapping_mul(73856093) ^ bucket.wrapping_mul(19349663);
    (b'0' + (h % 10) as u8) as char
}

/// 判定档（hub counts 序）→ (皮肤元素, stagger 创建序, 列, 行)。
/// stable 创建序 = 300, 200, 50, 300g, 100, miss；列归属：左列
/// 300/200/50，右列 300g/100/miss；行归属两列各自 0/1/2。
fn judge_layout(jidx: usize) -> (ElementKind, usize, usize, usize) {
    let (order, col, row) = [(3, 1, 0), (0, 0, 0), (1, 0, 1), (4, 1, 1), (2, 0, 2), (5, 1, 2)][jidx];
    (ElementKind::RankingHit { judgement: jidx }, order, col, row)
}

/// FontScore 字符 → 皮肤元素（数字/小数点/逗号/百分号/计数 x 后缀）。
fn digit_kind(ch: char) -> Option<ElementKind> {
    Some(match ch {
        '0'..='9' => ElementKind::ScoreDigit {
            digit: ch as usize - '0' as usize,
        },
        ',' => ElementKind::ScoreComma,
        '.' => ElementKind::ScoreDot,
        '%' => ElementKind::ScorePercent,
        'x' => ElementKind::ScoreX,
        _ => return None,
    })
}

/// 逻辑尺寸（x768 单位；@2x ÷2）。
fn tex_w(meta: &super::GpuTextureMeta) -> f32 {
    meta.w as f32 / if meta.is2x { 2.0 } else { 1.0 }
}

fn tex_h(meta: &super::GpuTextureMeta) -> f32 {
    meta.h as f32 / if meta.is2x { 2.0 } else { 1.0 }
}

/// 直通纹理精灵：TopLeft @(x,y)（x768），自然逻辑尺寸 × k（k 在闭包外
/// 统一换算屏幕像素）。@2x 贴图不除会整体 2 倍大——FTR.LK 实机翻车
/// 根因（hub_draw 同款除法）。
fn textured(meta: &super::GpuTextureMeta, x: f32, y: f32, alpha: f32, k: f32) -> Sprite {
    Sprite {
        tex: meta.slot,
        tint: [alpha, alpha, alpha, alpha],
        dst: [x, y, tex_w(meta) * k, tex_h(meta) * k],
        uv: UV_FULL,
        angle: 0.0,
        mode: SpriteBlend::Normal,
    }
}

/// 入场 alpha（自 `start` 起 `ms` 内 0→1）。
fn fade(t_rel: f32, start: f32, ms: f32) -> f32 {
    clamp01((t_rel - start) / ms)
}

/// Draw proportionally spaced score glyphs at the top-left text anchor.
#[allow(clippy::too_many_arguments)]
fn push_digits(
    out: &mut Vec<Sprite>,
    gpu_skin: &GpuSkin,
    text: &str,
    x: f32,
    y: f32,
    scale: f32,
    alpha: f32,
    k: f32,
) {
    let mut pen = x;
    let overlap = gpu_skin.results_score_overlap as f32 * scale;
    for (index, ch) in text.chars().enumerate() {
        if index > 0 {
            pen -= overlap;
        }
        let Some(kind) = digit_kind(ch) else { continue };
        if let Some(meta) = gpu_skin.meta(&kind) {
            if meta.decoded {
                let (gw, gh) = (tex_w(meta) * scale, tex_h(meta) * scale);
                out.push(Sprite {
                    tex: meta.slot,
                    tint: [alpha, alpha, alpha, alpha],
                    dst: [pen * k, y * k, gw * k, gh * k],
                    uv: UV_FULL,
                    angle: 0.0,
                    mode: SpriteBlend::Normal,
                });
                pen += gw;
            }
        }
    }
}

struct HpSegment {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    length: f32,
    colour: [f32; 3],
}

#[derive(Default)]
pub struct HpCurve {
    segments: Vec<HpSegment>,
    length: f32,
}

impl HpCurve {
    pub fn new(samples: &[(f32, f64)]) -> Self {
        let Some(&(start, _)) = samples.first() else {
            return Self::default();
        };
        let duration = samples.last().unwrap().0 - start;
        if duration <= 0.0 {
            return Self::default();
        }

        let mut points = samples.to_vec();
        while points.len() > c::CURVE_MAX_PTS {
            let retained_parity = points.len() % 2;
            points = points.into_iter().skip(retained_parity).step_by(2).collect();
        }
        let (width, height) = c::CURVE_SIZE;
        let mut curve = Self::default();
        for pair in points.windows(2) {
            let (time, hp) = pair[0];
            let (next_time, next_hp) = pair[1];
            let dx = (next_time - time) / duration * width;
            let dy = (hp - next_hp) as f32 * height;
            let length = dx.hypot(dy);
            if length > 0.0 {
                curve.length += length;
                curve.segments.push(HpSegment {
                    x: (time - start) / duration * width,
                    y: (1.0 - hp) as f32 * height,
                    dx,
                    dy,
                    length,
                    colour: if next_hp > 0.5 { c::CURVE_GREEN } else { c::CURVE_RED },
                });
            }
        }
        curve
    }

    fn draw(&self, out: &mut Vec<Sprite>, origin: (f32, f32), k: f32, progress: f32, alpha: f32) {
        let mut remaining = self.length * progress;
        for segment in &self.segments {
            if remaining <= 0.0 {
                break;
            }
            let length = remaining.min(segment.length);
            let portion = length / segment.length;
            let centre_x = origin.0 + segment.x + segment.dx * portion / 2.0;
            let centre_y = origin.1 + segment.y + segment.dy * portion / 2.0;
            let [r, g, b] = segment.colour;
            out.push(Sprite {
                tex: SLOT_WHITE,
                tint: [r * alpha, g * alpha, b * alpha, alpha],
                dst: [
                    (centre_x - length / 2.0) * k,
                    centre_y * k - c::CURVE_LINE_W / 2.0,
                    length * k,
                    c::CURVE_LINE_W,
                ],
                uv: UV_FULL,
                angle: segment.dy.atan2(segment.dx),
                mode: SpriteBlend::Normal,
            });
            remaining -= length;
        }
    }
}

/// 构建结算场景 draw list（层序 = 附录A A.1 depth 升序；编排 = §8 v4：
/// [0,350) 黑闪 → [350,650) 结算页从黑显现 → 内部动画展开）。
/// `t_rel` = 进入场景后毫秒；`bg` = 会话 BG 动态纹理（cover 铺满）。
pub fn build_results_draw_list(
    out: &mut Vec<Sprite>,
    scene: &ResultsScene,
    canvas_w: f32,
    canvas_h: f32,
    bg: Option<(&super::GpuTextureMeta, u32, u32)>,
    t_rel: f32,
) {
    out.clear();
    let k = canvas_h / 768.0; // 唯一比例：x768 逻辑 → 屏幕像素
    let w768 = canvas_w / k;
    let wide = scene.gpu_skin.results_wide;
    let rank_y = if wide { 320.0 } else { 272.0 };
    let graph_y = if wide { 608.0 } else { 576.0 };
    let scene_a = clamp01((t_rel - c::COVER_HOLD_UNTIL_MS) / c::COVER_REVEAL_MS);

    // --- depth 0：谱面 BG cover（全亮不透明；无 BG 谱面 → 不透明黑打底
    // ——品红清屏永不透出，黑幕/元素 alpha 调制因此安全）---
    let mut bg_drawn = false;
    if let Some((meta, bw, bh)) = bg {
        if meta.decoded && bw > 0 && bh > 0 {
            let (bw, bh) = (bw as f32, bh as f32);
            let cover = (canvas_w / bw).max(canvas_h / bh);
            let dw = bw * cover;
            let dh = bh * cover;
            out.push(Sprite {
                tex: meta.slot,
                tint: [1.0, 1.0, 1.0, 1.0],
                dst: [(canvas_w - dw) / 2.0, (canvas_h - dh) / 2.0, dw, dh],
                uv: UV_FULL,
                angle: 0.0,
                mode: SpriteBlend::Normal,
            });
            bg_drawn = true;
        }
    }
    if !bg_drawn {
        out.push(Sprite {
            tex: SLOT_WHITE,
            tint: [0.0, 0.0, 0.0, 1.0],
            dst: [0.0, 0.0, canvas_w, canvas_h],
            uv: UV_FULL,
            angle: 0.0,
            mode: SpriteBlend::Normal,
        });
    }
    let dim_a = c::BG_DIM_ALPHA * scene_a;
    out.push(Sprite {
        tex: SLOT_WHITE,
        tint: [0.0, 0.0, 0.0, dim_a],
        dst: [0.0, 0.0, canvas_w, canvas_h],
        uv: UV_FULL,
        angle: 0.0,
        mode: SpriteBlend::Normal,
    });

    // --- depth 0.05: rotating background overlay ---
    if scene_a > 0.0 {
        if let Some(meta) = scene.gpu_skin.meta(&ElementKind::RankingBackgroundOverlay) {
            if meta.decoded && meta.paints_any {
                let (lw, lh) = (tex_w(meta), tex_h(meta));
                let mut sp = textured(
                    meta,
                    (w768 - 288.0) * k - lw * k / 2.0,
                    (rank_y - lh / 2.0) * k,
                    scene_a,
                    k,
                );
                sp.mode = SpriteBlend::Additive;
                sp.angle = ((t_rel - c::COVER_HOLD_UNTIL_MS) / c::OVERLAY_PERIOD_MS).fract()
                    * std::f32::consts::TAU;
                out.push(sp);
            }
        }
    }

    // --- depth 0.2：panel 整页底图 ---
    if scene_a > 0.0 {
        if let Some(meta) = scene.gpu_skin.meta(&ElementKind::RankingPanel) {
            if meta.decoded {
                let y = if wide { 102.4 } else { 73.6 };
                out.push(textured(meta, 0.0, y * k, scene_a, k));
            }
        }
    }

    // --- depth 0.8 ①：graph 框（曲线本体在 0.85）---
    if scene_a > 0.0 {
        if let Some(meta) = scene.gpu_skin.meta(&ElementKind::RankingGraph) {
            if meta.decoded {
                out.push(textured(meta, 256.0 * k, graph_y * k, scene_a, k));
            }
        }
    }

    // --- depth 0.8: score digits settle from left to right ---
    let score_text = format!("{:07}", scene.score);
    let score_scale = if wide { c::SCORE_SCALE } else { 1.05 };
    let score_gap = if wide {
        c::SCORE_GAP
    } else {
        -scene.gpu_skin.results_score_overlap as f32 * score_scale
    };
    // 等宽槽取 score-5，缺则退任一已解码数字（全缺 → 整块跳过；
    // filter 防 1×1 兜底块撑出退化槽宽）。
    let slot_w = [5usize, 0, 1, 2, 3, 4, 6, 7, 8, 9]
        .iter()
        .find_map(|d| {
            scene
                .gpu_skin
                .meta(&ElementKind::ScoreDigit { digit: *d })
                .filter(|m| m.decoded)
        })
        .map_or(0.0, |m| tex_w(m) * score_scale);
    if slot_w > 0.0 && scene_a > 0.0 {
        let bucket = (t_rel / c::SCORE_SPIN_PERIOD_MS) as u32;
        let n = score_text.len() as f32;
        let block_w = n * slot_w + (n - 1.0) * score_gap;
        let x0 = c::SCORE_POS.0 - block_w / 2.0;
        for (i, ch) in score_text.chars().enumerate() {
            let settle = c::ANIMATION_START_MS + (i as f32 + 1.0) * c::SCORE_SETTLE_MS;
            let shown = if t_rel >= settle { ch } else { spin_digit(i, bucket) };
            let Some(kind) = digit_kind(shown) else { continue };
            if let Some(meta) = scene.gpu_skin.meta(&kind) {
                if meta.decoded {
                    let (dw, dh) = (tex_w(meta) * score_scale, tex_h(meta) * score_scale);
                    let cx = x0 + i as f32 * (slot_w + score_gap) + slot_w / 2.0;
                    let cy = c::SCORE_POS.1;
                    out.push(Sprite {
                        tex: meta.slot,
                        tint: [scene_a, scene_a, scene_a, scene_a],
                        dst: [(cx - dw / 2.0) * k, (cy - dh / 2.0) * k, dw * k, dh * k],
                        uv: UV_FULL,
                        angle: 0.0,
                        mode: SpriteBlend::Normal,
                    });
                }
            }
        }
    }

    // --- depth 0.8: final counts enter after their labels ---
    let count_pose = |entrance| {
        let progress = quad_out(fade(t_rel, entrance + c::COUNT_DELAY_MS, c::ROW_FADE_MS));
        ((1.0 - progress) * c::COUNT_SLIDE_X, progress * scene_a)
    };
    for jidx in 0..6usize {
        let (_, order, col, row) = judge_layout(jidx);
        let entrance = c::T0_MS + order as f32 * c::ROW_STAGGER_MS;
        let (slide, alpha) = count_pose(entrance);
        if alpha > 0.0 {
            let y_offset = if wide { -25.6 } else { -40.0 };
            push_digits(
                out,
                scene.gpu_skin,
                &format!("{}x", scene.counts[jidx]),
                c::JUDGE_COL_X[col] + 64.0 - slide,
                c::JUDGE_ROWS_Y[row] + y_offset,
                c::COUNT_SCALE,
                alpha,
                k,
            );
        }
    }

    let stats = [
        (ElementKind::RankingMaxCombo, 8.0, c::MAXCOMBO_TEXT_POS, format!("{}x", scene.max_combo)),
        (ElementKind::RankingAccuracy, 291.2, c::ACCURACY_TEXT_POS, format!("{:.2}%", scene.acc)),
    ];
    for (i, (_, _, (x, y), text)) in stats.iter().enumerate() {
        let entrance = c::T0_MS + (6 + i) as f32 * c::ROW_STAGGER_MS;
        let (slide, alpha) = count_pose(entrance);
        if alpha > 0.0 {
            push_digits(out, scene.gpu_skin, text, x - slide, *y, c::COUNT_SCALE, alpha, k);
        }
    }

    // --- depth 0.81: stat labels fade at their fixed anchors ---
    for (i, (kind, x, _, _)) in stats.iter().enumerate() {
        let entrance = c::T0_MS + (6 + i) as f32 * c::ROW_STAGGER_MS;
        let progress = quad_in(fade(t_rel, entrance, c::ROW_FADE_MS));
        if progress > 0.0 {
            if let Some(meta) = scene.gpu_skin.meta(kind).filter(|m| m.paints_any) {
                let y = if wide { 480.0 } else { 499.2 };
                out.push(textured(meta, *x * k, y * k, progress * scene_a, k));
            }
        }
    }

    // --- depth 0.85: reveal the curve at a constant speed along its path ---
    if let Some(curve) = scene.hp_curve {
        let inset = if wide { 8.0 } else { 16.0 };
        let progress = fade(t_rel, c::ANIMATION_START_MS, c::GRAPH_DRAW_MS);
        curve.draw(out, (256.0 + inset, graph_y + inset), k, progress, scene_a);
    }

    // --- depth 0.9 ①：grade 大徽章（整块 1:1；Scale 2→1 + Fade QuadIn
    // 1000ms；grade<C 叠回声 QuadOut 1→1.05/1→0）---
    let grade = scene.grade.min(5);
    if let Some(meta) = scene
        .gpu_skin
        .meta(&ElementKind::RankingGrade { grade, silver: scene.silver })
    {
        if meta.decoded {
            let start = c::GRADE_START_MS;
            let p = clamp01((t_rel - start) / c::GRADE_ANIM_MS);
            if p > 0.0 {
                let ease = quad_in(p);
                let scale_f = 2.0 - ease;
                let alpha = ease * scene_a;
                let w = tex_w(meta) * scale_f;
                let h = tex_h(meta) * scale_f;
                let cx = (w768 - 192.0) * k;
                let cy = rank_y * k;
                out.push(Sprite {
                    tex: meta.slot,
                    tint: [alpha, alpha, alpha, alpha],
                    dst: [cx - w * k / 2.0, cy - h * k / 2.0, w * k, h * k],
                    uv: UV_FULL,
                    angle: 0.0,
                    mode: SpriteBlend::Normal,
                });
                if grade < 4 {
                    let q0 = start + c::GRADE_ANIM_MS;
                    // 回声窗钳段内保险：v4 下 3000+3400=6400 恰为
                    // SEGMENT−100（钳制退化恒等），段长再调时兜底。
                    let q1 = (start + c::GRADE_ECHO_END_MS).min(c::SEGMENT_MS - 100.0);
                    if t_rel >= q0 {
                        let e = quad_out(clamp01((t_rel - q0) / (q1 - q0)));
                        let scale_e = 1.0 + 0.05 * e;
                        let alpha_e = (1.0 - e) * scene_a;
                        if alpha_e > 0.0 {
                            let w2 = tex_w(meta) * scale_e;
                            let h2 = tex_h(meta) * scale_e;
                            out.push(Sprite {
                                tex: meta.slot,
                                tint: [alpha_e, alpha_e, alpha_e, alpha_e],
                                dst: [cx - w2 * k / 2.0, cy - h2 * k / 2.0, w2 * k, h2 * k],
                                uv: UV_FULL,
                                angle: 0.0,
                                mode: SpriteBlend::Normal,
                            });
                        }
                    }
                }
            }
        }
    }

    // --- depth 0.9 ②：判定标签（Centre 槽位；驻留 scale 0.5、入场
    // 1→0.5；1×1 透明占位 = 作者隐藏 → 跳过，计数照排）---
    for jidx in 0..6usize {
        let (kind, order, col, row) = judge_layout(jidx);
        let start = c::T0_MS + order as f32 * c::ROW_STAGGER_MS;
        let p = quad_in(fade(t_rel, start, c::ROW_FADE_MS));
        let alpha = p * scene_a;
        if alpha <= 0.0 {
            continue;
        }
        if let Some(meta) = scene.gpu_skin.meta(&kind) {
            if meta.decoded && meta.paints_any {
                let sc = 1.0 - (1.0 - c::LABEL_SCALE) * p;
                let (lw, lh) = (tex_w(meta) * sc, tex_h(meta) * sc);
                let cx = c::JUDGE_COL_X[col] * k;
                let cy = c::JUDGE_ROWS_Y[row] * k;
                out.push(Sprite {
                    tex: meta.slot,
                    tint: [alpha, alpha, alpha, alpha],
                    dst: [cx - lw * k / 2.0, cy - lh * k / 2.0, lw * k, lh * k],
                    uv: UV_FULL,
                    angle: 0.0,
                    mode: SpriteBlend::Normal,
                });
            }
        }
    }

    // --- depth 0.92：mod 图标行（场景入场起 500ms/个错峰入场）---
    super::mod_icons::draw_row(
        out,
        scene.gpu_skin,
        scene.mod_icons,
        super::mod_icons::RESULTS_ROW,
        canvas_w,
        canvas_h,
        t_rel,
        scene_a,
    );

    // --- depth 0.94: the available action takes the upper right slot ---
    if scene_a > 0.0 {
        let action = if scene.watching_replay {
            ElementKind::RankingReplay
        } else {
            ElementKind::RankingRetry
        };
        if let Some(meta) = scene.gpu_skin.meta(&action).filter(|m| m.paints_any) {
            out.push(textured(
                meta,
                canvas_w - tex_w(meta) * k,
                (c::BUTTON_Y - tex_h(meta) / 2.0) * k,
                0.7 * scene_a,
                k,
            ));
        }
        if let Some(meta) = scene.gpu_skin.meta(&ElementKind::RankingBack) {
            if meta.decoded {
                // 视频实测宽 121.6 x768 等比缩放（不取自然尺寸——各皮肤
                // pause-back 贴图尺寸各异）。
                let s = c::BACK_W / tex_w(meta).max(1.0);
                out.push(Sprite {
                    tex: meta.slot,
                    tint: [scene_a, scene_a, scene_a, scene_a],
                    dst: [
                        c::BACK_POS.0 * k,
                        c::BACK_POS.1 * k,
                        tex_w(meta) * s * k,
                        tex_h(meta) * s * k,
                    ],
                    uv: UV_FULL,
                    angle: 0.0,
                    mode: SpriteBlend::Normal,
                });
            }
        }
    }

    // --- depth 0.99：perfect（满连，Centre）+ 顶部黑压暗条 ---
    let perfect_entrance = c::T0_MS + 9.0 * c::ROW_STAGGER_MS;
    let perfect_progress = quad_in(fade(t_rel, perfect_entrance, c::ROW_FADE_MS));
    let perfect_alpha = perfect_progress * scene_a;
    if scene.full_combo && perfect_alpha > 0.0 {
        if let Some(meta) = scene.gpu_skin.meta(&ElementKind::RankingPerfect) {
            if meta.decoded {
                let scale = 1.1 - 0.1 * perfect_progress;
                let (lw, lh) = (tex_w(meta) * scale, tex_h(meta) * scale);
                let cx = (if wide { 416.0 } else { 320.0 }) * k;
                let cy = 688.0 * k;
                out.push(Sprite {
                    tex: meta.slot,
                    tint: [perfect_alpha, perfect_alpha, perfect_alpha, perfect_alpha],
                    dst: [cx - lw * k / 2.0, cy - lh * k / 2.0, lw * k, lh * k],
                    uv: UV_FULL,
                    angle: 0.0,
                    mode: SpriteBlend::Normal,
                });
            }
        }
    }
    out.push(Sprite {
        tex: SLOT_WHITE,
        tint: [0.0, 0.0, 0.0, c::TOPBAR_ALPHA * scene_a],
        dst: [0.0, 0.0, canvas_w, c::TOPBAR_H * k],
        uv: UV_FULL,
        angle: 0.0,
        mode: SpriteBlend::Normal,
    });

    // --- depth 0.991：ranking-title 头图（TopRight (W−32,0)）+ 标题三行
    // （动态纹理按最终像素栅格化、1:1 绘制——隐含画布恒 1080p（k==K），
    // 换分辨率需同步重栅格化，同 songselect push_text）---
    if scene_a > 0.0 {
        if let Some(meta) = scene.gpu_skin.meta(&ElementKind::RankingTitle) {
            if meta.decoded {
                let lw = tex_w(meta);
                out.push(textured(meta, (w768 - c::TITLE_RIGHT) * k - lw * k, 0.0, scene_a, k));
            }
        }
        for (i, name) in scene.title_text_names.iter().enumerate() {
            if let Some(meta) = scene.gpu_skin.meta_dynamic(name) {
                if meta.decoded {
                    out.push(Sprite {
                        tex: meta.slot,
                        tint: [scene_a, scene_a, scene_a, scene_a],
                        dst: [
                            c::TITLE_LINES_POS[i].0 * k,
                            c::TITLE_LINES_POS[i].1 * k,
                            meta.w as f32,
                            meta.h as f32,
                        ],
                        uv: UV_FULL,
                        angle: 0.0,
                        mode: SpriteBlend::Normal,
                    });
                }
            }
        }
    }

    // --- depth 1.0：白闪 α0.5→0（grade 落定同刻起跳、1400ms——stable 实机反推
    // :487 定谳；段末冻结帧已出窗）---
    if t_rel >= c::FLASH_START_MS {
        let flash_a = c::FLASH_ALPHA * (1.0 - (t_rel - c::FLASH_START_MS) / c::FLASH_MS);
        if flash_a > 0.0 {
            out.push(Sprite {
                tex: SLOT_WHITE,
                tint: [flash_a, flash_a, flash_a, flash_a],
                dst: [0.0, 0.0, canvas_w, canvas_h],
                uv: UV_FULL,
                angle: 0.0,
                mode: SpriteBlend::Normal,
            });
        }
    }

    // --- 全局黑幕（最顶层；stable GameBase 转场层 Color.Black：167ms 盖上
    // → 保持至 337（黑屏下"换屏"）→ 417ms 揭开露出结算页；白闪时刻幕已
    // 收完，互不重叠）---
    let cover_a = if t_rel < c::COVER_FADE_IN_MS {
        t_rel / c::COVER_FADE_IN_MS
    } else if t_rel < c::COVER_HOLD_UNTIL_MS {
        1.0
    } else {
        1.0 - scene_a
    };
    if cover_a > 0.0 {
        out.push(Sprite {
            tex: SLOT_WHITE,
            tint: [0.0, 0.0, 0.0, cover_a],
            dst: [0.0, 0.0, canvas_w, canvas_h],
            uv: UV_FULL,
            angle: 0.0,
            mode: SpriteBlend::Normal,
        });
    }
}
