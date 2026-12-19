//! hub HUD 绘制（GPU 管线专用，D11：hub 只铺 GPU、CPU fallback 无 HUD）。
//!
//! stable 语义依据 = 项目记忆 hub-mods-kaoju §9-15（2026-10-03 批 2 六路
//! 深挖）。屏幕空间层：分数/acc/血条锚屏幕，combo/判定显示锚舞台。
//! 绘制顺序 = 本函数内的 push 顺序（HUD 在既有轨道/光效之上）。
//!
//! ✱ 标记的常量为 lazer 近似/单皮肤标定值，待用户 stable 截图校准——
//! 全部集中在 [`hud`] 模块，勿散落。

use super::{drawlist::disc_sprite, GpuSkin, Sprite, SpriteBlend, SLOT_WHITE};
use crate::hub::ProgressBar;
use crate::render::FrameParams;
use crate::skin::{ElementKind, ManiaLayout};

/// hub HUD 屏幕空间常量。
pub mod hud {
    /// HUD 字体所在屏幕空间高度（osupixel）：字体跟 standard 侧一样活在
    /// 768 屏幕空间，mania 台面 480 只是其中的 playfield 空间——两空间
    /// 勿混（2026-10-03 实机勘误，四组 advance 同锚验证）。
    pub const HUD_SPACE_PX: f32 = 768.0;
    /// 分数/acc 距屏幕右缘（stable 实测 ≈24px@1440；720 基准绝对像素，
    /// 1080p 化时改 font_px 相对量）。
    pub const SCORE_RIGHT_MARGIN_PX: f32 = 11.5;
    /// 分数行盒顶 = 画布顶（stable 实测 ink 20-56px@1440：贴图自带 8px 顶空
    /// +AA 边缘 ≈3 文件像素正好落在 10px@720 的 ink 顶上，盒顶 0 双边闭合；
    /// 视觉留白来自贴图，非定位）。
    pub const SCORE_TOP_PX: f32 = 0.0;
    /// 分数行与 acc 行的行距（stable 实测 acc ink 84-106px@1440 反推，
    /// 含同一 AA 校准；720 基准绝对像素，随 1080p 化一并改相对量）。
    pub const ACC_ROW_GAP_PX: f32 = 4.5;
    /// 分数数字缩放（peppy PR#10531："stable is supposed to be 0.96f"）。
    pub const SCORE_SCALE: f32 = 0.96;
    /// acc 数字与 percent 垫片共用缩放 = 0.96×0.6（垫片旧考据"与分数同
    /// 缩放"系误拆：stable 实测 518×0.576×1.875 = 556px@1440，旧记的
    /// 1.086 即 0.576×1.875 的乘积）。
    pub const ACC_SCALE: f32 = 0.576;
    /// 分数前导零位数（stable classic；用户截图 00198033 实证）。
    pub const SCORE_DIGITS: usize = 8;
    /// 血条缩放（wiki Skinning/Interface："scaled to 0.7x size"）。
    pub const HP_BAR_SCALE: f32 = 0.7;
    /// 进度盘（stable 二进制实测，768 屏幕空间 osupx）：环 = circularmetre
    /// 纹理（中径 11.6/厚 2.2，核心不透明）⊃ 饼楔 = 纯色三角扇 r=10（stable
    /// 硬编码 10 osu）⊃ 中心点 ⌀2.75。楔 tint 为**预乘**色（管线预乘混合，
    /// 直传会洗成不透明白）。
    /// 环中径（circularmetre 贴图原生 ⌀≈31.5px ÷2? ——第二轮stable 实机反推定稿：
    /// 环 = circularmetre 贴图整图 ×屏高/768 绘制，贴图原生 ⌀≈32–33px
    /// （楔等价 20×480/768×2 反推 + 用户实测 46px@1080 互证）。程序化
    /// 近似取中径 15.25/厚 2.2 osupixel（×uiScale = 屏高/768）。
    pub const DIAL_RING_MID_OSU: f32 = 15.25;
    pub const DIAL_RING_WIDTH_OSU: f32 = 2.2;
    /// 饼楔半径（stable 硬编码 10f）——注意缩放链与环不同：楔 ×屏高/480。
    pub const DIAL_PIE_RADIUS_OSU: f32 = 10.0;
    /// 中心圆点直径（stable 实机反推 ⌀2.75，768 屏幕空间，×屏高/768）。
    pub const DIAL_DOT_DIAMETER_OSU: f32 = 2.75;
    /// lead-in 黄绿 (199,255,47) / 播放白，α=0.6，预乘（RGB 已乘 α）。
    pub const DIAL_INTRO_COLOUR: [f32; 4] = [199.0 / 255.0 * 0.6, 0.6, 47.0 / 255.0 * 0.6, 0.6];
    pub const DIAL_PLAY_COLOUR: [f32; 4] = [0.6, 0.6, 0.6, 0.6];
    /// 判定显示寿命（FadeIn20 → 保持160 → FadeOut40，lazer 逐字）。
    pub const JUDGEMENT_LIFETIME_MS: f32 = 220.0;
    // HUD 字体缩放（2026-10-03 二次实机勘误）：legacy 字体按 1x 贴图 ×k
    // 画在 768 osupixel 屏幕空间（font_px = canvas_h/768）。上一轮"直接画
    // 480 空间"系空间混淆：480/768 = 0.625，其倒数 1.6 正是旧注"不走
    // /1.6"的来源。stable 实测（FTR.LK，2560×1440，S=1.875）四组 advance
    // 同锚：score ≈34.4px（=19×0.96×1.875 = 34.2）、acc ≈20、combo ≈35、
    // percent 垫片 556（=518×0.576×1.875 = 559），误差 ≤1%；480 模型全数
    // 偏离。combo/判定显示的"位置"仍在 480 台面空间：ComboPosition ini=
    // 130，盒中心 = 130×3.0 = 390px 精确（实测 ink 中心 397px 偏低 4 文件
    // 像素×1.875 = 7.5px，系贴图墨迹中心低于盒中心，ink 顶/底 378/416
    // 双边闭合）。
}

/// 判定档索引 → 判定显示元素。
fn hit_kind(jidx: usize) -> ElementKind {
    match jidx {
        0 => ElementKind::Hit300g,
        1 => ElementKind::Hit300,
        2 => ElementKind::Hit200,
        3 => ElementKind::Hit100,
        4 => ElementKind::Hit50,
        _ => ElementKind::Hit0,
    }
}

/// 字符 → 数字字体元素（数字/标点；元素名在装载期已按前缀解析，
/// 这里只选 kind）。
fn glyph_kind(ch: char) -> ElementKind {
    match ch {
        '0'..='9' => ElementKind::ScoreDigit {
            digit: ch as usize - '0' as usize,
        },
        ',' => ElementKind::ScoreComma,
        '.' => ElementKind::ScoreDot,
        '%' => ElementKind::ScorePercent,
        _ => ElementKind::ScoreDigit { digit: 0 },
    }
}

const UV_FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// 直通纹理精灵（等比 1:1，屏幕像素 = dst 单位）。
fn textured(tex: u32, x: f32, y: f32, w: f32, h: f32) -> Sprite {
    Sprite {
        tex,
        tint: [1.0, 1.0, 1.0, 1.0],
        dst: [x, y, w, h],
        uv: UV_FULL,
        angle: 0.0,
        mode: SpriteBlend::Normal,
    }
}

/// Song progress v (stable :3863 same formula; t = `now_ms`, t0 = first hit,
/// L = the lead-in constant below — **decoupled from the song-select segment
/// length**: an earlier version misused SEGMENT_MS as L, which only matched
/// numerically while that segment was 3000). v < 0 = lead-in, 0..1 = playing.
/// Shared by the pie dial and the horizontal bars.
fn song_progress(now_ms: f32, first_hit_ms: f32, last_hit_ms: f32) -> f32 {
    const LEAD_IN_L_MS: f32 = 3000.0;
    let seg = LEAD_IN_L_MS;
    if now_ms < first_hit_ms {
        (-1.0 + (now_ms + seg) / (seg + first_hit_ms.max(1.0))).clamp(-2.0, 1.0)
    } else {
        ((now_ms - first_hit_ms) / (last_hit_ms - first_hit_ms).max(1.0)).clamp(0.0, 1.0)
    }
}

/// Horizontal progress bar (stable 取证 2026-12-07): two additive quads of
/// 3u height — the full-width track (white, alpha 20/255) and the fill
/// (255,255,128 at alpha 128/255, width = clamp(progress, 0, 1) × track, so
/// zero during lead-in). SrcAlpha/One blending = the pipeline's One/One on
/// the premultiplied tint. Returns `(premultiplied tint, [x, y, w, h] px)`,
/// track first. `u` = px per 480-high osu unit; `score_row_h_u` = score
/// digit row height in u (0 without score sprites).
fn progress_bar_quads(
    style: ProgressBar,
    canvas_w: f32,
    u: f32,
    score_row_h_u: f32,
    progress: f32,
) -> [([f32; 4], [f32; 4]); 2] {
    let w_u = canvas_w / u;
    // Right-anchored X is measured from the screen's right edge.
    let (x_u, width_u, y_u) = match style {
        ProgressBar::TopRight => (w_u - 178.0, 170.0, score_row_h_u - 2.0),
        ProgressBar::BottomRight => (w_u - 118.0, 118.0, 460.0),
        ProgressBar::Bottom | ProgressBar::Pie => (0.0, w_u, 477.0),
    };
    let premul = |rgb: [f32; 3], a: f32| [rgb[0] * a, rgb[1] * a, rgb[2] * a, a];
    let (x, y, h) = (x_u * u, y_u * u, 3.0 * u);
    let track_w = width_u * u;
    [
        (premul([1.0, 1.0, 1.0], 20.0 / 255.0), [x, y, track_w, h]),
        (
            premul([1.0, 1.0, 128.0 / 255.0], 128.0 / 255.0),
            [x, y, track_w * progress.clamp(0.0, 1.0), h],
        ),
    ]
}

/// hub HUD 逐帧精灵装配。`widths` 为各列宽（playfield 单位）。
#[allow(clippy::too_many_arguments)]
pub fn draw_hub(
    out: &mut Vec<Sprite>,
    skin: &GpuSkin,
    layout: &ManiaLayout,
    col_x_px: &[f32],
    widths: &[f32],
    scale: f32,
    p: &FrameParams,
    hub: &crate::hub::HubSnapshot,
    any_held: bool,
) {
    let font_px = p.canvas_h as f32 / hud::HUD_SPACE_PX; // 字体：768 屏幕空间
    let stage_right = col_x_px[col_x_px.len() - 1] + widths[widths.len() - 1] as f32 * scale;
    let stage_cx = col_x_px[0] + (stage_right - col_x_px[0]) / 2.0;

    // ---- 分数：8 位前导零、右对齐屏幕右缘、×0.96、定宽（按"5"推进）；
    //      有追赶状态时画显示值（1000ms Out 爬升，§16），否则直绘目标值----
    let score_disp = hub.display.as_ref().map(|d| d.score).unwrap_or(hub.score);
    let score_text = format!(
        "{:0>width$}",
        score_disp.round() as u64,
        width = hud::SCORE_DIGITS
    );
    let five_meta = skin.meta_anim(&ElementKind::ScoreDigit { digit: 5 }, 0.0);
    let digit_advance = five_meta
        .map(|m| tex_w_1x(m) * hud::SCORE_SCALE * font_px)
        .unwrap_or(19.0 * hud::SCORE_SCALE * font_px);
    // 分数行高 = 数字贴图真实画高（acc 行顶 = 盒顶 + 行高 + 行距）。
    let score_row_h = five_meta
        .map(|m| tex_h_1x(m) * hud::SCORE_SCALE * font_px)
        .unwrap_or(35.0 * hud::SCORE_SCALE * font_px);
    let mut x_right = p.canvas_w as f32 - hud::SCORE_RIGHT_MARGIN_PX;
    for ch in score_text.chars().rev() {
        let kind = glyph_kind(ch);
        let Some(m) = skin.meta_anim(&kind, 0.0) else {
            continue;
        };
        if !m.decoded || !m.paints_any {
            continue;
        }
        let w = tex_w_1x(m) * hud::SCORE_SCALE * font_px;
        let h = tex_h_1x(m) * hud::SCORE_SCALE * font_px;
        // 定宽推进只对数字；标点自然宽。Overlap = 字距减量。
        let is_digit = matches!(ch, '0'..='9');
        x_right -= if is_digit {
            (digit_advance - layout.score_overlap as f32 * font_px)
                .max(w * 0.25)
        } else {
            w
        };
        out.push(textured(m.slot, x_right, hud::SCORE_TOP_PX, w, h));
    }

    // ---- acc 四件套：分数行正下方同右锚；从右往左 percent→小数两位→
    //      dot→整数位；percent 垫片按 acc 缩放（宽度=整体左移量）；
    //      进度盘（歌曲进度，非 acc）挂最左。----
    let acc_row_top = hud::SCORE_TOP_PX + score_row_h + hud::ACC_ROW_GAP_PX;
    let mut x = p.canvas_w as f32 - hud::SCORE_RIGHT_MARGIN_PX;
    if let Some(m) = skin.meta_anim(&ElementKind::ScorePercent, 0.0) {
        if m.decoded && m.paints_any {
            let w = tex_w_1x(m) * hud::ACC_SCALE * font_px;
            let h = tex_h_1x(m) * hud::ACC_SCALE * font_px;
            x -= w;
            out.push(textured(m.slot, x, acc_row_top, w, h));
        }
    }
    let acc_disp = hub.display.as_ref().map(|d| d.acc).unwrap_or(hub.acc);
    let acc_pct = (acc_disp * 100.0 * 100.0).round() / 100.0; // round 两位（stable 语义，底账 §20）
    // stable 格式 "{0:00.00}%"：整数两位补零（4.5% → "04.50%"）。
    let acc_text = format!("{:05.2}", acc_pct);
    // 数字走 "5" 字宽的等宽网格、**字形在格内居中**（stable 截图实证的
    // 宽字距观感）；特殊符号（dot/percent）自然宽。字符贴图缺失 = 静默
    // 跳过不占位。
    let acc_grid = five_meta
        .map(|m| tex_w_1x(m) * hud::ACC_SCALE * font_px)
        .unwrap_or(19.0 * hud::ACC_SCALE * font_px);
    // Lay out `text` right-to-left from the percent's left edge; returns
    // (slot, draw_x, w, h) per drawn glyph, rightmost first.
    let acc_right = x;
    let layout_acc = |text: &str| -> Vec<(u32, f32, f32, f32)> {
        let mut x = acc_right;
        let mut glyphs = Vec::new();
        for ch in text.chars().rev() {
            let kind = glyph_kind(ch);
            let Some(m) = skin.meta_anim(&kind, 0.0) else {
                continue;
            };
            if !m.decoded || !m.paints_any {
                continue;
            }
            let w = tex_w_1x(m) * hud::ACC_SCALE * font_px;
            let h = tex_h_1x(m) * hud::ACC_SCALE * font_px;
            let is_digit = matches!(ch, '0'..='9');
            x -= if is_digit { acc_grid } else { w };
            let draw_x = x + if is_digit { (acc_grid - w) / 2.0 } else { 0.0 };
            glyphs.push((m.slot, draw_x, w, h));
        }
        glyphs
    };
    for (slot, draw_x, w, h) in layout_acc(&acc_text) {
        out.push(textured(slot, draw_x, acc_row_top, w, h));
    }
    // 进度盘锚定量在固定参考串 "00.00" 上测，不随实际 acc 文本变：
    // 100.00%（三位整数）↔ 99.xx%（两位）或字形宽度差都不再挪动进度盘
    // （用户裁定：固定在两位整数时的位置）。
    let dial_ref = layout_acc("00.00");
    // 参考串最左字形左缘（无字形回退=笔位）与其行高（无字形回退=默认 1x 高）。
    let acc_left = dial_ref.iter().map(|g| g.1).fold(acc_right, f32::min);
    let acc_digit_h = dial_ref
        .last()
        .map(|g| g.3)
        .unwrap_or(14.0 * hud::ACC_SCALE * font_px);
    // 进度盘（stable 绘制链逐行重建 2026-10-08 第二轮证伪重查）：组件 =
    // circularmetre 贴图环（整图 ×屏高/768，原生 ⌀≈32px → 1080p ≈45px，
    // 用户实测 46 互证）+ 纯色饼楔（r=10 osupx × **屏高/480**——与环不同
    // 缩放链，楔 ⌀45 正好填满环内）+ 中心圆点（贴图内容，贴图取不到，
    // 与环一样程序化补画；用户实机裁定 2026-12-05 盘心有点）。进度映射（Player :3863）：t ≤ 首物件 → v = −1 +
    // (t+L)/(L+t0)：**开局满盘绿、空缺扇自 12 点顺时针啃开**（v=−1 满绿
    // → v=0 绿尽）；t > 首物件 → 白楔 12 点起顺时针 v×360°。钳 [−2,1]。
    // 颜色：v<0 绿 (199,255,47) / v≥0 白，α0.6（预乘）。绘制序：楔在下、
    // 环贴图在上、圆点最上。位置：盘心 = acc 参考串 "00.00%" 左缘再往左
    // 24 osupixel（480 系），垂直与 acc 数字行居中齐平（用户实机裁定
    // 2026-12-05）——两条缩放链（环 uiScale=屏高/768、楔/位置
    // worldScale=屏高/480）不可合并。三件均为着色器解析抗锯齿圆盘。
    // L（lead-in 域）= 稳定口径的 lead-in 时间量（独立常量 3000，**与
    // 选曲段时长无关**——详见下方 lead-in 分支的注释）。
    let dial_cx = acc_left - 24.0 * scale;
    // 锚 Y = acc 数字行中线（acc_row_top 与字高已是像素，勿再乘缩放——
    // 曾重复 ×屏高/768，1080p 下盘心比 acc 低约 33px）。
    let dial_cy = acc_row_top + acc_digit_h * 0.5;
    let progress = (hub.last_hit_ms > hub.first_hit_ms)
        .then(|| song_progress(p.now_ms, hub.first_hit_ms, hub.last_hit_ms));
    // Horizontal bar styles replace the dial entirely (stable 取证 2026-12-07).
    if let Some(v) = progress.filter(|_| hub.progress_bar != ProgressBar::Pie) {
        let score_row_h_u = five_meta
            .map(|m| tex_h_1x(m) * hud::SCORE_SCALE * font_px / scale)
            .unwrap_or(0.0);
        for (tint, dst) in
            progress_bar_quads(hub.progress_bar, p.canvas_w as f32, scale, score_row_h_u, v)
        {
            out.push(Sprite {
                tex: SLOT_WHITE,
                tint,
                dst,
                uv: UV_FULL,
                angle: 0.0,
                mode: SpriteBlend::Additive,
            });
        }
    }
    if let Some(v) = progress.filter(|_| hub.progress_bar == ProgressBar::Pie) {
        let (pie_start, pie_span, colour) = if v < 0.0 {
            // lead-in：开局满盘绿，空缺扇自 12 点顺时针啃开 |v|×360°。
            let g = (-v).min(1.0);
            // 绿弧 = [空缺末, 12 点+360°]：开局满绿，空缺自 12 点顺时针啃
            // g×360°，绿尾被推着顺时针跑一圈、v→0 恰好缩到 12 点——白楔
            // 从同一点顺时针接续（用户实测的顺时针衔接观感）。
            (1.0 - g, g, hud::DIAL_INTRO_COLOUR)
        } else if v > 0.0 {
            (0.0, v, hud::DIAL_PLAY_COLOUR)
        } else {
            (0.0, 0.0, hud::DIAL_PLAY_COLOUR) // v==0 不画（span 0）
        };

        // 饼楔（r=10 ×屏高/480——楔的缩放链与环不同）：start/span 由上映射。
        if pie_span > 0.0 {
            let r_pie = hud::DIAL_PIE_RADIUS_OSU * scale;
            out.push(disc_sprite(dial_cx, dial_cy, r_pie, 0.0, pie_start, pie_span, colour));
        }
        // 描边环（circularmetre 贴图程序化近似：中径 15.25、厚 2.2
        // osupixel ×uiScale），压在楔上。
        let r_ring = (hud::DIAL_RING_MID_OSU + hud::DIAL_RING_WIDTH_OSU * 0.5) * font_px;
        let r_in = (hud::DIAL_RING_MID_OSU - hud::DIAL_RING_WIDTH_OSU * 0.5) * font_px;
        out.push(disc_sprite(dial_cx, dial_cy, r_ring, r_in / r_ring, 0.0, 1.0, [1.0; 4]));
        // 中心圆点（⌀2.75 osupixel ×uiScale，不透明白）。
        let r_dot = hud::DIAL_DOT_DIAMETER_OSU * 0.5 * font_px;
        out.push(disc_sprite(dial_cx, dial_cy, r_dot, 0.0, 0.0, 1.0, [1.0; 4]));
    }

    // ---- combo：舞台水平中心、Y=ComboPosition（中心锚）、纯数字无补零。
    //      动画（§16，lazer LegacyManiaComboCounter 逐字）：+1 瞬跳 + 纵向
    //      弹跳 scaleY 1.4→1/300ms Out + 首现 FadeIn120；断连 = ColourBreak
    //      红 additive 重影 1→4×/200ms 淡出 + 主数字压暗 0.5/300ms +
    //      20ms/单位线性滚降 + 归零 FadeOut100；LN 按住 ColourHold 变色。----
    let draw_combo_digits = |out: &mut Vec<Sprite>,
                             value: i32,
                             alpha: f32,
                             scale_y: f32,
                             scale_uniform: f32,
                             tint: [f32; 4],
                             blend: SpriteBlend| {
        if alpha <= 0.0 || value <= 0 {
            return;
        }
        let text = value.to_string();
        let glyphs: Vec<_> = text
            .chars()
            .filter_map(|ch| {
                // ComboPrefix 族（缺省 "score"，皮肤可改——阶段 2 已解析）。
                let d = ch.to_digit(10)? as usize;
                skin.meta_anim(&ElementKind::ComboDigit { digit: d }, 0.0)
                    .filter(|m| m.decoded && m.paints_any)
            })
            .collect();
        let n = glyphs.len();
        if n == 0 {
            return;
        }
        let advance = layout.combo_overlap as f32 * font_px * scale_uniform;
        let total_w: f32 = glyphs
            .iter()
            .map(|m| tex_w_1x(m) * font_px * scale_uniform)
            .sum::<f32>()
            - advance * n.saturating_sub(1) as f32;
        let cy = combo_y(layout, scale);
        let mut cx = stage_cx - total_w / 2.0;
        for m in &glyphs {
            let w = tex_w_1x(m) * font_px * scale_uniform;
            let h = tex_h_1x(m) * font_px * scale_uniform * scale_y;
            out.push(Sprite {
                tex: m.slot,
                tint,
                dst: [cx, cy - h / 2.0, w, h],
                uv: UV_FULL,
                angle: 0.0,
                mode: blend,
            });
            cx += w - advance;
        }
    };

    let hold = layout.colour_hold;
    let hold_tint = [hold[0] as f32 / 255.0, hold[1] as f32 / 255.0, hold[2] as f32 / 255.0, 1.0];
    let hold_tint = if any_held { hold_tint } else { [1.0, 1.0, 1.0, 1.0] };
    match hub.display.as_ref() {
        Some(d) => {
            // 主数字：弹跳只缩 Y（ScaleTo(Vector2(1, 1.4))），中心锚不变。
            let sy = match d.pop_elapsed {
                Some(e) if e < 300.0 => {
                    1.0 + 0.4 * (1.0 - crate::hub::ease_out_quad((e / 300.0) as f64)) as f32
                }
                _ => 1.0,
            };
            let a = d.combo_alpha;
            draw_combo_digits(
                out,
                d.combo,
                a,
                sy,
                1.0,
                [hold_tint[0] * a, hold_tint[1] * a, hold_tint[2] * a, a],
                SpriteBlend::Normal,
            );
            // 断连重影：ColourBreak 红、additive、均匀放大 1→4×、α 0.8→0。
            if let Some((e, from)) = d.brk_ghost {
                let t01 = (e / 200.0).clamp(0.0, 1.0);
                let s = 1.0 + 3.0 * t01;
                let ga = 0.8 * (1.0 - t01);
                let cb = layout.colour_break;
                draw_combo_digits(
                    out,
                    from,
                    ga,
                    1.0,
                    s,
                    [
                        cb[0] as f32 / 255.0 * ga,
                        cb[1] as f32 / 255.0 * ga,
                        cb[2] as f32 / 255.0 * ga,
                        ga,
                    ],
                    SpriteBlend::Additive,
                );
            }
        }
        None => {
            draw_combo_digits(
                out,
                hub.combo,
                if hub.combo > 0 { 1.0 } else { 0.0 },
                1.0,
                1.0,
                hold_tint,
                SpriteBlend::Normal,
            );
        }
    }

    // ---- 判定显示：舞台中心 × ScorePosition，220ms 生命周期，全局覆盖式
    //      （最新判定直接顶掉旧的）；命中缩放 0.8→1→0.85→0.7→0.4、
    //      miss 1.2→1（lazer 注释 "match stable"；旋转 ±5.73° 随机量
    //      离线不可复现，v1 置 0 并备案）。----
    if let Some((jidx, elapsed)) = hub.judgement {
        if (0.0..hud::JUDGEMENT_LIFETIME_MS).contains(&elapsed) {
            let kind = hit_kind(jidx);
            if let Some(m) = skin.meta_anim(&kind, elapsed) {
                if m.decoded && m.paints_any && m.w > 0 {
                    let base_w = tex_w_1x(m) / 1.6 * scale;
                    let alpha = if elapsed < 20.0 {
                        elapsed / 20.0
                    } else if elapsed < 180.0 {
                        1.0
                    } else {
                        (hud::JUDGEMENT_LIFETIME_MS - elapsed) / 40.0
                    }
                    .clamp(0.0, 1.0);
                    let sc = if jidx == 5 {
                        1.2 - 0.2 * (elapsed / 100.0).min(1.0)
                    } else if elapsed < 40.0 {
                        0.8 + 0.2 * (elapsed / 40.0)
                    } else if elapsed < 80.0 {
                        // 40ms 处瞬跳 0.85（lazer 重叠变换 "match stable"）。
                        0.85 - 0.15 * ((elapsed - 40.0) / 40.0)
                    } else {
                        0.7
                    };
                    let w = base_w * sc;
                    let h = w * m.aspect;
                    let cy = layout.score_position as f32 * scale;
                    out.push(Sprite {
                        tex: m.slot,
                        tint: [alpha, alpha, alpha, alpha],
                        dst: [stage_cx - w / 2.0, cy - h / 2.0, w, h],
                        uv: UV_FULL,
                        angle: 0.0,
                        mode: SpriteBlend::Normal,
                    });
                }
            }
        }
    }

    // ---- 血条（stable 绘制链逐行重建 2026-10-08，第二轮证伪重查）：
    //      **严格各向等比**——两轴 = 1x 像素 × 0.7 × (canvas_h/768)。
    //      stageScale 恒为 1（stage 高恒为构造默认 480，构造链证明），
    //      不参与；位置用另一套全局系数 ×(canvas_h/480)。历史错点：
    //      "厚×1.6"（皮肤层换算张冠李戴）与"标定 1.25"（h/384 与 h/480
    //      两套系数混淆）均不在血条路径；用户截图测得的厚:长比 0.135
    //      vs 绘制等比 0.107 之差 = 黑框辉光被亮度阈值计入（加法项），
    //      非几何缩放。----
    //      变换（TopLeft origin、旋转 −π/2 绕 origin）：纹理 (x,y) →
    //      屏幕 (锚x + u·y, 锚y − u·x)，u = 0.7×k768；锚 = Position ×
    //      k480（+宽屏 letterbox——用户实机宽屏模式下不出现，不加）。
    //      bg 锚 = (stage右+1, stage底)（osupixel，×k480）；填充锚 =
    //      (stage右+6.6|8, stage顶+474.8|478)——**新式/经典双布局**：
    //      皮肤有自定义 scorebar-colour（meta decoded）走新式 6.6/474.8，
    //      否则经典 8/478（星見雅实证走新式）。填充长度裁剪 ×hp（hp
    //      0-200 制、保留旋转后底部）→ dst 高 = len×hp、UV v 取下半。
    //      colour 的 drawHeight=120 源矩形钳的轴向两轮考据解读冲突
    //      （星見雅 364 长实机未被裁），本实现不钳（挂账复核）。变色
    //      hp<0.2 黑→红 / <0.5 黑→白 / 其余白。marker/ki mania 不画。
    //      缺素材画空。bg 与 colour 相互独立（1×1 占位 bg 藏底图留填充，
    //      FTR.LK 实证）。----
    let bar_bottom = p.canvas_h as f32;
    let k768 = p.canvas_h as f32 / 768.0;
    let bg = skin
        .meta_anim(&ElementKind::ScorebarBg, p.now_ms)
        .filter(|m| m.decoded && m.paints_any && m.w > 0);
    let col = skin
        .meta_anim(&ElementKind::ScorebarColour, p.now_ms)
        .filter(|m| m.decoded && m.paints_any && m.w > 0);
    // 新式/经典布局分支：皮肤有自定义 colour 图 = 新式（星見雅实证）。
    let (col_off_x, col_anchor_y) = if col.as_ref().is_some_and(|m| m.decoded) {
        (6.6, 474.8)
    } else {
        (8.0, 478.0)
    };
    if bg.as_ref().or(col.as_ref()).is_some() {
        // 装载期已预旋转：纹理 h = 美术宽（条长）、纹理 w = 美术高（厚度）。
        if let Some(bg) = bg.as_ref() {
            let len = tex_h_1x(bg) * hud::HP_BAR_SCALE * k768;
            let thick = tex_w_1x(bg) * hud::HP_BAR_SCALE * k768;
            // CCW 90°：TL=(1,0) TR=(1,1) BL=(0,0) BR=(0,1)。底贴画布底
            // （锚 y = stage顶+stage高 = 480×k480 = 画布底）。
            out.push(Sprite {
                tex: bg.slot,
                tint: [1.0, 1.0, 1.0, 1.0],
                dst: [stage_right + 1.0 * scale, bar_bottom - len, thick, len],
                uv: UV_FULL,
                angle: 0.0,
                mode: SpriteBlend::Normal,
            });
        }
        if let Some(col) = col.as_ref() {
            let thick = tex_w_1x(col) * hud::HP_BAR_SCALE * k768;
            let len = tex_h_1x(col) * hud::HP_BAR_SCALE * k768;
            let fill_frac = hub.hp.clamp(0.0, 1.0) as f32;
            let fill_len = len * fill_frac;
            // 填充锚 y = stage顶 + 474.8|478 osupixel（×k480）；hp 增大
            // 向上生长（裁剪保留旋转后底部）。
            let col_bottom = col_anchor_y * scale;
            let tint = if hub.hp < 0.2 {
                let t = (hub.hp / 0.2) as f32;
                [1.0 - t, 0.0, 0.0, 1.0] // black→red（无绿通道）
            } else if hub.hp < 0.5 {
                let t = ((hub.hp - 0.2) / 0.3) as f32;
                [t, t, t, 1.0] // 0.2 黑 → 0.5 白（连续）
            } else {
                [1.0, 1.0, 1.0, 1.0]
            };
            out.push(Sprite {
                tex: col.slot,
                tint,
                dst: [stage_right + col_off_x * scale, col_bottom - fill_len, thick, fill_len],
                // 装载期已预旋转（art 左边缘=新底边）→ 填充裁剪 =
                // v 取下半 [1−hp, 1]（轴对齐，两角模型可表达）。
                uv: [0.0, 1.0 - fill_frac, 1.0, 1.0],
                angle: 0.0,
                mode: SpriteBlend::Normal,
            });
        }
    }

    // ---- mod 图标行（右上，看回放的布局：全程常驻）----
    super::mod_icons::draw_row(
        out,
        skin,
        &hub.mod_icons,
        super::mod_icons::HUD_ROW,
        p.canvas_w as f32,
        p.canvas_h as f32,
        hub.gameplay_elapsed_ms,
        1.0,
    );
}

fn tex_w_1x(m: &super::GpuTextureMeta) -> f32 {
    m.w as f32 / if m.is2x { 2.0 } else { 1.0 }
}

fn tex_h_1x(m: &super::GpuTextureMeta) -> f32 {
    m.h as f32 / if m.is2x { 2.0 } else { 1.0 }
}

fn combo_y(layout: &ManiaLayout, unit_px: f32) -> f32 {
    // combo Y 是台面量（ComboPosition，480 空间）；字号才是屏幕空间。
    layout.combo_position as f32 * unit_px
}

#[cfg(test)]
mod progress_bar_tests {
    use super::*;

    const U: f32 = 2.25; // 1080p: 1 osu unit = 2.25 px
    const W_PX: f32 = 1920.0;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn rect_near(r: [f32; 4], e: [f32; 4]) -> bool {
        r.iter().zip(e).all(|(a, b)| near(*a, b))
    }

    #[test]
    fn top_right_sits_under_the_score_row() {
        let w_u = W_PX / U;
        let [track, fill] = progress_bar_quads(ProgressBar::TopRight, W_PX, U, 30.0, 0.5);
        assert!(rect_near(track.1, [(w_u - 178.0) * U, 28.0 * U, 170.0 * U, 3.0 * U]));
        assert!(rect_near(fill.1, [(w_u - 178.0) * U, 28.0 * U, 85.0 * U, 3.0 * U]));
        // No score sprites: row height 0 -> y = -2u.
        let [track, _] = progress_bar_quads(ProgressBar::TopRight, W_PX, U, 0.0, 0.5);
        assert!(near(track.1[1], -2.0 * U));
    }

    #[test]
    fn bottom_right_and_bottom_geometry() {
        let w_u = W_PX / U;
        let [track, fill] = progress_bar_quads(ProgressBar::BottomRight, W_PX, U, 30.0, 1.0);
        assert!(rect_near(track.1, [(w_u - 118.0) * U, 460.0 * U, 118.0 * U, 3.0 * U]));
        assert!(rect_near(fill.1, track.1));
        assert!(near(track.1[0] + track.1[2], W_PX), "right end touches the screen edge");
        let [track, fill] = progress_bar_quads(ProgressBar::Bottom, W_PX, U, 30.0, 0.25);
        assert!(rect_near(track.1, [0.0, 477.0 * U, W_PX, 3.0 * U]));
        assert!(rect_near(fill.1, [0.0, 477.0 * U, W_PX * 0.25, 3.0 * U]));
    }

    #[test]
    fn fill_is_clamped_and_empty_during_lead_in() {
        for style in [ProgressBar::TopRight, ProgressBar::BottomRight, ProgressBar::Bottom] {
            assert!(near(progress_bar_quads(style, W_PX, U, 30.0, -0.7)[1].1[2], 0.0));
            assert!(near(progress_bar_quads(style, W_PX, U, 30.0, -2.0)[1].1[2], 0.0));
            let [track, fill] = progress_bar_quads(style, W_PX, U, 30.0, 1.5);
            assert!(near(fill.1[2], track.1[2]));
        }
    }

    #[test]
    fn colours_are_premultiplied_additive_inputs() {
        let [track, fill] = progress_bar_quads(ProgressBar::Bottom, W_PX, U, 30.0, 0.5);
        let (a1, a2) = (20.0 / 255.0, 128.0 / 255.0);
        assert!(rect_near(track.0, [a1, a1, a1, a1]));
        assert!(rect_near(fill.0, [a2, a2, a2 * 128.0 / 255.0, a2]));
    }

    #[test]
    fn progress_shared_by_pie_and_bars() {
        // Lead-in starts at -1 and reaches 0 at the first hit; then 0..1.
        assert!(near(song_progress(-3000.0, 1000.0, 5000.0), -1.0));
        assert!(near(song_progress(1000.0, 1000.0, 5000.0), 0.0));
        assert!(near(song_progress(3000.0, 1000.0, 5000.0), 0.5));
        assert!(near(song_progress(9000.0, 1000.0, 5000.0), 1.0));
    }
}
