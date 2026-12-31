//! Draw-list generation for the GPU pipeline (decision D11).
//!
//! Stable stage and note walks are shared with the software painter.
//! This backend translates them to texture slots, blend modes and UVs.
//!
//! The builder also takes a render `tier` — the black-canvas bisection
//! harness cycled by the JS G key (see [`super::GPU_TIER_FULL`]): tier 0
//! draws ONLY the static layer (surface/present/texture-chain probe),
//! tier 1 adds one guaranteed-white sprite per receptor at fixed geometry
//! (sprite geometry/instancing/blend), tier 2 adds the tap + receptor
//! skin textures (upload/bind; the LN path stays out), tier 3 is the full
//! list — the shipping behaviour. Tiers only FILTER pushes; every pushed
//! sprite is byte-identical to its tier-3 form.

use std::collections::HashSet;

use super::{
    GpuSkin, GpuTextureMeta, SLOT_STATIC, SLOT_WHITE, GPU_TIER_FULL, GPU_TIER_STATIC,
    GPU_TIER_WHITE_RECEP,
};
use crate::judge::NoteData;
use crate::render::notes::{self, Body, Cap, Clip, Part};
use crate::render::{FrameParams, PLAYFIELD_H, StageGeometry};
use crate::skin::{ElementKind, ManiaLayout};

/// Blend mode of one sprite. Blending is fixed-function (per-pipeline), so
/// this rides the Sprite for the SUBMIT side to group pipelines by — it is
/// deliberately NOT part of the instance vertex data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpriteBlend {
    /// Premultiplied src-over — the default for every existing sprite kind.
    Normal,
    /// `lightingN` / `lightingL`: glows sum with the frame.
    Additive,
    /// `mania-stage-light`: multiplies the column beneath it.
    Multiplicative,
}

/// One sprite: a source rect of a texture drawn to a destination rect.
#[derive(Debug, Clone, PartialEq)]
pub struct Sprite {
    /// Texture slot ([`SLOT_WHITE`] / [`SLOT_STATIC`] / a skin slot).
    pub tex: u32,
    /// Premultiplied tint (r, g, b, a in 0..=1): white for real textures,
    /// the premultiplied fallback colour for solid blocks (the 1×1 white
    /// texture × tint = the colour block, already premultiplied).
    pub tint: [f32; 4],
    /// Canvas-space destination: x, y, w, h in px.
    pub dst: [f32; 4],
    /// Normalized source uv: u0, v0, u1, v1. A vertically flipped sprite
    /// (LN tail cap) is encoded by swapping v0/v1 — same footprint, X
    /// preserved, exactly like `draw_note_cap_vflip`'s negative-Y scale.
    pub uv: [f32; 4],
    /// Clockwise rotation around the sprite centre (radians).
    pub angle: f32,
    /// Fixed-function blend pipeline this sprite draws with.
    pub mode: SpriteBlend,
}

/// Straight RGBA8 → premultiplied float tint.
fn premul(c: [u8; 4]) -> [f32; 4] {
    let a = c[3] as f32 / 255.0;
    [
        c[0] as f32 / 255.0 * a,
        c[1] as f32 / 255.0 * a,
        c[2] as f32 / 255.0 * a,
        a,
    ]
}

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const UV_FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const UV_VFLIP: [f32; 4] = [0.0, 1.0, 1.0, 0.0];

/// Fallback colours copied from `render` (tap/head cap pink, body purple;
/// the receptor greys live in the receptor walk below).
const FALLBACK_CAP: [u8; 4] = [220, 90, 160, 255];
const FALLBACK_BODY: [u8; 4] = [120, 60, 200, 255];

fn solid(x: f32, y: f32, w: f32, h: f32, rgba: [u8; 4]) -> Sprite {
    Sprite { tex: SLOT_WHITE, tint: premul(rgba), dst: [x, y, w, h], uv: UV_FULL, angle: 0.0, mode: SpriteBlend::Normal }
}

/// An anti-aliased disc, ring or sector centred at `cx, cy` with outer
/// radius `r` px (`inner` = inner radius / `r`; `start` and `span` in turns
/// clockwise from 12 o'clock, `span >= 1` = whole). The quad is padded by
/// one pixel so the outer edge's fade stays inside it.
pub fn disc_sprite(cx: f32, cy: f32, r: f32, inner: f32, start: f32, span: f32, tint: [f32; 4]) -> Sprite {
    let half = r + 1.0;
    Sprite {
        tex: SLOT_WHITE,
        tint,
        dst: [cx - half, cy - half, 2.0 * half, 2.0 * half],
        uv: [start - start.floor(), span.min(1.0), inner, super::DISC_MARK],
        angle: 0.0,
        mode: SpriteBlend::Normal,
    }
}

fn textured(tex: u32, x: f32, y: f32, w: f32, h: f32, uv: [f32; 4]) -> Sprite {
    Sprite { tex, tint: WHITE, dst: [x, y, w, h], uv, angle: 0.0, mode: SpriteBlend::Normal }
}

fn push_warning_arrows(
    out: &mut Vec<Sprite>, skin: &GpuSkin, notes: &NoteData, p: &FrameParams,
    centre_x: f32, scale: f32, widths: &[f32],
) {
    let Some(arrows) = &notes.warning_arrows else { return };
    let now = f64::from(p.now_ms);
    if now < arrows.start_ms.trunc() {
        return;
    }
    let Some(texture) = skin.meta(&ElementKind::WarningArrow).filter(|m| m.paints_any) else { return };
    let layout = &skin.layout;
    // Legacy skins keep the native sprite size. Newer skins shrink it on
    // narrow stages by the mean key width, capped at the native size.
    let size = if layout.skin_version >= 2.4 {
        (widths.iter().sum::<f32>() / (30.0 * widths.len() as f32)).min(1.0)
    } else {
        1.0
    };
    let density = if texture.is2x { 2.0 } else { 1.0 };
    let unit = size / (1.6 * density);
    let (w, h) = (texture.w as f32 * unit, texture.h as f32 * unit);
    let hit = layout.hit_position;
    let speed = f64::from(p.scroll_px_per_ms);
    for &line in &arrows.line_times {
        let limit = if now < line { hit + h } else { PLAYFIELD_H - hit };
        let distance = if speed > 0.0 {
            let Some(distance) = notes.scroll.warning_distance(line, now, f64::from(limit) / speed) else {
                continue;
            };
            distance * speed
        } else {
            0.0
        };
        let anchor_y = hit + distance as f32;
        let (top, uv) = if layout.upside_down {
            (PLAYFIELD_H - anchor_y - h, UV_VFLIP)
        } else {
            (anchor_y, UV_FULL)
        };
        if top < PLAYFIELD_H && top + h > 0.0 {
            out.push(textured(texture.slot, centre_x - w * scale / 2.0, top * scale, w * scale, h * scale, uv));
        }
    }
}

/// Build one frame's sprite list. Painter's order (== tiny-skia's
/// compositing order): static stage layer first, then the note walk in
/// row/column order, then receptors — below the notes for skins with
/// `KeysUnderNotes: 1` (notes cover them while passing), on top for the
/// default 0. `tier` filters the list for the black-canvas bisection
/// (0 static-only … 3 full); the static layer is unconditional at every
/// tier. Returns how many note sprites (caps/bodies) overlap the canvas —
/// the session's "a note is on screen" probe for the export/preview window.
#[allow(clippy::too_many_arguments)]
pub fn build_frame_draw_list(
    out: &mut Vec<Sprite>,
    skin: &GpuSkin,
    notes: &NoteData,
    hidden: &HashSet<(usize, usize)>,
    held: &HashSet<(usize, usize)>,
    reheld: &HashSet<(usize, usize)>,
    dropped: &HashSet<(usize, usize)>,
    missed: &HashSet<(usize, usize)>,
    p: &FrameParams,
    tier: u32,
) -> usize {
    out.clear();
    let layout: &ManiaLayout = &skin.layout;

    let geometry = StageGeometry::new(layout, p, p.canvas_w, p.canvas_h);
    let col_x_px = geometry.column_positions();
    let scale = geometry.scale;
    let widths = &geometry.widths;

    // --- static stage layer ---------------------------------------------
    // draw() memcpys/blits the cached opaque layer first; the GPU draws it
    // as sprite 0 (slot SLOT_STATIC, full-screen quad). The upload happens
    // in the pipeline (see pipeline.rs); framePrepareGpu guarantees the
    // layer is built before it is read.
    out.push(textured(
        SLOT_STATIC,
        0.0,
        0.0,
        p.canvas_w as f32,
        p.canvas_h as f32,
        UV_FULL,
    ));

    // Tier 0 stops here: the full-screen static sprite alone probes the
    // surface/present/texture-sampling chain (it is a real uploaded
    // texture, not a clear colour).
    if tier <= GPU_TIER_STATIC {
        return 0;
    }

    // Tier 1: one OPAQUE WHITE sprite per receptor at its fixed geometry
    // (column-width square, bottom on the playfield bottom) — no skin
    // lookup at all. If these show, geometry/instancing/blend work and
    // everything above stays a texture problem.
    if tier == GPU_TIER_WHITE_RECEP {
        let bottom_screen = PLAYFIELD_H * scale;
        for (k, x) in col_x_px.iter().enumerate() {
            let w = widths[k] as f32 * scale;
            out.push(Sprite {
                tex: SLOT_WHITE,
                tint: WHITE,
                dst: [*x, bottom_screen - w, w, w],
                uv: UV_FULL,
                angle: 0.0,
                mode: SpriteBlend::Normal,
            });
        }
        return 0;
    }

    use crate::render::stage::{self, Op};
    let mut notes_on_canvas = 0;
    stage::walk(
        layout, &geometry, &col_x_px, p, notes, held, reheld, tier == GPU_TIER_FULL,
        |kind, time| {
            let m = skin.meta_anim(kind, time)?;
            Some(stage::Image {
                texture: m, width: m.w, height: m.h, is2x: m.is2x, paints: m.paints_any, fallback: m.fallback,
            })
        },
        |op| match op {
            Op::Block(rgba, [x, y, w, h]) => out.push(solid(x, y, w, h, rgba)),
            Op::Texture(t, [x, y, w, h], flipped) => {
                out.push(textured(t.slot, x, y, w, h, if flipped { UV_VFLIP } else { UV_FULL }));
            }
            Op::Warnings => {
                let centre = geometry.pixel_x(geometry.total_w / 2.0);
                push_warning_arrows(out, skin, notes, p, centre, scale, widths);
            }
            Op::Notes => {
                notes_on_canvas = push_notes(out, skin, tier, &geometry, &col_x_px, p, notes,
                    hidden, held, reheld, dropped, missed);
            }
            Op::Cover(mask) => out.push(mask.sprite()),
            Op::ColumnLight(t, dst, alpha) | Op::Glow(t, dst, alpha) => {
                let mode = if matches!(op, Op::Glow(..)) { SpriteBlend::Additive } else { SpriteBlend::Multiplicative };
                let flipped = mode == SpriteBlend::Multiplicative && layout.upside_down;
                let uv = if flipped { UV_VFLIP } else { UV_FULL };
                out.push(Sprite { tex: t.slot, dst, tint: [alpha; 4], uv, angle: 0.0, mode });
            }
            Op::Hud(mask) => {
                if let Some(hub) = &p.hub {
                    super::hub_draw::draw_hub(out, skin, layout, &col_x_px, widths, scale, p, hub,
                        !held.is_empty(), mask.map(|m| m.sprite()));
                } else if let Some(mask) = mask {
                    out.push(mask.sprite());
                }
            }
        },
    );
    notes_on_canvas
}

#[allow(clippy::too_many_arguments)]
fn push_notes(
    out: &mut Vec<Sprite>,
    skin: &GpuSkin,
    tier: u32,
    geometry: &StageGeometry,
    col_x_px: &[f32],
    p: &FrameParams,
    notes: &NoteData,
    hidden: &HashSet<(usize, usize)>,
    held: &HashSet<(usize, usize)>,
    reheld: &HashSet<(usize, usize)>,
    dropped: &HashSet<(usize, usize)>,
    missed: &HashSet<(usize, usize)>,
) -> usize {
    let notes_from = out.len();
    notes::walk(
        &skin.layout, geometry, col_x_px, p, notes, hidden, held, reheld, dropped, missed,
        tier >= GPU_TIER_FULL,
        |kind, time| skin.meta_anim(kind, time),
        |m| m.decoded.then_some((m.aspect, m.opaque_ratio)),
        |part| match part {
            Part::Cap { image, cap, clip, flipped, gray } => {
                push_cap(out, image, cap, clip, flipped, gray);
            }
            Part::Body { image, body, gray } => push_body(out, image, body, gray),
        },
    );
    let canvas_h = p.canvas_h as f32;
    out[notes_from..]
        .iter()
        .filter(|s| s.dst[1] < canvas_h && s.dst[1] + s.dst[3] > 0.0)
        .count()
}

/// A pinned tail can be clipped at either end without rescaling its image.
fn push_cap(
    out: &mut Vec<Sprite>,
    tex: Option<&GpuTextureMeta>,
    cap: Cap,
    clip: Clip,
    vflip: bool,
    gray: bool,
) {
    let Cap { x, bottom: bottom_y, width: w, height_width } = cap;
    let h = tex.map_or(height_width, |m| m.cap_height(height_width));
    let (top, visible_h) = match clip {
        Clip::Full => (bottom_y - h, h),
        Clip::Above(limit) => (bottom_y - h, limit - (bottom_y - h)),
        Clip::Below(limit) => (limit, bottom_y - limit),
    };
    if !h.is_finite() || !top.is_finite() || visible_h <= 0.0 || tex.is_some_and(|m| !m.paints_any) {
        return;
    }
    // miss 灰化：DarkGray 乘（lazer FadeColour(Colour4.DarkGray)，
    // "matches stable" PR#37008；tint 即逐实例颜色乘）。
    let k = if gray { 169.0 / 255.0 } else { 1.0 };
    let Some(m) = tex.filter(|m| m.decoded) else {
        let c = tex.map_or(FALLBACK_CAP, |m| m.fallback);
        out.push(solid(
            x,
            top,
            w,
            visible_h,
            [
                (c[0] as f32 * k) as u8,
                (c[1] as f32 * k) as u8,
                (c[2] as f32 * k) as u8,
                c[3],
            ],
        ));
        return;
    };
    let mut uv = if vflip { UV_VFLIP } else { UV_FULL };
    if visible_h < h {
        // Preserve the scale and phase even for a vertically mirrored tail.
        if matches!(clip, Clip::Below(_)) {
            uv[1] = uv[3] + (uv[1] - uv[3]) * (visible_h / h);
        } else {
            uv[3] = uv[1] + (uv[3] - uv[1]) * (visible_h / h);
        }
    }
    let mut sp = textured(m.slot, x, top, w, visible_h, uv);
    sp.tint = [k, k, k, 1.0];
    out.push(sp);
}

/// Clip each tile in destination space and crop the corresponding UV
/// interval, preserving both the original texture scale and its phase.
fn push_body(out: &mut Vec<Sprite>, tex: Option<&GpuTextureMeta>, body: Body, gray: bool) {
    let Body { x, width: w, top: clip_top, bottom: clip_bottom, .. } = body;
    if clip_bottom <= clip_top || w <= 0.0 {
        return;
    }
    let k = if gray { 169.0 / 255.0 } else { 1.0 };
    let Some(m) = tex.filter(|m| m.decoded) else {
        let c = FALLBACK_BODY;
        out.push(solid(
            x,
            clip_top,
            w,
            clip_bottom - clip_top,
            [
                (c[0] as f32 * k) as u8,
                (c[1] as f32 * k) as u8,
                (c[2] as f32 * k) as u8,
                c[3],
            ],
        ));
        return;
    };
    if m.opaque_ratio <= 0.0 {
        return;
    }
    // One tile is `w` wide and w·img_h/img_w tall (the texture's own aspect).
    let tile_h = w * m.aspect;
    if tile_h <= 0.0 {
        return;
    }
    body.tiles(tile_h, |y, h| {
        if body.style == 0 {
            let uv = if body.flipped { UV_VFLIP } else { UV_FULL };
            let mut sp = textured(m.slot, x, clip_top, w, h, uv);
            sp.tint = [k, k, k, 1.0];
            out.push(sp);
        } else {
            push_tile(out, m, body, h, y, gray);
        }
    });
}

/// One body tile: dst clamped to the body window, src uv mapped
/// proportionally (the GPU equivalent of rastering into `draw_hold_body`'s
/// clipped scratch pixmap).
fn push_tile(
    out: &mut Vec<Sprite>,
    m: &GpuTextureMeta,
    body: Body,
    tile_h: f32,
    y_rel: f32,
    gray: bool,
) {
    let Body { x, width: w, top: clip_top, bottom: clip_bottom, .. } = body;
    let tile_top = clip_top + y_rel;
    let vis_top = tile_top.max(clip_top);
    let vis_bottom = (tile_top + tile_h).min(clip_bottom);
    if vis_bottom <= vis_top {
        return;
    }
    let v = |y| {
        let value = (y - tile_top) / tile_h;
        if body.flipped { 1.0 - value } else { value }
    };
    let v0 = v(vis_top);
    let v1 = v(vis_bottom);
    let kk = if gray { 169.0 / 255.0 } else { 1.0 };
    let mut sp = textured(m.slot, x, vis_top, w, vis_bottom - vis_top, [0.0, v0, 1.0, v1]);
    sp.tint = [kk, kk, kk, 1.0];
    out.push(sp);
}
