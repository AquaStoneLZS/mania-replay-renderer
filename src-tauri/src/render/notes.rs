//! Stable note geometry and painter order, independent of the pixel backend.

use super::{FrameParams, HoldSpan, PLAYFIELD_H, StageGeometry};
use crate::judge::{NoteCell, NoteData};
use crate::skin::{ElementKind, ManiaLayout};
use std::collections::HashSet;

/// A tap or hold cap meets the judgement line at its bottom edge.
/// Its width follows the column. Height uses the skin's shared reference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cap {
    pub x: f32,
    pub bottom: f32,
    pub width: f32,
    pub height_width: f32,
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
}

impl Body {
    /// Tile positions are relative to the scratch/clip origin. Keep the
    /// original addition order even when stepping over off-screen tiles.
    pub fn tiles(self, tile_h: f32, mut paint: impl FnMut(f32, f32)) {
        let span = self.bottom - self.top;
        if tile_h <= 0.0 || span <= 0.0 {
            return;
        }
        match self.style {
            0 => paint(0.0, span),
            1 => {
                let mut y = self.phase_tail - self.top;
                while y > 0.0 {
                    y -= tile_h;
                }
                while y < span {
                    if y + tile_h >= -1.0 {
                        paint(y, tile_h);
                    }
                    y += tile_h;
                }
            }
            _ => {
                let mut lower = self.phase_head - self.top;
                while lower > 0.0 {
                    if lower - tile_h <= span.ceil() + 1.0 {
                        paint(lower - tile_h, tile_h);
                    }
                    lower -= tile_h;
                }
            }
        }
    }
}

pub(crate) enum Part<'a, T> {
    Cap { image: Option<&'a T>, cap: Cap, limit: f32, flipped: bool, gray: bool },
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
            let mut cap = Cap {
                x: col_x_px[k],
                width: geometry.widths[k] * scale,
                bottom: (hit - dist) * scale,
                height_width,
            };
            let tap = || frame(&ElementKind::Note { column: k }, p.now_ms);
            if *cell == NoteCell::Normal {
                paint(Part::Cap { image: tap(), cap, limit: cap.bottom, flipped: false, gray: head_missed });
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
                let body = Body {
                    x: cap.x,
                    width: cap.width,
                    top: span.body_top.max(0.0),
                    bottom: span.body_bottom.min(p.canvas_h as f32),
                    phase_tail: tail_y.min(cap.bottom),
                    phase_head: cap.bottom,
                    style: layout.note_body_style,
                };
                if body.bottom > body.top {
                    // Body animation is relative to the head. Caps use chart time.
                    let elapsed = if pinned || regrab { p.now_ms - row.time } else { 0.0 };
                    let image = frame(&ElementKind::NoteBody { column: k }, elapsed);
                    paint(Part::Body { image, body, gray });
                    if let Some(image) = tail_image {
                        paint(Part::Cap {
                            image: Some(image), cap: Cap { bottom: tail_y, ..cap },
                            limit: span.tail_bottom, flipped: layout.note_tail_flipped, gray,
                        });
                    }
                }
            }
            if show_head {
                paint(Part::Cap { image: head_image, cap, limit: cap.bottom, flipped: false, gray: head_missed });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    Part::Cap { cap, limit, gray, .. } => (cap.width, cap.bottom, limit, gray),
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
