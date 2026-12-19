//! In-game local leaderboard (stable 取证 2026-11-21). The session records
//! rank changes so preview, seeking, and export can animate the same frame.

use super::songselect_draw::SsScore;
use super::{GpuSkin, Sprite, SpriteBlend, SLOT_WHITE};
use crate::skin::ElementKind;

/// `scoreentry-*` glyph names in skin element order.
pub const GLYPH_NAMES: [&str; 14] =
    ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "comma", "dot", "percent", "x"];

/// Position units on the 1080p render target.
pub const UNIT: f32 = 1080.0 / 480.0;
/// Skin pixels at 1x on the 1080p render target.
const TEX: f32 = 1080.0 / 768.0;

pub mod c {
    /// Position of the first row, pitch, and total slots.
    pub const ORIGIN_Y: f32 = 135.0;
    pub const PITCH: f32 = 36.0;
    pub const SLOTS: usize = 6;
    /// Row motion uses OutQuad, row opacity uses linear easing.
    pub const MOVE_MS: f32 = 600.0;
    /// Panel opacity increases by 0.08 per frame at 60 fps.
    pub const PANEL_FADE_MS: f32 = 1000.0 / 60.0 / 0.08;
    /// Tab hint, anchored by the bottom left.
    pub const HINT_Y: f32 = 130.0;
    pub const HINT_SIZE: f32 = 12.0;
    pub const HINT_MS: f32 = 6000.0;
    pub const HINT_TEXT: &str = "如需显示或隐藏排行榜，请按下 “Tab”键。";
    /// `menu-button-background` scale and origin in 1x skin pixels.
    pub const BG_SCALE: f32 = 0.62;
    pub const BG_ORIGIN: (f32, f32) = (470.0, 20.0);
    pub const BG_OTHER: [u8; 4] = [31, 115, 153, 150];
    pub const BG_LIVE: [u8; 4] = [250, 250, 250, 100];
    /// Row contents: left-anchored name and score, right-anchored combo and rank.
    pub const NAME_SIZE: f32 = 14.0;
    pub const NAME_Y: f32 = -2.0;
    pub const NAME_MAX_W: f32 = 90.0;
    pub const SCORE_POS: (f32, f32) = (2.0, 18.0);
    pub const COMBO_POS: (f32, f32) = (82.0, 18.0);
    pub const COMBO_RGB: [f32; 3] = [153.0 / 255.0, 251.0 / 255.0, 1.0];
    pub const RANK_POS: (f32, f32) = (82.0, -2.0);
    pub const RANK_SCALE: f32 = 2.2;
    pub const RANK_ALPHA: f32 = 80.0 / 255.0;
    pub const SCORE_OVERLAP: f32 = 2.5;
    pub const RANK_OVERLAP: f32 = 3.0;
    /// Overtake effect, anchored at the left center of both textures.
    pub const EXPLOSION_Y: f32 = 15.0;
    pub const EXPLOSION_2: (f32, f32) = (400.0, 200.0);
    pub const EXPLOSION_1_MS: f32 = 700.0;
    pub const LIVE_FLASH_MS: f32 = 200.0;
    /// System font size in pixels for missing `scoreentry-*` glyphs at 1080p.
    pub const FALLBACK_GLYPH_PX: f32 = 21.0;
}

pub struct Board<'a> {
    /// Local scores, best first.
    pub locals: &'a [SsScore],
    pub player: &'a str,
    pub score: i64,
    pub combo: i64,
    /// (video ms since play start, live list index) for every rank change,
    /// in order.
    pub changes: &'a [(f32, usize)],
    pub elapsed_ms: f32,
}

/// Ties on score and name keep the already recorded scores ahead of the live row.
pub fn live_index(scores: &[SsScore], score: i64, player: &str) -> usize {
    scores.partition_point(|row| {
        row.score > score || (row.score == score && row.player.as_str() <= player)
    })
}

/// In-game board rows: the local scores minus the replay being played
/// (用户裁定 2026-12-07：偏离 stable，游玩内榜排除正在播放的回放；stable
/// lists it, the song-select list still does).
pub fn without_current(scores: &[SsScore]) -> Vec<SsScore> {
    scores.iter().filter(|s| !s.current).cloned().collect()
}

pub fn name_texture(player: &str) -> String {
    format!("__sb_name:{player}")
}

/// Fallback glyph texture for `scoreentry-*` (system font).
pub fn fallback_glyph(index: usize) -> String {
    format!("__sb_glyph_{index}")
}

pub fn glyph_char(index: usize) -> char {
    ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ',', '.', '%', 'x'][index]
}

fn glyph_index(ch: char) -> Option<usize> {
    (0..GLYPH_NAMES.len()).find(|&i| glyph_char(i) == ch)
}

fn out_quad(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    p * (2.0 - p)
}

/// First place is pinned. The remaining slots scroll to include the live row.
fn layout(index: usize, live: usize) -> (usize, bool) {
    if index == 0 {
        return (0, true);
    }
    let start = 1 + live.saturating_sub(c::SLOTS - 1);
    let slot = 1 + index.saturating_sub(start).min(c::SLOTS - 1);
    (slot, index >= start && slot < c::SLOTS)
}

/// (y, alpha) target of row `id` (locals 0.., live = locals.len()).
fn target(id: usize, locals: usize, live: usize) -> (f32, f32) {
    let index = if id == locals { live } else { id + usize::from(id >= live) };
    let (slot, visible) = layout(index, live);
    let alpha = if !visible {
        0.0
    } else if id == locals {
        1.0
    } else {
        0.8 - index as f32 / locals as f32 * 0.3
    };
    (c::ORIGIN_Y + c::PITCH * slot as f32, alpha)
}

/// Rows slide down from y = 0 and fade in, then move when their target changes.
fn animated(
    locals: usize,
    initial: usize,
    changes: &[(f32, usize)],
    id: usize,
    t: f32,
) -> (f32, f32) {
    let lerp = |a: f32, b: f32, p: f32| a + (b - a) * p;
    let mut from = (0.0, 0.0);
    let mut to = target(id, locals, initial);
    let mut start = 0.0;
    let at = |from: (f32, f32), to: (f32, f32), start: f32, t: f32| {
        let p = (t - start) / c::MOVE_MS;
        (lerp(from.0, to.0, out_quad(p)), lerp(from.1, to.1, p.clamp(0.0, 1.0)))
    };
    for &(time, live) in changes.iter().take_while(|(time, _)| *time <= t) {
        let next = target(id, locals, live);
        if next != to {
            from = at(from, to, start, time);
            to = next;
            start = time;
        }
    }
    at(from, to, start, t)
}

/// A digit string from `scoreentry-*` (skin glyph, else the system-font
/// fallback); `right` anchors its right edge at x.
#[allow(clippy::too_many_arguments)]
fn push_glyphs(
    out: &mut Vec<Sprite>, skin: &GpuSkin, text: &str, x: f32, y: f32,
    scale: f32, overlap: f32, right: bool, tint: [f32; 4],
) {
    let glyphs: Vec<(u32, f32, f32)> = text.chars().filter_map(glyph_index).filter_map(|i| {
        match skin.meta(&ElementKind::ScoreEntryGlyph(i)).filter(|m| m.decoded) {
            Some(m) => {
                let k = TEX * scale / if m.is2x { 2.0 } else { 1.0 };
                Some((m.slot, m.w as f32 * k, m.h as f32 * k))
            }
            None => skin.meta_dynamic(&fallback_glyph(i)).filter(|m| m.decoded)
                .map(|m| (m.slot, m.w as f32 * scale, m.h as f32 * scale)),
        }
    }).collect();
    let step = overlap * TEX * scale;
    let width: f32 = glyphs.iter().map(|g| g.1).sum::<f32>() - step * glyphs.len().saturating_sub(1) as f32;
    let mut left = if right { x - width } else { x };
    for (tex, w, h) in glyphs {
        out.push(Sprite { tex, tint, dst: [left, y, w, h], uv: [0.0, 0.0, 1.0, 1.0], angle: 0.0, mode: SpriteBlend::Normal });
        left += w - step;
    }
}

fn premul(rgb: [f32; 3], a: f32) -> [f32; 4] {
    [rgb[0] * a, rgb[1] * a, rgb[2] * a, a]
}

fn overtake_times(initial: usize, changes: &[(f32, usize)]) -> impl Iterator<Item = f32> + '_ {
    let mut previous = initial;
    changes.iter().filter_map(move |&(time, rank)| {
        let improved = rank < previous;
        previous = rank;
        improved.then_some(time)
    })
}

fn live_bg(since_overtake: f32) -> [u8; 4] {
    let p = (since_overtake / c::LIVE_FLASH_MS).clamp(0.0, 1.0);
    c::BG_LIVE.map(|rest| (255.0 + (f32::from(rest) - 255.0) * p) as u8)
}

pub fn draw(out: &mut Vec<Sprite>, skin: &GpuSkin, board: &Board) {
    let t = board.elapsed_ms;
    if board.locals.is_empty() || t < 0.0 {
        return;
    }
    let panel = (t / c::PANEL_FADE_MS).clamp(0.0, 1.0);
    let n = board.locals.len();
    let initial = live_index(board.locals, 0, board.player);
    let changes = &board.changes[..board.changes.partition_point(|(time, _)| *time <= t)];
    let live_now = changes.last().map_or(initial, |&(_, index)| index);
    let flash_since = overtake_times(initial, changes).last().map_or(f32::INFINITY, |time| t - time);
    let bg = skin.meta(&ElementKind::MenuButtonBackground).filter(|m| m.decoded);
    for id in 0..=n {
        let (y, alpha) = animated(n, initial, changes, id, t);
        let alpha = alpha * panel;
        if alpha <= 0.001 {
            continue;
        }
        let live = id == n;
        let (player, score, combo) = if live {
            (board.player, board.score, board.combo)
        } else {
            let row = &board.locals[id];
            (row.player.as_str(), row.score, row.combo)
        };
        let index = if live { live_now } else { id + usize::from(id >= live_now) };
        let top = y * UNIT;
        let colour = if live { live_bg(flash_since) } else { c::BG_OTHER };
        let bg_rgb = [colour[0], colour[1], colour[2]].map(|v| f32::from(v) / 255.0);
        let bg_tint = premul(bg_rgb, f32::from(colour[3]) / 255.0 * alpha);
        match bg {
            Some(m) => {
                let k = TEX * c::BG_SCALE / if m.is2x { 2.0 } else { 1.0 };
                let unit = TEX * c::BG_SCALE;
                out.push(Sprite {
                    tex: m.slot, tint: bg_tint,
                    dst: [-c::BG_ORIGIN.0 * unit, top - c::BG_ORIGIN.1 * unit, m.w as f32 * k, m.h as f32 * k],
                    uv: [0.0, 0.0, 1.0, 1.0], angle: 0.0, mode: SpriteBlend::Normal,
                });
            }
            None => out.push(Sprite {
                tex: SLOT_WHITE, tint: bg_tint, dst: [0.0, top - 20.0 * TEX * c::BG_SCALE, 230.0 * TEX * c::BG_SCALE, 42.0 * TEX * c::BG_SCALE],
                uv: [0.0, 0.0, 1.0, 1.0], angle: 0.0, mode: SpriteBlend::Normal,
            }),
        }
        if let Some(m) = skin.meta_dynamic(&name_texture(player)).filter(|m| m.decoded) {
            out.push(Sprite {
                tex: m.slot, tint: [alpha; 4],
                dst: [0.0, (y + c::NAME_Y) * UNIT, m.w as f32, m.h as f32],
                uv: [0.0, 0.0, 1.0, 1.0], angle: 0.0, mode: SpriteBlend::Normal,
            });
        }
        let score = crate::session::group_thousands(score);
        push_glyphs(out, skin, &score, c::SCORE_POS.0 * UNIT, (y + c::SCORE_POS.1) * UNIT,
            1.0, c::SCORE_OVERLAP, false, [alpha; 4]);
        let mut combo_text = crate::session::group_thousands(combo);
        if combo > 0 {
            combo_text.push('x');
        }
        push_glyphs(out, skin, &combo_text, c::COMBO_POS.0 * UNIT, (y + c::COMBO_POS.1) * UNIT,
            1.0, c::SCORE_OVERLAP, true, premul(c::COMBO_RGB, alpha));
        push_glyphs(out, skin, &(index + 1).to_string(), c::RANK_POS.0 * UNIT, (y + c::RANK_POS.1) * UNIT,
            c::RANK_SCALE, c::RANK_OVERLAP, true, [alpha * c::RANK_ALPHA; 4]);
    }
    // Overtaking: the live row's old spot bursts.
    for time in overtake_times(initial, changes) {
        let since = t - time;
        if since < c::EXPLOSION_1_MS {
            let (y, _) = animated(n, initial, changes, n, time);
            let mid = (y + c::EXPLOSION_Y) * UNIT;
            let (fade2, grow2) = c::EXPLOSION_2;
            for (n_tex, alpha, sx, sy) in [
                (2, 1.0 - since / fade2, 1.0 + 5.0 * out_quad(since / grow2), 1.0 + 0.2 * out_quad(since / grow2)),
                (1, 1.0 - since / c::EXPLOSION_1_MS, 1.0, 1.0 + 0.3 * out_quad(since / c::EXPLOSION_1_MS)),
            ] {
                let alpha = alpha.clamp(0.0, 1.0) * panel;
                if let Some(m) = skin.meta(&ElementKind::ScoreboardExplosion(n_tex)).filter(|m| m.decoded && alpha > 0.0) {
                    let k = TEX / if m.is2x { 2.0 } else { 1.0 };
                    let (w, h) = (m.w as f32 * k * sx, m.h as f32 * k * sy);
                    out.push(Sprite {
                        tex: m.slot, tint: [alpha; 4], dst: [0.0, mid - h / 2.0, w, h],
                        uv: [0.0, 0.0, 1.0, 1.0], angle: 0.0, mode: SpriteBlend::Additive,
                    });
                }
            }
        }
    }
    let hint = (1.0 - t / c::HINT_MS).clamp(0.0, 1.0) * panel;
    if let Some(m) = skin.meta_dynamic("__sb_hint").filter(|m| m.decoded && hint > 0.0) {
        out.push(Sprite {
            tex: m.slot, tint: [hint; 4], dst: [0.0, c::HINT_Y * UNIT - m.h as f32, m.w as f32, m.h as f32],
            uv: [0.0, 0.0, 1.0, 1.0], angle: 0.0, mode: SpriteBlend::Normal,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_scores_use_name_and_keep_recorded_rows_before_the_live_row() {
        let scores: Vec<SsScore> = serde_json::from_str(r#"[
            {"player":"Z", "score":101, "combo":1, "acc":100, "grade":0},
            {"player":"A", "score":100, "combo":2, "acc":100, "grade":0},
            {"player":"B", "score":100, "combo":3, "acc":100, "grade":0},
            {"player":"C", "score":100, "combo":4, "acc":100, "grade":0}
        ]"#).unwrap();
        assert_eq!(live_index(&scores, 100, "B"), 3);
        assert_eq!(live_index(&scores, 102, "Z"), 0);
        assert_eq!(live_index(&scores, 99, "A"), 4);
    }

    #[test]
    fn playing_replay_row_is_dropped_so_ranks_do_not_shift_and_a_lone_row_empties_the_board() {
        let scores: Vec<SsScore> = serde_json::from_str(r#"[
            {"player":"A", "score":300, "combo":1, "acc":100, "grade":0},
            {"player":"Me", "score":200, "combo":2, "acc":100, "grade":0, "current":true},
            {"player":"C", "score":100, "combo":3, "acc":100, "grade":0}
        ]"#).unwrap();
        // With the row a score of 150 ranks 3rd (index 2); without it, 2nd.
        assert_eq!(live_index(&scores, 150, "Me"), 2);
        let board = without_current(&scores);
        assert_eq!(board.iter().map(|s| s.player.as_str()).collect::<Vec<_>>(), ["A", "C"]);
        assert_eq!(live_index(&board, 150, "Me"), 1);
        // Only the replay's own row stored: nothing left, the board is hidden.
        assert!(without_current(&scores[1..2]).is_empty());
    }

    #[test]
    fn window_pins_first_place_and_follows_the_live_row() {
        // Port Avenue: six locals, live last (index 6) → ranks 1, 3, 4, 5, 6, 7 shown.
        let shown: Vec<usize> = (0..7).filter(|&i| layout(i, 6).1).map(|i| i + 1).collect();
        assert_eq!(shown, [1, 3, 4, 5, 6, 7]);
        // Live in the top six: no scrolling.
        let shown: Vec<usize> = (0..7).filter(|&i| layout(i, 2).1).map(|i| i + 1).collect();
        assert_eq!(shown, [1, 2, 3, 4, 5, 6]);
        let shown: Vec<usize> = (0..80).filter(|&i| layout(i, 79).1).map(|i| i + 1).collect();
        assert_eq!(shown, [1, 76, 77, 78, 79, 80]);
    }

    #[test]
    fn rows_slide_in_then_move_on_rank_changes() {
        let changes = [(1000.0, 2)];
        let row = |id, t| animated(3, 3, &changes, id, t);
        assert_eq!(row(3, 0.0), (0.0, 0.0));
        assert_eq!(row(3, 900.0), (c::ORIGIN_Y + 3.0 * c::PITCH, 1.0));
        // After passing the third local the live row heads to slot 2.
        assert_eq!(row(3, 1300.0).0, c::ORIGIN_Y + 2.25 * c::PITCH);
        assert_eq!(row(3, 2000.0).0, c::ORIGIN_Y + 2.0 * c::PITCH);
        assert_eq!(row(2, 2000.0).0, c::ORIGIN_Y + 3.0 * c::PITCH);
    }

    #[test]
    fn the_live_row_flashes_only_on_improvements_and_restarts_on_each_one() {
        let changes = [(1000.0, 4), (1100.0, 2), (1150.0, 3), (1200.0, 1)];
        assert_eq!(overtake_times(5, &changes).collect::<Vec<_>>(), [1000.0, 1100.0, 1200.0]);
        let bg_at = |now: f32| {
            let since = overtake_times(5, &changes).take_while(|&time| time <= now)
                .last().map_or(f32::INFINITY, |time| now - time);
            live_bg(since)
        };
        assert_eq!(bg_at(999.0), c::BG_LIVE);
        assert_eq!(bg_at(1000.0), [255; 4]);
        assert_eq!(bg_at(1150.0), [253, 253, 253, 216]);
        assert_eq!(bg_at(1200.0), [255; 4]);
        assert_eq!(bg_at(1300.0), [252, 252, 252, 177]);
        assert_eq!(bg_at(1400.0), c::BG_LIVE);
    }
}
