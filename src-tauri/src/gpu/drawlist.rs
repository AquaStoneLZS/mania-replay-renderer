//! Draw-list generation for the GPU pipeline (PLAN D11 spike).
//!
//! The geometry here is a LINE-BY-LINE COPY of `render::StageRenderer::draw`
//! and its draw helpers (build provenance noted per block). The spike
//! deliberately duplicates this code — the CPU renderer must stay untouched
//! as the behavioural reference — with two mechanical translations:
//! - tiny-skia raster calls become [`Sprite`] pushes (a texture rect → a
//!   destination rect; the GPU side composites in the same order with
//!   premultiplied source-over, so painter's order = draw order);
//! - vertical flips become swapped v0/v1 in the sprite's uv rect.
//!
//! Judgement semantics (the four state sets, `settle_pending`, the
//! completed-hold vanish, the never-return head rules), the visible-row
//! window and every constant come from the same expressions. **If draw()
//! changes, this file must change with it** — that is the price of the
//! spike; the full migration (D11 step 3) collapses the duplication.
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
use crate::judge::{NoteCell, NoteData};
use crate::render::{FrameParams, PLAYFIELD_H, PLAYFIELD_W};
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

    // --- column x positions (px) ----------------------------------------
    // (draw()'s background-walk expressions; the static layer itself is a
    // CPU-rastered texture — the GPU blits it instead of re-filling.)
    let scale = p.canvas_h as f32 / PLAYFIELD_H;
    let origin_x = (p.canvas_w as f32 - PLAYFIELD_W * scale) / 2.0;
    let widths = layout.widths();
    let spacings = layout.spacings();
    let total_w: f32 = widths.iter().sum::<f32>()
        + spacings.iter().sum::<f32>();
    let stage_x = crate::render::stage_origin_x(
        p.stage_centered,
        p.stage_pan_x,
        p.canvas_w,
        p.canvas_h,
        total_w,
        layout.column_start as f32,
    );
    let mut col_x_px = Vec::with_capacity(layout.keys);
    {
        let mut x_units = stage_x;
        for (i, w) in widths.iter().enumerate() {
            col_x_px.push(origin_x + x_units * scale);
            x_units += *w as f32;
            if i < spacings.len() {
                x_units += spacings[i] as f32;
            }
        }
    }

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

    // --- stage light (column glow while the key is down) ------------------
    // Geometry per lazer LegacyColumnBackground (draw()-mirror): width =
    // the column, height = texture native (1x px / 1.6 units), BOTTOM on
    // LightPosition; press = instant bright, release = 250ms fade + squash
    // toward the bottom edge. Missing or transparent light art draws
    // NOTHING — a colour-block fallback would darken the whole column
    // under a multiplicative blend (stable falls back to the default
    // skin's glow art, which we don't ship).
    if tier == GPU_TIER_FULL {
        if let Some(m) = skin.meta_anim(&ElementKind::StageLight, p.now_ms) {
            if m.decoded && m.paints_any && m.h > 0 {
                let tex_h_1x = m.h as f32 / if m.is2x { 2.0 } else { 1.0 };
                let full_h = tex_h_1x / 1.6 * scale;
                let bottom = layout.light_position as f32 * scale;
                for (k, &x) in col_x_px.iter().enumerate() {
                    let (alpha, squash) = if (p.pressed >> k) & 1 == 1 {
                        (1.0, 1.0)
                    } else {
                        match p.light_fx.since_key_release_ms.get(k).copied() {
                            Some(t) if t < 250.0 => (1.0 - t / 250.0, 1.0 - t / 250.0),
                            _ => continue,
                        }
                    };
                    let h = full_h * squash;
                    if h >= 0.5 {
                        out.push(Sprite {
                            tex: m.slot,
                            tint: [alpha, alpha, alpha, alpha],
                            dst: [x, bottom - h, widths[k] as f32 * scale, h],
                            uv: UV_FULL,
                            angle: 0.0,
                            mode: SpriteBlend::Multiplicative,
                        });
                    }
                }
            }
        }
    }

    // --- barlines (measure lines) -----------------------------------------
    // (draw()'s barline walk verbatim: under everything dynamic, full
    // stage width, ColourBarline rects scrolling with the notes; raw
    // BarlineHeight / 1.6 in our 480-unit space.)
    if !notes.barlines.is_empty() {
        let bl_h = (layout.barline_height / 1.6 * scale).max(1.0);
        let tint = layout.barline_colour;
        let hit_u = layout.hit_position as f32;
        let sp = p.scroll_px_per_ms;
        let now_f = p.now_ms as f64;
        let first_bl = notes.barlines.partition_point(|&t| {
            notes.scroll.dist_between(now_f, t) * (sp as f64)
                < hit_u as f64 - p.canvas_h as f64 / scale as f64 - bl_h as f64
        });
        let stage_l = col_x_px[0];
        let stage_r = col_x_px[col_x_px.len() - 1] + widths[widths.len() - 1] as f32 * scale;
        for &t in &notes.barlines[first_bl..] {
            let cy = (hit_u - notes.scroll.dist_between(now_f, t) as f32 * sp) * scale;
            if cy < -bl_h {
                break;
            }
            out.push(solid(stage_l, cy - bl_h / 2.0, stage_r - stage_l, bl_h, tint));
        }
    }

    if tier == GPU_TIER_FULL {
        let centre_x = origin_x + (stage_x + total_w / 2.0) * scale;
        push_warning_arrows(out, skin, notes, p, centre_x, scale, &widths);
    }

    // --- receptors (KeysUnderNotes: 1 → under the notes) ------------------
    if layout.keys_under_notes {
        push_receptors(out, skin, layout, &col_x_px, scale, p);
    }

    // --- notes -----------------------------------------------------------
    let speed = p.scroll_px_per_ms;
    let first_visible =
        notes.first_visible_row(p.now_ms, speed, layout.hit_position as f32);
    // Upper bound: past this row time the head is more than a full screen
    // above the canvas top — its draws (and everything later, rows being
    // time-sorted) would be rejected off-screen. 2x playfield of margin
    // absorbs any cap aspect. (draw()'s expression verbatim.)
    let horizon_units = layout.hit_position as f32
        + p.canvas_h as f32 / scale
        + 2.0 * PLAYFIELD_H;
    // SV: rows are placed by scroll DISTANCE — mirror of draw()'s walk
    // (uniform chart ⇒ single constant segment ⇒ the old linear model).
    let units_per_norm = speed;
    let now_f = p.now_ms as f64;
    let dist_row = |t: f32| notes.scroll.dist_between(now_f, t as f64) as f32;
    let notes_from = out.len();
    for (ri, row) in notes.rows.iter().enumerate().skip(first_visible) {
        if dist_row(row.time) * units_per_norm > horizon_units {
            break;
        }
        for (k, cell) in row.cells.iter().enumerate() {
            let is_hold_head = *cell == NoteCell::HoldHead;
            if *cell == NoteCell::Nothing || *cell == NoteCell::HoldTail {
                continue;
            }
            // Tier 2 verifies the TAP + receptor textures only: LN sprites
            // (body/tail/head caps) stay out, so "tier2 lit, tier3 black"
            // pins the LN path.
            if is_hold_head && tier < GPU_TIER_FULL {
                continue;
            }
            let is_hidden = hidden.contains(&(ri, k));
            // A hidden tap is skipped on hit. LN heads are NOT (yet): the
            // head sprite lives from its hit until the hold ENDS. (draw())
            if is_hidden && !is_hold_head {
                continue;
            }
            let col_w = widths[k] as f32 * scale;
            let col_x = col_x_px[k];
            // §18 miss 灰化：caps 按（未命中且过各自晚窗的）视觉 miss 集合；
            // body/tail 还看断连与尾件 formal miss。CPU render() 逐字镜像。
            let head_missed = missed.contains(&(ri, k));
            let dropped_note = dropped.contains(&(ri, k));
            let tail_missed = notes.tail_row[ri][k] >= 0
                && missed.contains(&(notes.tail_row[ri][k] as usize, k));
            let body_gray = dropped_note || head_missed || tail_missed;

            // Head Y. Notes FALL: a future note sits ABOVE the line
            // (smaller y); ANCHOR = the cap's BOTTOM edge. Free fall is the
            // single source of truth for every LN state. (draw() verbatim.)
            let head_free_units = layout.hit_position as f32
                - dist_row(row.time) * units_per_norm;
            let holding = held.contains(&(ri, k));
            let reheld_note = reheld.contains(&(ri, k));
            // settle_pending: releasing WITHIN the tail window (or
            // overholding) keeps the head pinned at the line — same clamp
            // as holding, gated on "head was hit + tail still above the
            // line + no never-return latch". (draw() verbatim.)
            let settle_pending = is_hold_head
                && is_hidden
                && !reheld_note
                && !dropped_note
                && notes.tail_time(ri, k).map_or(false, |t| t > p.now_ms);
            let head_y_units = if holding || settle_pending {
                head_free_units.min(layout.hit_position as f32)
            } else {
                head_free_units
            };
            let head_y = head_y_units * scale;

            // Texture lookups shared by the body/cap branches (draw() looks
            // these up twice; once here is equivalent). Frame-aware: caps
            // cycle on the chart clock, same as the CPU path.
            let head_tex = skin
                .meta_anim(&ElementKind::NoteHead { column: k }, p.now_ms)
                .or_else(|| skin.meta_anim(&ElementKind::Note { column: k }, p.now_ms));
            let tail_tex = skin
                .meta_anim(&ElementKind::NoteTail { column: k }, p.now_ms)
                .or_else(|| skin.meta_anim(&ElementKind::NoteHead { column: k }, p.now_ms));

            if is_hold_head {
                if let Some(tail_t) = notes.tail_time(ri, k) {
                    // COMPLETED hold: head was hit and the tail reached the
                    // line with no latching state — the whole LN vanishes
                    // the moment its tail finishes. (draw() verbatim.)
                    if is_hidden
                        && !holding
                        && !reheld_note
                        && !dropped_note
                        && tail_t <= p.now_ms
                    {
                        continue;
                    }
                    let mut tail_y_units = layout.hit_position as f32
                        - dist_row(tail_t) * units_per_norm;
                    // Overhold: the judgement line eats the held LN — tail
                    // cap stops on the line (draw() mirror, lazer PR #9909
                    // "As per stable"). Re-held tails keep free-falling.
                    if holding {
                        tail_y_units = tail_y_units.min(layout.hit_position as f32);
                    }
                    let tail_y = tail_y_units * scale;
                    // Seam semantics: the body reaches half a cap INTO each
                    // cap's vertical midline (+1px), only while the cap can
                    // actually COVER it; a released/re-grabbed head's sprite
                    // is gone and cannot cover. (draw() verbatim.)
                    let head_cap_h =
                        head_tex.map_or(col_w, |t| t.cap_height(col_w));
                    let tail_cap_h = tail_tex.map_or(0.0, |t| t.cap_height(col_w));
                    let tail_covers =
                        tail_tex.map_or(false, |t| t.covers_seam(col_w));
                    let head_covers = !reheld_note
                        && !dropped_note
                        && head_tex.map_or(true, |t| t.covers_seam(col_w));
                    let true_top = tail_y.min(head_y);
                    let tail_up = if tail_covers { tail_cap_h / 2.0 + 1.0 } else { 0.0 };
                    let head_up = if head_covers { head_cap_h / 2.0 - 1.0 } else { 0.0 };
                    let body_top = tail_y - tail_up;
                    let body_bottom = head_y - head_up;
                    let clip_top = body_top.max(0.0);
                    let clip_bottom = body_bottom.min(p.canvas_h as f32);
                    if clip_bottom > clip_top {
                        // Body frames play from the hold's head time, gated
                        // on the hold being down (draw() verbatim: settle_
                        // pending reads as holding, everything else freezes
                        // frame 0).
                        let body_playing = holding || reheld_note || settle_pending;
                        let body_elapsed =
                            if body_playing { p.now_ms - row.time } else { 0.0 };
                        push_body(
                            out,
                            skin.meta_anim(&ElementKind::NoteBody { column: k }, body_elapsed),
                            col_x,
                            col_w,
                            clip_top,
                            clip_bottom,
                            true_top,
                            head_y,
                            layout.note_body_style,
                            body_gray,
                        );
                        // Tail cap on the tail time, drawn whenever the
                        // body is on screen (stable clips; the E-fix gate
                        // stays deleted). draw() mirrors: missing tail
                        // texture → no cap at all. Flip = v2.5+ engine
                        // default, key-gated and version-gated (layout).
                        if let Some(t) = tail_tex {
                            push_cap(
                                out,
                                Some(t),
                                col_x,
                                tail_y,
                                col_w,
                                layout.note_tail_flipped,
                                body_gray,
                            );
                        }
                    }
                }
                // Head cap: visible while the head is alive; gone for good
                // once released or re-grabbed. (draw() verbatim — also
                // drawn when tail_time is None.)
                if !reheld_note && !dropped_note {
                    push_cap(out, head_tex, col_x, head_y, col_w, false, head_missed);
                }
            } else {
                push_cap(
                    out,
                    skin.meta_anim(&ElementKind::Note { column: k }, p.now_ms),
                    col_x,
                    head_y,
                    col_w,
                    false,
                    head_missed,
                );
            }
        }
    }

    let canvas_h = p.canvas_h as f32;
    let notes_on_canvas = out[notes_from..]
        .iter()
        .filter(|s| s.dst[1] < canvas_h && s.dst[1] + s.dst[3] > 0.0)
        .count();

    // --- receptors on top (default KeysUnderNotes: 0) ---------------------
    if !layout.keys_under_notes {
        push_receptors(out, skin, layout, &col_x_px, scale, p);
    }

    // --- hit/hold lighting (lightingN / lightingL) ------------------------
    // Additive glows centred on the column × judgement-line point (draw()
    // mirror — see render/mod.rs for the full story): size = texture 1x
    // width through `light_draw_units`; N one-shot 80/120ms on the hit
    // clock; L fade-in 80ms on the hold-start edge (clock restarts on
    // re-grab), looping while held ∪ reheld, fade-out 120ms on the release
    // edge with the frame frozen there. Same no-fallback rule.
    if tier == GPU_TIER_FULL {
        let mut holding = vec![false; layout.keys];
        for &(_, k) in held.iter().chain(reheld.iter()) {
            if k < layout.keys {
                holding[k] = true;
            }
        }
        let hit_y = layout.hit_position as f32 * scale;
        for (k, &x) in col_x_px.iter().enumerate() {
            let col_w = widths[k] as f32 * scale;
            let centre_x = x + col_w / 2.0;
            if let Some(&elapsed) = p.hit_elapsed_ms.get(k) {
                if elapsed < 200.0 {
                    if let Some(m) = skin.meta_anim(&ElementKind::LightingN, elapsed) {
                        if m.decoded && m.paints_any && m.w > 0 {
                            let alpha = ((elapsed / 80.0).min(1.0)
                                * ((200.0 - elapsed) / 120.0).min(1.0))
                            .clamp(0.0, 1.0);
                            let tex_w_1x = m.w as f32 / if m.is2x { 2.0 } else { 1.0 };
                            let w = layout.light_draw_units(
                                tex_w_1x,
                                layout.lighting_n_width.get(k).copied().unwrap_or(0.0),
                                k,
                            ) * scale;
                            let h = w * m.aspect;
                            out.push(Sprite {
                                tex: m.slot,
                                tint: [alpha, alpha, alpha, alpha],
                                dst: [centre_x - w / 2.0, hit_y - h / 2.0, w, h],
                                uv: UV_FULL,
                                angle: 0.0,
                                mode: SpriteBlend::Additive,
                            });
                        }
                    }
                }
            }
            let since_start =
                p.light_fx.since_hold_start_ms.get(k).copied().unwrap_or(f32::MAX);
            let since_rel =
                p.light_fx.since_hold_release_ms.get(k).copied().unwrap_or(f32::MAX);
            let (alpha, frame_elapsed) = if holding[k] && since_start.is_finite() {
                // clamp低界：回拖容差内 since_start 可为负，GPU 加法管线对
                // 负 tint 是真减光（CPU blend_light 有 α≤0 早退守卫）。
                ((since_start / 80.0).clamp(0.0, 1.0), since_start)
            } else if !holding[k] && since_rel < 120.0 && since_start.is_finite() {
                (1.0 - since_rel / 120.0, (since_start - since_rel).max(0.0))
            } else {
                continue;
            };
            if let Some(m) = skin.meta_anim(&ElementKind::LightingL, frame_elapsed) {
                if m.decoded && m.paints_any && m.w > 0 {
                    let tex_w_1x = m.w as f32 / if m.is2x { 2.0 } else { 1.0 };
                    let w = layout.light_draw_units(
                        tex_w_1x,
                        layout.lighting_l_width.get(k).copied().unwrap_or(0.0),
                        k,
                    ) * scale;
                    let h = w * m.aspect;
                    out.push(Sprite {
                        tex: m.slot,
                        tint: [alpha, alpha, alpha, alpha],
                        dst: [centre_x - w / 2.0, hit_y - h / 2.0, w, h],
                        uv: UV_FULL,
                        angle: 0.0,
                        mode: SpriteBlend::Additive,
                    });
                }
            }
        }
    }

    // --- hub HUD（分数/combo/判定显示/血条/acc+进度盘）--------------------
    // 仅 GPU 管线（D11：hub 只铺 GPU）；hub: None（CPU/测试）→ 整体缺席。
    // 屏幕空间层，永远在轨道本体之上。
    if let Some(hub) = &p.hub {
        super::hub_draw::draw_hub(out, skin, layout, &col_x_px, &widths, scale, p, hub, !held.is_empty());
    }
    notes_on_canvas
}

/// Receptor walk (draw()'s verbatim: content stretched into a column-width
/// square, texture BOTTOM at the playfield bottom 480u). Call order against
/// the note walk is the skin's call: wiki `KeysUnderNotes` — "Should the
/// keys be covered by notes when passing them?" (default 0).
fn push_receptors(
    out: &mut Vec<Sprite>,
    skin: &GpuSkin,
    layout: &ManiaLayout,
    col_x_px: &[f32],
    scale: f32,
    p: &FrameParams,
) {
    let widths = layout.widths();
    let bottom_screen = PLAYFIELD_H * scale;
    for k in 0..layout.keys {
        let col_w = widths[k] as f32 * scale;
        let col_x = col_x_px[k];
        let pressed = (p.pressed >> k) & 1 == 1;
        let kind = if pressed {
            ElementKind::KeyDown { column: k }
        } else {
            ElementKind::Key { column: k }
        };
        // Receptor frames loop on the chart clock (same rule as notes —
        // see render::draw_receptors).
        let img = skin.meta_anim(&kind, p.now_ms);
        // Mirror of draw()'s receptor placement (see render::draw_receptors
        // for the full story): texture rect bottom on the playfield bottom
        // 480u, NATIVE texel height (texel(1x) = scale/1.6 px), width =
        // column; no content-span stretching — texture padding hangs past
        // the stage bottom so the visible ring sits just above the line.
        let disp_h = match img.filter(|t| t.decoded) {
            Some(m) => m.h as f32 / (if m.is2x { 2.0 } else { 1.0 }) * (scale / 1.6),
            None => col_w, // fallback block: square
        };
        match img {
            Some(m) => {
                if m.paints_any {
                    out.push(textured(
                        m.slot,
                        col_x,
                        bottom_screen - disp_h,
                        col_w,
                        disp_h,
                        UV_FULL,
                    ));
                }
            }
            None => {
                out.push(solid(
                    col_x,
                    bottom_screen - disp_h,
                    col_w,
                    disp_h,
                    if pressed { [80, 160, 255, 255] } else { [40, 40, 48, 255] },
                ));
            }
        }
    }
}

/// Draw a note/tail cap as a sprite: width = column width, aspect preserved
/// from the texture, BOTTOM edge at `bottom_y` — the hit anchor. Mirror of
/// `draw_note_cap` (+ `draw_note_cap_vflip` via `vflip`): a missing texture
/// becomes the pink fallback block (aspect 1.0), a found-but-undecodable
/// one its own fallback colour, a fully transparent one nothing at all.
fn push_cap(
    out: &mut Vec<Sprite>,
    tex: Option<&GpuTextureMeta>,
    x: f32,
    bottom_y: f32,
    w: f32,
    vflip: bool,
    gray: bool,
) {
    // §18 miss 灰化：DarkGray 乘（lazer FadeColour(Colour4.DarkGray)，
    // "matches stable" PR#37008；tint 即逐实例颜色乘）。
    let k = if gray { 169.0 / 255.0 } else { 1.0 };
    let Some(m) = tex else {
        // draw_note_cap's synthetic fallback Texture: aspect 1.0.
        // 深审⑤：无贴图皮也要灰（与 CPU fallback cap 灰化镜像）。
        let c = FALLBACK_CAP;
        out.push(solid(
            x,
            bottom_y - w,
            w,
            w,
            [
                (c[0] as f32 * k) as u8,
                (c[1] as f32 * k) as u8,
                (c[2] as f32 * k) as u8,
                c[3],
            ],
        ));
        return;
    };
    // draw_texture_fit_width / draw_note_cap_vflip skip no-op textures.
    if !m.paints_any {
        return;
    }
    let h = m.cap_height(w);
    if !m.decoded {
        let c = m.fallback;
        out.push(solid(
            x,
            bottom_y - h,
            w,
            h,
            [
                (c[0] as f32 * k) as u8,
                (c[1] as f32 * k) as u8,
                (c[2] as f32 * k) as u8,
                c[3],
            ],
        ));
        return;
    }
    let mut sp = textured(m.slot, x, bottom_y - h, w, h, if vflip { UV_VFLIP } else { UV_FULL });
    sp.tint = [k, k, k, 1.0];
    out.push(sp);
}

/// LN body between the on-screen span `clip_top..clip_bottom` — mirror of
/// `draw_hold_body` with its tile loop emitted as per-tile sprites:
/// - style 0: the whole texture stretched over the body;
/// - style 1: tiles laid from tile 0's top at the UNCLIPPED tail end
///   (`phase_tail` = min(tail_y, head_y), stepping back up first so the
///   cap-overlap sliver stays tiled);
/// - style 2: the LAST tile's bottom pinned at the unclipped head end.
///
/// Each tile's dst rect is clamped to the body window and its src uv mapped
/// proportionally — viewport clipping never re-anchors the tile phase
/// (the "卷纸" scroll keeps flowing from the off-screen tail position).
/// A missing or undecodable body texture uses the purple fallback block.
/// A fully transparent body (opaque_ratio 0) paints nothing.
#[allow(clippy::too_many_arguments)]
fn push_body(
    out: &mut Vec<Sprite>,
    tex: Option<&GpuTextureMeta>,
    x: f32,
    w: f32,
    clip_top: f32,
    clip_bottom: f32,
    phase_tail: f32,
    phase_head: f32,
    style: i32,
    gray: bool,
) {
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
    let span = clip_bottom - clip_top;
    match style {
        0 => {
            // draw_texture_scaled(sub, t, 0, 0, w, scratch_h) — full stretch.
            let mut sp = textured(m.slot, x, clip_top, w, span, UV_FULL);
            sp.tint = [k, k, k, 1.0];
            out.push(sp);
        }
        1 => {
            let mut y = phase_tail - clip_top;
            while y > 0.0 {
                y -= tile_h;
            }
            while y < span {
                push_tile(out, m, x, w, tile_h, clip_top, clip_bottom, y, gray);
                y += tile_h;
            }
        }
        _ => {
            let mut lower = phase_head - clip_top;
            while lower > 0.0 {
                push_tile(out, m, x, w, tile_h, clip_top, clip_bottom, lower - tile_h, gray);
                lower -= tile_h;
            }
        }
    }
}

/// One body tile: dst clamped to the body window, src uv mapped
/// proportionally (the GPU equivalent of rastering into `draw_hold_body`'s
/// clipped scratch pixmap).
#[allow(clippy::too_many_arguments)]
fn push_tile(
    out: &mut Vec<Sprite>,
    m: &GpuTextureMeta,
    x: f32,
    w: f32,
    tile_h: f32,
    clip_top: f32,
    clip_bottom: f32,
    y_rel: f32,
    gray: bool,
) {
    let tile_top = clip_top + y_rel;
    let vis_top = tile_top.max(clip_top);
    let vis_bottom = (tile_top + tile_h).min(clip_bottom);
    if vis_bottom <= vis_top {
        return;
    }
    let v0 = (vis_top - tile_top) / tile_h;
    let v1 = (vis_bottom - tile_top) / tile_h;
    let kk = if gray { 169.0 / 255.0 } else { 1.0 };
    let mut sp = textured(m.slot, x, vis_top, w, vis_bottom - vis_top, [0.0, v0, 1.0, v1]);
    sp.tint = [kk, kk, kk, 1.0];
    out.push(sp);
}
