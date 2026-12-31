use crate::judge::{EventInner, GameplayEvent, ManiaJudge};

use super::{SLOT_WHITE, Sprite, SpriteBlend};

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    Colour,
    #[default]
    Error,
}

#[derive(Default)]
pub(crate) struct History {
    errors: Vec<ErrorMark>,
    grades: Vec<(f32, usize)>,
}

struct ErrorMark {
    time: f32,
    delta_ms: f32,
    offset: f32,
    from: f32,
    to: f32,
}

impl ErrorMark {
    fn arrow(&self, now: f32) -> f32 {
        let remaining = 1.0 - ((now - self.time) / 800.0).clamp(0.0, 1.0);
        self.to + (self.from - self.to) * remaining * remaining
    }
}

impl History {
    pub(crate) fn clear(&mut self) {
        self.errors.clear();
        self.grades.clear();
    }

    pub(crate) fn push(&mut self, event: &GameplayEvent, judge: &ManiaJudge, rate: f32) {
        if let Some(grade) = judge.judgement_of_event(event) {
            self.grades.push((event.time, grade));
        }
        let delta = match event.inner {
            EventInner::Hit { delta, missed: false, .. }
            | EventInner::Hold { delta, missed: false, dropped_before: false, .. } => delta,
            EventInner::Release {
                release_delta, held: false, dropped: false, missed_head: false, ..
            } => release_delta,
            _ => return,
        };
        let limit = judge.score_meter_windows()[2].max(1.0);
        let offset = (delta * rate / limit).clamp(-1.0, 1.0);
        let (from, last) = self.errors.last().map_or((0.0, 0.0), |mark| {
            (mark.arrow(event.time), mark.to)
        });
        self.errors.push(ErrorMark { time: event.time, delta_ms: delta, offset, from, to: last * 0.8 + offset * 0.2 });
    }

    // Event times follow the chart. Judgement errors already use real milliseconds.
    pub(super) fn recent_errors(&self, now: f32, rate: f32) -> impl Iterator<Item = (f32, f32)> + '_ {
        let start = self.errors.partition_point(|m| m.time <= now - 1000.0 * rate);
        self.errors[start..].iter().take_while(move |m| m.time <= now)
            .map(move |m| ((now - m.time) / rate, m.delta_ms))
    }

    /// Draws the bottom meter. Geometry and blending follow the original
    /// client's meter (stable 实机行为); `arrow` is its built-in arrow
    /// texture when the stable install provides one.
    pub(crate) fn draw(
        &self, out: &mut Vec<Sprite>, mode: Mode, size: f32, now: f32, judge: &ManiaJudge,
        arrow: Option<ArrowTexture>, canvas_width: f32,
    ) {
        let centre = canvas_width / 2.0;
        const UNIT: f32 = 1080.0 / 480.0;
        if mode == Mode::Colour {
            let end = self.grades.partition_point(|(t, _)| *t <= now);
            let Some(&(time, _)) = self.grades.get(end.wrapping_sub(1)) else { return };
            let fade = idle_fade(now - time);
            if fade <= 0.0 { return; }
            let width = (canvas_width / 3.0 * size).min(canvas_width - 70.0);
            let cell = 9.0 * UNIT * size;
            let slots = (width / (cell + UNIT)).floor().max(2.0) as usize;
            let step = (width - cell) / (slots - 1) as f32;
            let left = centre - width / 2.0;
            let top = 1080.0 - cell;
            rect(out, [left, top - UNIT, width, cell + UNIT], [0, 0, 0], 0.6 * fade, SpriteBlend::Normal);
            let start = end.saturating_sub(slots);
            let colours = [[255, 133, 0], [255, 209, 55], [121, 208, 32], [31, 104, 198], [109, 120, 135], [255, 9, 9]];
            for slot in 0..slots {
                let index = start + (slot + slots - start % slots) % slots;
                // Every judgement dims all cells by 0.08 before the newest cell
                // is set to full alpha; a never-written cell stays black.
                let (rgb, newer) = match self.grades.get(index).filter(|_| index < end) {
                    Some(&(_, grade)) => (colours[grade.min(5)], end - 1 - index),
                    None => ([0, 0, 0], end),
                };
                let alpha = (1.0 - 0.08 * newer as f32).clamp(0.0, 1.0);
                rect(out, [left + slot as f32 * step, top, cell, cell], rgb, alpha * fade, SpriteBlend::Normal);
            }
        }
        if mode != Mode::Error {
            return;
        }
        let end = self.errors.partition_point(|mark| mark.time <= now);
        let Some(last) = self.errors.get(end.wrapping_sub(1)) else { return };
        let fade = idle_fade(now - last.time);
        if fade <= 0.0 { return; }
        let [blue, green, limit] = judge.score_meter_windows();
        let half = (limit * UNIT * size / 2.0).min(centre - 45.0);
        let y = 1080.0 - 6.0 * UNIT * size;
        let bar_half_height = 1.5 * UNIT * size;
        let blue_frac = blue / limit;
        let green_frac = green / limit;
        let colours = [[218, 174, 70], [87, 227, 19], [50, 188, 231]];
        let tall = 12.0 * UNIT * size;
        // Layers, bottom to top: background, bands, centre line, arrow, ticks.
        rect(out, [centre - half, y - tall / 2.0, half * 2.0, tall], [0, 0, 0], 0.6 * fade, SpriteBlend::Normal);
        for (fraction, rgb) in [1.0, green_frac, blue_frac].into_iter().zip(colours) {
            let w = half * fraction;
            rect(out, [centre - w, y - bar_half_height, 2.0 * w, 2.0 * bar_half_height], rgb, fade, SpriteBlend::Normal);
        }
        let line = 1.5 * UNIT;
        rect(out, [centre - line / 2.0, y - tall / 2.0, line, tall], [255; 3], fade, SpriteBlend::Normal);
        let arrow_x = centre + last.arrow(now) * half;
        let arrow_bottom = y - 3.0 * UNIT;
        // Textures are authored for a 768-high canvas.
        let k = 0.6 * size * 1080.0 / 768.0;
        match arrow {
            Some(texture) => {
                let (w, h) = (texture.w * k, texture.h * k);
                out.push(Sprite {
                    tex: texture.slot,
                    dst: [arrow_x - w / 2.0, arrow_bottom - h, w, h],
                    tint: [fade; 4],
                    uv: [0.0, 0.0, 1.0, 1.0],
                    angle: 0.0,
                    mode: SpriteBlend::Normal,
                });
            }
            None => {
                // Stand-in for the 17×8 built-in arrow: a downward triangle.
                let rows = 8;
                for row in 0..rows {
                    let width = 17.0 * k * (rows - row) as f32 / rows as f32;
                    let top = arrow_bottom - (rows - row) as f32 * k;
                    rect(out, [arrow_x - width / 2.0, top, width, k], [255; 3], fade, SpriteBlend::Normal);
                }
            }
        }
        let tick = 1.875 * UNIT;
        let start = self.errors[..end].partition_point(|mark| mark.time <= now - 10_000.0);
        for mark in &self.errors[start..end] {
            let abs = mark.offset.abs();
            let rgb = if abs < blue_frac { colours[2] } else if abs < green_frac { colours[1] } else { colours[0] };
            let alpha = 0.4 * (1.0 - (now - mark.time) / 10_000.0) * fade;
            rect(out, [centre + mark.offset * half - tick / 2.0, y - tall / 2.0, tick, tall], rgb, alpha, SpriteBlend::Additive);
        }
    }
}

/// The built-in arrow texture: slot plus size in 768-high base pixels
/// (`@2x` already halved).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ArrowTexture {
    pub slot: u32,
    pub w: f32,
    pub h: f32,
}

fn idle_fade(age: f32) -> f32 {
    (1.0 - (age - 4_000.0).max(0.0) / 416.67).max(0.0)
}

pub(super) fn rect(out: &mut Vec<Sprite>, dst: [f32; 4], rgb: [u8; 3], alpha: f32, mode: SpriteBlend) {
    let [r, g, b] = rgb.map(|c| f32::from(c) * alpha / 255.0);
    out.push(Sprite {
        tex: SLOT_WHITE,
        dst,
        tint: [r, g, b, alpha],
        uv: [0.0, 0.0, 1.0, 1.0],
        angle: 0.0,
        mode,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::judge::WindowMode;

    const UNIT: f32 = 1080.0 / 480.0;

    fn judge() -> ManiaJudge {
        ManiaJudge::create(8.0, WindowMode::NoMod).unwrap()
    }

    fn mark(time: f32, offset: f32) -> ErrorMark {
        ErrorMark { time, delta_ms: 0.0, offset, from: 0.0, to: offset * 0.2 }
    }

    #[test]
    fn tosu_uses_real_age_and_preserves_the_signed_error() {
        let mut history = History::default();
        history.errors = [0.0, 750.0, 1500.0, 1550.0].map(|time| ErrorMark {
            delta_ms: -23.0, ..mark(time, 0.0)
        }).into();
        assert_eq!(history.recent_errors(1500.0, 1.5).collect::<Vec<_>>(),
            [(500.0, -23.0), (0.0, -23.0)]);
        assert_eq!(history.recent_errors(1500.0, 0.75).collect::<Vec<_>>(), [(0.0, -23.0)]);
        history.clear();
        assert_eq!(history.recent_errors(1500.0, 1.0).count(), 0);
    }

    #[test]
    fn colour_cells_dim_by_eight_percent_per_later_judgement() {
        let history = History { errors: Vec::new(), grades: (0..60).map(|i| (i as f32, 1)).collect() };
        let mut out = Vec::new();
        history.draw(&mut out, Mode::Colour, 1.0, 59.5, &judge(), None, 1920.0);
        // Background first, then one sprite per cell.
        let width = 1920.0 / 3.0;
        assert_eq!(out[0].dst[0], 960.0 - width / 2.0);
        assert_eq!(out[0].dst[2], width);
        assert!((out[0].tint[3] - 0.6).abs() < 1e-6);
        let cells = &out[1..];
        let alphas: Vec<f32> = cells.iter().map(|s| s.tint[3]).collect();
        // Judgement 59 is the newest: its cell is fully lit; the cell holding
        // judgement 59 - m shows 1 - 0.08 m, clamped at 0.
        assert!((alphas.iter().cloned().fold(0.0, f32::max) - 1.0).abs() < 1e-6);
        let mut sorted = alphas.clone();
        sorted.sort_by(|a, b| b.partial_cmp(a).unwrap());
        for (m, alpha) in sorted.iter().take(13).enumerate() {
            assert!((alpha - (1.0 - 0.08 * m as f32)).abs() < 1e-5, "m={m} alpha={alpha}");
        }
        assert!(sorted.iter().skip(13).all(|a| *a == 0.0));
    }

    #[test]
    fn colour_never_written_cells_are_black_and_dimmed_by_every_judgement() {
        let history = History { errors: Vec::new(), grades: vec![(0.0, 0), (1.0, 5)] };
        let mut out = Vec::new();
        history.draw(&mut out, Mode::Colour, 1.0, 1.5, &judge(), None, 1920.0);
        let cells = &out[1..];
        let black: Vec<_> = cells.iter().filter(|s| s.tint[..3] == [0.0, 0.0, 0.0]).collect();
        assert_eq!(black.len(), cells.len() - 2);
        assert!(black.iter().all(|s| (s.tint[3] - 0.84).abs() < 1e-6));
        let alphas: Vec<f32> = cells.iter().take(2).map(|s| s.tint[3]).collect();
        assert!((alphas[0] - 0.92).abs() < 1e-6 && (alphas[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn error_meter_geometry_layers_and_blending() {
        let history = History { errors: vec![mark(0.0, 0.5)], grades: Vec::new() };
        let mut out = Vec::new();
        let arrow = ArrowTexture { slot: 7, w: 17.0, h: 8.0 };
        history.draw(&mut out, Mode::Error, 1.0, 100.0, &judge(), Some(arrow), 1920.0);
        // background, 3 bands, centre line, arrow, 1 tick
        assert_eq!(out.len(), 7);
        let tall = 12.0 * UNIT;
        let y = 1080.0 - 6.0 * UNIT;
        let bg = &out[0];
        assert!((bg.tint[3] - 0.6).abs() < 1e-6);
        assert!((bg.dst[3] - tall).abs() < 1e-4);
        assert!((bg.dst[1] + tall / 2.0 - y).abs() < 1e-4);
        let line = &out[4];
        assert!((line.dst[2] - 1.5 * UNIT).abs() < 1e-4 && (line.dst[3] - tall).abs() < 1e-4);
        let arrow_sprite = &out[5];
        assert_eq!(arrow_sprite.tex, 7);
        let k = 0.6 * 1080.0 / 768.0;
        assert!((arrow_sprite.dst[3] - 8.0 * k).abs() < 1e-4);
        assert!((arrow_sprite.dst[1] + arrow_sprite.dst[3] - (y - 3.0 * UNIT)).abs() < 1e-4);
        let tick = &out[6];
        assert_eq!(tick.mode, SpriteBlend::Additive);
        assert!((tick.dst[2] - 1.875 * UNIT).abs() < 1e-4 && (tick.dst[3] - tall).abs() < 1e-4);
        assert!(out[..6].iter().all(|s| s.mode == SpriteBlend::Normal));
    }

    #[test]
    fn error_meter_without_texture_draws_a_downward_triangle() {
        let history = History { errors: vec![mark(0.0, 0.0)], grades: Vec::new() };
        let mut out = Vec::new();
        history.draw(&mut out, Mode::Error, 1.0, 100.0, &judge(), None, 1920.0);
        // background, 3 bands, line, 8 triangle rows, 1 tick
        assert_eq!(out.len(), 14);
        let rows = &out[5..13];
        assert!(rows.windows(2).all(|pair| pair[0].dst[2] > pair[1].dst[2] && pair[0].dst[1] < pair[1].dst[1]));
    }
}
