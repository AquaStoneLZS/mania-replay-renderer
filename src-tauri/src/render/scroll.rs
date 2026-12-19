//! Scroll speed recovery — PLAN D5.
//!
//! osu!stable embeds a scroll marker in every mania replay frame's **y**
//! field (constant during play; the same slot that carries cursor noise in
//! standard replays). Recovering the player's 1–40 scroll setting:
//!
//! `scroll = marker × bpm × rate / 100`
//!
//! — the marker is normalised by the chart's effective bpm and the replay
//! rate, so both must be multiplied back in (mania-hub public writeup
//! described the shape of this rule; verified here against two real
//! replays: He He He → 11.06719 × 253.0 / 100 = 28.00, DONUT HOLE (DT) →
//! 7.671957 × 252.0 × 1.5 / 100 = 29.00 — both land on exact integers).
//!
//! Limitation (see docs/dev/pitfalls §4 once filed): "effective bpm" is taken
//! as the FIRST uninherited timing point; multi-bpm maps may disagree.

use crate::osr;

/// The constant y marker of a replay: the most frequent non-zero y value
/// among gameplay frames (after the leading dummy cursor frames).
pub fn y_marker(replay: &osr::Replay) -> Option<f32> {
    let mut counts: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    let mut passed_intro = false;
    let mut t: i64 = 0;
    for f in &replay.frames {
        if f.delta_ms == -12345 {
            continue;
        }
        t += f.delta_ms as i64;
        if !passed_intro {
            if t < 3000 {
                continue;
            }
            passed_intro = true;
        }
        // Quantise to 1e-4 to make the mode robust against float noise.
        let key = (f.y * 10_000.0).round() as u64;
        if key > 0 {
            *counts.entry(key).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(k, _)| k as f32 / 10_000.0)
}

/// Recover the player's scroll setting (1–40). `bpm` is the chart's
/// effective bpm (60000 / first uninherited beat length).
pub fn scroll_setting(marker: f32, bpm: f32, rate: f32) -> Option<f32> {
    if marker <= 0.0 || bpm <= 0.0 || rate <= 0.0 {
        return None;
    }
    let scroll = marker * bpm * rate / 100.0;
    (1.0..=40.0).contains(&scroll).then_some(scroll)
}
