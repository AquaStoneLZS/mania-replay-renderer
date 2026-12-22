//! mod 图标行：游玩画面右上与结算页（stable 实机行为）。
//!
//! stable 按 mod 枚举的位值升序逐项画 `selection-mod-<枚举名小写>`：右锚
//! （x 从屏幕右缘量）、中心锚点；第 i 个图标在入场后 `500·i` ms 起用
//! 400 ms QuadOut 从 scale 2 / α 0 过渡到 scale 1 / α 1。NC 时不单列 DT、
//! PF 时不单列 SD；组合枚举值（ScoreIncreaseMods / KeyMod / FreeModAllowed）
//! 与回放位相交时同样占一个位置（无贴图，画面上是空位）。
//! - 游玩（看回放的布局）：x = 30 + 50·i、y = 94（480 空间），全程常驻；
//! - 结算：x = 40 + 20·i、y = 260（480 空间）。
//!
//! 皮肤缺图时画缩写徽章（会话期按 1080p 栅格化进动态纹理表）。

use super::{GpuSkin, Sprite, SpriteBlend};
use crate::mods::{ReplayMods, STABLE_ENUM};
use crate::skin::ElementKind;

/// 图标行里的一个位置。
#[derive(Debug, Clone, PartialEq)]
pub enum ModIconSlot {
    /// 皮肤图标（载荷 = mod 位）。
    Skin(u32),
    /// 缩写徽章（动态纹理名）。
    Badge(String),
    /// 组合枚举值的空位。
    Empty,
}

/// 一行图标的锚点（480 空间，x 从右缘量）。
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub x0: f32,
    pub step: f32,
    pub y: f32,
}

pub const HUD_ROW: Row = Row { x0: 30.0, step: 50.0, y: 94.0 };
pub const RESULTS_ROW: Row = Row { x0: 40.0, step: 20.0, y: 260.0 };

/// 回放 mod → 图标行（`has_skin_icon` = 皮肤里有该 mod 的图标）。
pub fn slots(mods: ReplayMods, has_skin_icon: impl Fn(u32) -> bool) -> Vec<ModIconSlot> {
    STABLE_ENUM
        .iter()
        .filter(|&&(bit, _, _)| mods.has(bit) && !mods.shadowed(bit))
        .map(|&(bit, _, acronym)| match acronym {
            None => ModIconSlot::Empty,
            Some(_) if has_skin_icon(bit) => ModIconSlot::Skin(bit),
            Some(a) => ModIconSlot::Badge(badge_name(a)),
        })
        .collect()
}

fn badge_name(acronym: &str) -> String {
    format!("__mod_badge_{acronym}")
}

/// 把行里需要的缩写徽章栅格化进动态纹理表（1080p 尺寸，按 render scale
/// 放大栅格化）。
pub fn add_badges(gpu_skin: &mut GpuSkin, font: &crate::text::SceneFont, slots: &[ModIconSlot]) {
    const K: f32 = 1080.0 / 768.0;
    for slot in slots {
        let ModIconSlot::Badge(name) = slot else { continue };
        let acronym = name.trim_start_matches("__mod_badge_");
        let scale = gpu_skin.render_scale();
        let raster = |v: u32| crate::text::raster_size(v, scale);
        let Some((tw, th, rgba)) = font.rasterize_line(acronym, 22.0 * K, true, scale) else { continue };
        let (pad_x, pad_y) = ((10.0 * K).round() as u32, (6.0 * K).round() as u32);
        let (w, h) = (tw + 2 * pad_x, th + 2 * pad_y);
        let Some(mut pm) = tiny_skia::Pixmap::new(raster(w), raster(h)) else { continue };
        let radius = 6.0 * K * scale;
        if let Some(path) = rounded_rect(w as f32 * scale, h as f32 * scale, radius) {
            let mut paint = tiny_skia::Paint::default();
            paint.set_color_rgba8(24, 24, 28, 220);
            paint.anti_alias = true;
            pm.fill_path(&path, &paint, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
        }
        if let Some(text) = tiny_skia::IntSize::from_wh(raster(tw), raster(th))
            .and_then(|size| tiny_skia::Pixmap::from_vec(rgba, size))
        {
            pm.draw_pixmap(
                (pad_x as f32 * scale).round() as i32,
                (pad_y as f32 * scale).round() as i32,
                text.as_ref(),
                &tiny_skia::PixmapPaint::default(),
                tiny_skia::Transform::identity(),
                None,
            );
        }
        gpu_skin.add_dynamic_sized(name, pm, (w, h));
    }
}

fn rounded_rect(w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(r, 0.0);
    pb.line_to(w - r, 0.0);
    pb.quad_to(w, 0.0, w, r);
    pb.line_to(w, h - r);
    pb.quad_to(w, h, w - r, h);
    pb.line_to(r, h);
    pb.quad_to(0.0, h, 0.0, h - r);
    pb.line_to(0.0, r);
    pb.quad_to(0.0, 0.0, r, 0.0);
    pb.close();
    pb.finish()
}

/// easing #1 QuadOut。
fn quad_out(x: f32) -> f32 {
    -x * (x - 1.0) + 1.0
}

/// 画一行图标。`elapsed_ms` = 入场后经过的毫秒；`alpha` = 场景整体透明度。
#[allow(clippy::too_many_arguments)]
pub fn draw_row(
    out: &mut Vec<Sprite>,
    skin: &GpuSkin,
    slots: &[ModIconSlot],
    row: Row,
    canvas_w: f32,
    canvas_h: f32,
    elapsed_ms: f32,
    alpha: f32,
) {
    let k = canvas_h / 768.0; // x768 逻辑 → 屏幕像素
    for (i, slot) in slots.iter().enumerate() {
        let t = (elapsed_ms - 500.0 * i as f32) / 400.0;
        if t <= 0.0 {
            continue;
        }
        let p = quad_out(t.min(1.0));
        let scale = 2.0 - p;
        let (meta, w, h) = match slot {
            ModIconSlot::Skin(bit) => {
                let Some(m) = skin.meta(&ElementKind::ModIcon(*bit)) else { continue };
                let div = if m.is2x { 2.0 } else { 1.0 };
                (m, m.w as f32 / div * k, m.h as f32 / div * k)
            }
            ModIconSlot::Badge(name) => {
                let Some(m) = skin.meta_dynamic(name) else { continue };
                let px = canvas_h / 1080.0;
                (m, m.w as f32 * px, m.h as f32 * px)
            }
            ModIconSlot::Empty => continue,
        };
        if !meta.decoded {
            continue; // 分批货运未到：本帧不画（到货后自然出现）
        }
        let (w, h) = (w * scale, h * scale);
        let a = p * alpha;
        let cx = canvas_w - (row.x0 + row.step * i as f32) * 1.6 * k;
        let cy = row.y * 1.6 * k;
        out.push(Sprite {
            tex: meta.slot,
            tint: [a, a, a, a],
            dst: [cx - w / 2.0, cy - h / 2.0, w, h],
            uv: [0.0, 0.0, 1.0, 1.0],
            angle: 0.0,
            mode: SpriteBlend::Normal,
        });
    }
}
