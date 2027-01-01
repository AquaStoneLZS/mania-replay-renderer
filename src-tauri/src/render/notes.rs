//! Stable note geometry and painter order, independent of the pixel backend.

use super::{FrameParams, HoldSpan, PLAYFIELD_H, StageGeometry};
use crate::judge::{NoteCell, NoteData};
use crate::skin::{ElementKind, ManiaLayout};
use std::collections::HashSet;

/// In downward coordinates a cap meets the line at its bottom edge.
/// Its width follows the column. Height uses the skin's shared reference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cap {
    pub x: f32,
    pub bottom: f32,
    pub width: f32,
    pub height_width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Clip {
    Full,
    Above(f32),
    Below(f32),
}

/// Transparent or sub-pixel caps cannot conceal the seam overlap. A
/// single stray texel should not expose the previous tile above the tail.
/// Missing/undecoded heads are drawn as opaque, square fallback blocks.
pub(crate) fn covers_seam(height: f32, coverage: Option<f32>) -> bool {
    height.is_finite() && coverage.is_none_or(|ratio| ratio >= 0.25 && height >= 2.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Body {
    pub x: f32,
    pub width: f32,
    pub top: f32,
    pub bottom: f32,
    pub phase_tail: f32,
    pub phase_head: f32,
    pub style: i32,
    pub up: bool,
    pub flipped: bool,
}

impl Body {
    /// Tile positions are relative to the scratch/clip origin. Keep the
    /// accumulated rounding of ordinary holds in both painters.
    pub fn tiles(self, tile_h: f32, mut paint: impl FnMut(f32, f32)) {
        let span = self.bottom - self.top;
        if !tile_h.is_finite() || !span.is_finite() || tile_h <= 0.0 || span <= 0.0 {
            return;
        }
        // An SV jump can put the anchor beyond f32 range, or so far away
        // that adding one tile no longer changes it. Skip distant whole
        // tiles in one step without moving the anchor to the clip edge.
        let step_limit = 4096.0 * tile_h;
        // Phase is measured in the direction of travel. Mirroring positions
        // is independent of the per-column setting for the texture itself.
        let offset = |phase| if self.up { self.bottom - phase } else { phase - self.top };
        let mut tile = |y| paint(if self.up { span - (y + tile_h) } else { y }, tile_h);
        match self.style {
            0 => paint(0.0, span),
            1 => {
                let mut y = offset(self.phase_tail);
                if !y.is_finite() {
                    // Both ends crossed jumps. Keep the tip of a tall tile
                    // outside the viewport even without a usable anchor.
                    y = -0.5 * tile_h;
                } else if y.abs() > step_limit {
                    y %= tile_h;
                }
                while y > 0.0 {
                    y -= tile_h;
                }
                while y < span {
                    let next = y + tile_h;
                    if next == y {
                        break;
                    }
                    if next >= -1.0 {
                        tile(y);
                    }
                    y = next;
                }
            }
            _ => {
                let mut lower = offset(self.phase_head);
                if !lower.is_finite() {
                    lower = span;
                } else if lower - span > step_limit {
                    // Reduce before subtracting to retain the low bits of span.
                    lower = span + (lower % tile_h - span % tile_h).rem_euclid(tile_h);
                }
                while lower > 0.0 {
                    let next = lower - tile_h;
                    if next == lower {
                        break;
                    }
                    if next <= span.ceil() + 1.0 {
                        tile(next);
                    }
                    lower = next;
                }
            }
        }
    }
}

pub(crate) enum Part<'a, T> {
    Cap { image: Option<&'a T>, cap: Cap, clip: Clip, flipped: bool, gray: bool },
    Body { image: Option<&'a T>, body: Body, gray: bool },
}

type Cells = HashSet<(usize, usize)>;

/// Resolve each frame once and emit borrowed images immediately. The
/// software renderer owns its scratch while the GPU appends sprites.
#[allow(clippy::too_many_arguments)]
pub(crate) fn walk<'a, T: 'a>(
    layout: &ManiaLayout,
    geometry: &StageGeometry,
    col_x_px: &[f32],
    p: &FrameParams,
    notes: &NoteData,
    hidden: &Cells,
    held: &Cells,
    reheld: &Cells,
    dropped: &Cells,
    missed: &Cells,
    include_holds: bool,
    frame: impl Fn(&ElementKind, f32) -> Option<&'a T>,
    metrics: impl Fn(&T) -> Option<(f32, f32)>,
    mut paint: impl FnMut(Part<'a, T>),
) {
    let scale = geometry.scale;
    let hit = layout.hit_position as f32;
    // osu 官方 wiki: Skinning/skin.ini, WidthForNoteHeightScale.
    // lazer 源码: osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyNotePiece.cs
    let height_width = layout.note_height_width(&geometry.widths) * scale;
    let canvas_h = p.canvas_h as f32;
    // lazer 源码: osu.Game.Rulesets.Mania/Skinning/Legacy/
    // LegacyNotePiece.cs, LegacyHoldNoteTailPiece.cs and LegacyBodyPiece.cs.
    // Resolve holds in downward coordinates and mirror the final geometry,
    // including the exposed part of the tail, before either painter runs.
    let cap_part = |image: Option<&'a T>, mut cap: Cap, limit: f32, flipped, gray| {
        let clip = if limit >= cap.bottom {
            Clip::Full
        } else if layout.upside_down {
            Clip::Below(canvas_h - limit)
        } else {
            Clip::Above(limit)
        };
        if layout.upside_down {
            let aspect = image.and_then(&metrics).map_or(1.0, |(aspect, _)| aspect);
            cap.bottom = canvas_h - cap.bottom + height_width * aspect;
        }
        Part::Cap { image, cap, clip, flipped, gray }
    };
    let cover = |image: Option<&T>| {
        let decoded = image.and_then(&metrics);
        let height = height_width * decoded.map_or(1.0, |(aspect, _)| aspect);
        covers_seam(height, decoded.map(|(_, ratio)| ratio)).then_some(height)
    };
    let speed = p.scroll_px_per_ms;
    let first_visible = notes.first_visible_row(p.now_ms, speed, hit);
    let horizon = hit + p.canvas_h as f32 / scale + 2.0 * PLAYFIELD_H;
    let distance = |time: f32| notes.scroll.dist_between(p.now_ms as f64, time as f64) as f32 * speed;
    for (ri, row) in notes.rows.iter().enumerate().skip(first_visible) {
        let dist = distance(row.time);
        if dist > horizon {
            break;
        }
        for (k, cell) in row.cells.iter().enumerate() {
            let key = (ri, k);
            match cell {
                NoteCell::Normal if !hidden.contains(&key) => {}
                NoteCell::HoldHead if include_holds => {}
                _ => continue,
            }
            let head_missed = missed.contains(&key);
            let flips = layout.flips(k);
            let mut cap = Cap {
                x: col_x_px[k],
                width: geometry.widths[k] * scale,
                bottom: (hit - dist) * scale,
                height_width,
            };
            let tap = || frame(&ElementKind::Note { column: k }, p.now_ms);
            if *cell == NoteCell::Normal {
                paint(cap_part(tap(), cap, cap.bottom, flips.tap, head_missed));
                continue;
            }

            let holding = held.contains(&key);
            let regrab = reheld.contains(&key);
            let broken = dropped.contains(&key);
            let show_head = !regrab && !broken;
            let tail = notes.tail_time(ri, k);
            let caught = hidden.contains(&key) && show_head;
            if caught && !holding && tail.is_some_and(|t| t <= p.now_ms) {
                continue;
            }
            // A clean early release still looks held until the tail reaches
            // the line. Overholding pins both ends. Re-grabs never revive a head.
            let free_head = cap.bottom;
            let pinned = holding || (caught && tail.is_some_and(|t| t > p.now_ms));
            if pinned {
                cap.bottom = (hit - dist).min(hit) * scale;
            }
            let head = || frame(&ElementKind::NoteHead { column: k }, p.now_ms);
            let head_image = if show_head { head().or_else(tap) } else { None };
            if let Some(tail_t) = tail {
                let free_tail = hit - distance(tail_t);
                let tail_y = if holding { free_tail.min(hit) } else { free_tail } * scale;
                let tail_image = frame(&ElementKind::NoteTail { column: k }, p.now_ms).or_else(head);
                let tail_missed = missed.contains(&(notes.tail_row[ri][k] as usize, k));
                let gray = broken || head_missed || tail_missed;
                let span = HoldSpan::new(
                    cap.bottom, tail_y,
                    if show_head { cover(head_image) } else { None },
                    tail_image.and_then(|image| cover(Some(image))),
                    pinned && !gray,
                );
                let mut body = Body {
                    x: cap.x,
                    width: cap.width,
                    top: span.body_top.max(0.0),
                    bottom: span.body_bottom.min(canvas_h),
                    // A skin may bake the rounded tail into the body texture.
                    // If a jump puts the tail beyond f32 range, tile backwards
                    // from the moving head, even when its cap is held still.
                    phase_tail: if tail_y.is_finite() { tail_y.min(cap.bottom) } else { free_head },
                    phase_head: cap.bottom,
                    style: layout.note_body_style,
                    up: layout.upside_down,
                    flipped: flips.body,
                };
                if body.bottom > body.top {
                    if body.up {
                        (body.top, body.bottom) = (canvas_h - body.bottom, canvas_h - body.top);
                        body.phase_head = canvas_h - body.phase_head;
                        body.phase_tail = canvas_h - body.phase_tail;
                    }
                    // Body animation is relative to the head. Caps use chart time.
                    let elapsed = if pinned || regrab { p.now_ms - row.time } else { 0.0 };
                    let image = frame(&ElementKind::NoteBody { column: k }, elapsed);
                    paint(Part::Body { image, body, gray });
                    if let Some(image) = tail_image {
                        paint(cap_part(
                            Some(image), Cap { bottom: tail_y, ..cap }, span.tail_bottom,
                            layout.note_tail_flipped ^ flips.tail, gray,
                        ));
                    }
                }
            }
            if show_head {
                paint(cap_part(head_image, cap, cap.bottom, flips.head, head_missed));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extreme_sv_tiles_keep_the_visible_body_in_both_directions() {
        let tiles = |style, up, phase| {
            let anchor = if up { 25.0 - phase } else { phase };
            let body = Body {
                x: 0.0, width: 10.0, top: 0.0, bottom: 25.0,
                phase_tail: anchor, phase_head: anchor, style, up, flipped: false,
            };
            let mut positions = Vec::new();
            body.tiles(10.0, |y, h| {
                assert!(positions.len() < 4);
                assert_eq!(h, 10.0);
                positions.push(y);
            });
            positions
        };

        // A 1e-50 ms beat can overflow the screen coordinate of either end.
        assert_eq!(tiles(1, false, f32::NEG_INFINITY), [-5.0, 5.0, 15.0]);
        assert_eq!(tiles(1, true, f32::NEG_INFINITY), [20.0, 10.0, 0.0]);
        assert_eq!(tiles(2, false, f32::INFINITY), [15.0, 5.0, -5.0]);
        assert_eq!(tiles(2, true, f32::INFINITY), [0.0, 10.0, 20.0]);

        // 2^30 is still finite but a ten-pixel step rounds back to itself.
        let far = 1_073_741_824.0;
        assert_eq!(tiles(1, false, -far), [-4.0, 6.0, 16.0]);
        assert_eq!(tiles(1, false, far), [-6.0, 4.0, 14.0, 24.0]);
        assert_eq!(tiles(2, false, far), [24.0, 14.0, 4.0, -6.0]);
    }

    #[test]
    fn overflowed_tail_scrolls_before_and_during_a_hold() {
        let ini = b"[General]\nVersion: 2.5\n[Mania]\nKeys: 4\nHitPosition: 400\nNoteBodyStyle: 1\n";
        let layout = crate::skin::load_with(&|name: &str| (name == "skin.ini").then(|| ini.to_vec()), 4).layout;
        let chart = crate::osu::Beatmap::parse(
            "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize: 4\n\
             [TimingPoints]\n0,500,4,1,0,100,1,0\n1200,1e-50,4,1,0,100,1,0\n1201,500,4,1,0,100,1,0\n\
             [HitObjects]\n64,192,1000,128,0,1500:0:0:0:0:\n",
        ).unwrap();
        let notes = crate::judge::note_data(&chart).unwrap();
        let empty = Cells::new();
        let caught = Cells::from([(0, 0)]);
        let sample = |now_ms| {
            let p = FrameParams {
                now_ms, scroll_px_per_ms: 1.0, canvas_w: 640, canvas_h: 480, stage_centered: true,
                stage_pan_x: 0.0, pressed: 0, hit_elapsed_ms: vec![], masks: Default::default(),
                light_fx: Default::default(), hub: None, bg_brightness: 0.0,
            };
            let geometry = StageGeometry::new(&layout, &p, p.canvas_w, p.canvas_h);
            let held = if now_ms >= 1000.0 { &caught } else { &empty };
            let mut tiles = Vec::new();
            walk(
                &layout, &geometry, &geometry.column_positions(), &p, &notes,
                held, held, &empty, &empty, &empty, true, |_, _| None::<&()>, |_| None,
                |piece| {
                    if let Part::Body { body, .. } = piece {
                        body.tiles(40000.0, |y, _| tiles.push(body.top + y));
                    }
                },
            );
            assert_eq!(tiles.len(), 1);
            tiles[0]
        };
        // The skin paints the rounded tail at the top of a very tall body.
        // That end must stay offscreen while the texture scrolls with the lane.
        for t in [900.0, 1000.0, 1100.0] {
            assert!(sample(t) < -480.0);
            assert_eq!(sample(t + 25.0) - sample(t), 25.0);
        }
        assert_eq!(sample(1201.0), 101.0);
    }

    #[test]
    fn hold_lifecycle_controls_order_seams_and_animation() {
        let ini = b"[General]\nVersion: 2.5\n[Mania]\nKeys: 4\nColumnWidth: 16,28,32,40\n\
            HitPosition: 400\nWidthForNoteHeightScale: 24\n";
        let layout = crate::skin::load_with(&|name: &str| (name == "skin.ini").then(|| ini.to_vec()), 4).layout;
        let chart = crate::osu::Beatmap::parse(
            "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize: 4\n[HitObjects]\n\
             64,192,1000,1,0,0:0:0:0:\n192,192,1000,128,0,1160:0:0:0:0:\n",
        ).unwrap();
        let notes = crate::judge::note_data(&chart).unwrap();
        let empty = Cells::new();
        let caught = Cells::from([(0, 1)]);
        let sample = |now_ms, hidden: &Cells, held: &Cells, reheld: &Cells, dropped: &Cells, include_holds| {
            let p = FrameParams {
                now_ms, scroll_px_per_ms: 1.0, canvas_w: 640, canvas_h: 480, stage_centered: true,
                stage_pan_x: 0.0, pressed: 0, hit_elapsed_ms: vec![], masks: Default::default(),
                light_fx: Default::default(), hub: None, bg_brightness: 0.0,
            };
            let geometry = StageGeometry::new(&layout, &p, p.canvas_w, p.canvas_h);
            let mut parts = Vec::new();
            let elapsed = std::cell::Cell::new(None);
            walk(
                &layout, &geometry, &geometry.column_positions(), &p, &notes,
                hidden, held, reheld, dropped, &empty, include_holds,
                |kind, time| {
                    if matches!(kind, ElementKind::NoteBody { .. }) {
                        elapsed.set(Some(time));
                    }
                    Some(&())
                },
                |_| Some((1.0, 1.0)),
                |piece| parts.push(match piece {
                    Part::Cap { cap, clip, gray, .. } => {
                        let limit = match clip {
                            Clip::Full => cap.bottom,
                            Clip::Above(y) | Clip::Below(y) => y,
                        };
                        (cap.width, cap.bottom, limit, gray)
                    }
                    Part::Body { body, gray, .. } => (body.width, body.top, body.bottom, gray),
                }),
            );
            (parts, elapsed.get())
        };
        let tap = sample(900.0, &empty, &empty, &empty, &empty, false);
        assert_eq!(tap, (vec![(16.0, 300.0, 300.0, false)], None));
        let early = sample(900.0, &empty, &empty, &empty, &empty, true);
        assert_eq!(early.1, Some(0.0));
        let pinned = sample(1155.0, &caught, &caught, &empty, &empty, true);
        assert_eq!(pinned.1, Some(155.0));
        assert_eq!(&pinned.0[1..], &[
            (28.0, 382.0, 389.0, false),
            (28.0, 395.0, 388.0, false),
            (28.0, 400.0, 400.0, false),
        ]);
        assert_eq!(sample(1155.0, &caught, &empty, &empty, &empty, true), pinned);
        let regrab = sample(1050.0, &caught, &empty, &caught, &caught, true);
        assert_eq!(regrab.1, Some(50.0));
        assert_eq!(&regrab.0[1..], &[(28.0, 277.0, 450.0, true), (28.0, 290.0, 290.0, true)]);
        let late = sample(1170.0, &caught, &caught, &empty, &empty, true);
        assert_eq!(late.0[2], (28.0, 400.0, 388.0, false));
        assert_eq!(sample(1170.0, &caught, &empty, &empty, &empty, true).0.len(), 1);
    }
}
