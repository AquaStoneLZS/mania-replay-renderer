//! Skin-aware song-select controls. Coordinates are in 768-high units
//! (stable 实机录像反推), including the shared results back button.

use super::*;
use crate::gpu::GpuTextureMeta;

pub(super) fn extra(skin: &GpuSkin, kind: SelectExtra) -> Option<&GpuTextureMeta> {
    skin.meta(&ElementKind::SelectExtra(kind)).filter(|m| m.decoded && m.paints_any)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn label(
    out: &mut Vec<Sprite>, skin: &GpuSkin, key: &str, (x, y): (f32, f32),
    width: f32, k: f32, a: f32, colour: [f32; 3],
) {
    let Some(meta) = skin.meta_dynamic(key) else { return };
    let mut sp = textured(meta, x * k, y * k, (meta.w as f32).min(width * k), meta.h as f32, a);
    sp.tint = [colour[0] * a, colour[1] * a, colour[2] * a, a];
    out.push(sp);
}

pub(super) fn piano(
    out: &mut Vec<Sprite>, skin: &GpuSkin, rect: (f32, f32, f32, f32), k: f32, a: f32, colour: [f32; 3],
) {
    let Some(meta) = skin.meta_dynamic(art::PIANO) else { return };
    let mut sp = textured(meta, rect.0 * k, rect.1 * k, rect.2 * k, rect.3 * k, a);
    sp.tint = [colour[0] * a, colour[1] * a, colour[2] * a, a];
    out.push(sp);
}

// Standard tab backgrounds span a full button. Small highlights and
// tall cutouts are part of the skin's own pre-labelled menu artwork.
fn standard_tab(meta: &GpuTextureMeta) -> bool {
    tex_w(meta) >= c::CLIENT_TAB_STEP && tex_w(meta) >= 4.0 * tex_h(meta)
}

pub(super) fn draw_underlay(
    out: &mut Vec<Sprite>, skin: &GpuSkin, width: f32, k: f32, compact: bool, a: f32,
) {
    if let Some(forum) = extra(skin, SelectExtra::Forum) {
        out.push(textured(forum, 329.6 * k, 117.2 * k, tex_w(forum) * k, tex_h(forum) * k, a));
    }
    if let Some(meta) = skin.meta(&ElementKind::SelectionTab).filter(|m| m.decoded && !standard_tab(m)) {
        let (w, h) = (tex_w(meta), tex_h(meta));
        for centre in c::TAB_CENTRES_FROM_RIGHT.into_iter().skip(usize::from(compact)) {
            out.push(textured(meta, (width - centre - w / 2.0) * k, (c::TAB_CENTRE_Y - h / 2.0) * k, w * k, h * k, a));
        }
        return;
    }
    out.push(solid((width - 364.0) * k, 82.0 * k, 364.0 * k, 34.0 * k, [0.0, 0.0, 0.0, 0.2 * a]));
    push_text(out, skin, "__ss_search", (width - 288.0) / 1.6, 54.5, Origin::TopRight, k, a, [0.71, 1.0, 0.22]);
}

pub(super) fn draw_headers(
    out: &mut Vec<Sprite>, skin: &GpuSkin, width: f32, k: f32, compact: bool, a: f32,
) {
    let tab = skin.meta(&ElementKind::SelectionTab).filter(|m| m.decoded);
    if tab.is_some_and(|meta| !standard_tab(meta)) { return; }
    for (key, edge, rgb) in [
        ("__ss_group_title", c::DROP_GROUP.0, c::GROUP_COLOUR),
        ("__ss_sort_title", c::DROP_SORT.0, c::SORT_COLOUR),
    ] {
        if let Some(m) = skin.meta_dynamic(key) {
            let w = (m.w as f32 / k).min(64.0);
            label(out, skin, key, (width - edge - w - 3.0, 21.6), w, k, a, rgb.map(|v| v as f32 / 255.0));
        }
    }
    label(out, skin, "__ss_search_hint", (width - 290.0, 87.2), 281.0, k, a, [1.0; 3]);
    let Some(meta) = tab.filter(|m| m.paints_any) else { return };
    let (w, h) = (tex_w(meta), tex_h(meta));
    let indices = usize::from(compact)..c::TAB_TEXT.len();
    let left = |i| width - c::CLIENT_TAB_RIGHT_INSET - (c::TAB_TEXT.len() - i - 1) as f32 * c::CLIENT_TAB_STEP;
    for i in indices.clone() {
        let x = left(i);
        let mut sp = textured(meta, x * k, c::CLIENT_TAB_TOP * k, w * k, h * k, a);
        sp.tint = c::CLIENT_TAB_TINT.map(|v| v * a);
        out.push(sp);
    }
    for i in indices {
        push_text(out, skin, c::TAB_TEXT[i], (left(i) + 70.0) / 1.6, 41.8, Origin::Centre, k, a, [1.0; 3]);
    }
}

pub(super) fn draw_logo(
    out: &mut Vec<Sprite>, skin: &GpuSkin, width: f32, k: f32, t: f32, beat: Option<Pulse>, a: f32,
) {
    let Some(logo) = extra(skin, SelectExtra::Logo) else { return };
    let cx = width - 60.0;
    let cy = 722.0;
    let phase = beat.filter(|p| p.beat_ms > 0.0).map_or(t / 500.0, |p| p.phase + t / p.beat_ms);
    let pulse = (1.0 - phase.fract()).powi(3);
    for (radius, alpha) in [(119.0 + 9.0 * pulse, 0.25), (116.0 + 3.0 * pulse, 1.0)] {
        out.push(textured(logo, (cx - radius) * k, (cy - radius) * k, 2.0 * radius * k, 2.0 * radius * k, alpha * a));
    }
}

pub(super) fn level_bar(out: &mut Vec<Sprite>, skin: &GpuSkin, k: f32, fill: f32, a: f32) -> bool {
    let (Some(bg), Some(bar)) = (skin.meta(&ElementKind::SelectExtra(SelectExtra::LevelBackground)),
        skin.meta(&ElementKind::SelectExtra(SelectExtra::LevelBar))) else { return false };
    if !bg.decoded || !bar.decoded { return false; }
    let (x, y) = (749.6 * k, 754.8 * k);
    out.push(textured(bg, x, y, tex_w(bg) * k, tex_h(bg) * k, a));
    if fill > 0.0 {
        let mut sp = textured(bar, x, y, tex_w(bar) * k * fill, tex_h(bar) * k, a);
        sp.uv[2] = fill;
        sp.tint = [a, a, a * 0.38, a];
        out.push(sp);
    }
    true
}

pub(crate) fn draw_back(out: &mut Vec<Sprite>, skin: &GpuSkin, t: f32, k: f32, a: f32) {
    if let Some(mask) = extra(skin, SelectExtra::BackLayer) {
        for (right, colour) in [(93.0, [0.93, 0.21, 0.57]), (32.0, [0.88, 0.16, 0.53])] {
            let mut sp = textured(mask, (right - 150.0) * k, 710.0 * k, 150.0 * k, 54.0 * k, a);
            sp.tint = [colour[0] * a, colour[1] * a, colour[2] * a, a];
            out.push(sp);
        }
        push_art(out, skin, art::BACK_ICON, (4.0, 722.5, 20.0, 20.0), k, a);
        push_text(out, skin, "__ss_back", 37.0, 457.8, Origin::Centre, k, a, [1.0; 3]);
    } else if let Some(meta) = skin.meta_anim(&ElementKind::MenuBack, t).filter(|m| m.decoded) {
        let (w, h) = (tex_w(meta), tex_h(meta));
        out.push(textured(meta, 0.0, (c::BAR_BTN_BOTTOM - h) * k, w * k, h * k, a));
    }
}

// Deterministic approximation: one burst when a difficulty opens. A
// transparent star2 disables the effect, including after a seek.
pub(super) fn star_burst(
    out: &mut Vec<Sprite>, skin: &GpuSkin, k: f32, width: f32, t: f32, actions: &[crate::intro::Action], a: f32,
) {
    let Some(star) = extra(skin, SelectExtra::StarBurst) else { return };
    let last = actions.iter().rev().find(|action| action.time_ms <= t);
    if last.is_some_and(|action| !action.expanded) { return; }
    let elapsed = t - last.map_or(0.0, |action| action.time_ms);
    if elapsed >= 1100.0 { return; }
    for i in 0..20 {
        let phase = (elapsed - (i % 5) as f32 * 46.0) / 900.0;
        if !(0.0..1.0).contains(&phase) { continue; }
        let dx = (i as f32 / 19.0 - 0.5) * 850.0;
        let x = (width - 500.0 + dx * ease_out_quad(phase)) * k;
        let y = (c::FOCUS_Y + ((i * 13 % 11) as f32 - 5.0) * 5.0 * phase) * k;
        let size = (1.0 + phase) * k;
        let (w, h) = (tex_w(star) * size, tex_h(star) * size);
        let mut sp = textured(star, x - w / 2.0, y - h / 2.0, w, h, a * (1.0 - phase));
        sp.mode = SpriteBlend::Additive;
        sp.angle = dx * 0.003 * phase;
        out.push(sp);
    }
}
