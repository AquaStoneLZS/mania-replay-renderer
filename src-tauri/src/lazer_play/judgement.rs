//! Judgement texts and hit explosions, driven by the judge's results.
//!
//! Ported from lazer (MIT, tag `2026.1117.0-lazer`):
//! - `osu.Game.Rulesets.Mania/UI/Stage.cs` (`OnNewResult`): only the latest
//!   judgement shows; `UI/DrawableManiaJudgement.cs` covers the
//!   hit-position-padded area;
//! - `osu.Game/Rulesets/Judgements/DrawableJudgement.cs`: the animation
//!   starts at the result's time and lives until the piece's own last
//!   transform ends (`LatestTransformEndTime`, children not counted);
//! - `UI/Column.cs` (`OnNewResult`): an explosion for every hit result,
//!   `UI/PoolableHitExplosion.cs`: each lives 200 ms.
//!
//! lazer's unseeded `RNG` calls (judgement tilt, explosion angles, ring
//! directions) are seeded here by the result's time and column, so any
//! frame renders alone with the same distribution.

use super::stage::Layout;
use crate::gpu::quad::Affine;

/// One displayed result: chart ms, column, and its `HitResult` as an index
/// worst first (0 Miss, 1 Meh, 2 Ok, 3 Good, 4 Great, 5 Perfect).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LazerResult {
    pub time: f64,
    pub column: usize,
    pub result: usize,
}

pub const MISS: usize = 0;
pub const GREAT: usize = 4;

impl LazerResult {
    pub fn is_hit(&self) -> bool {
        self.result != MISS
    }

    /// A seed for this result's random draws.
    pub fn seed(&self, salt: u64) -> u64 {
        self.time.to_bits() ^ (self.column as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt.wrapping_mul(0xD1B5_4A32_D192_ED03)
    }
}

/// `PoolableHitExplosion.DURATION`.
pub const EXPLOSION_DURATION: f64 = 200.0;

/// `HitResult.GetDescription()`, upper-cased (`TextJudgementPiece`).
pub const TEXTS: [&str; 6] = ["MISS", "MEH", "OK", "GOOD", "GREAT", "PERFECT"];

/// `OsuColour.ForHitResult`.
pub fn colour(result: usize) -> [f32; 4] {
    let hex = match result {
        MISS => 0xed1121,
        1 => 0xffcc22,
        2 => 0x88b300,
        3 => 0xb3d944,
        GREAT => 0x66ccff,
        _ => 0x99eeff,
    };
    [((hex >> 16) & 0xff) as f32 / 255.0, ((hex >> 8) & 0xff) as f32 / 255.0, (hex & 0xff) as f32 / 255.0, 1.0]
}

/// A uniform draw in `lo..hi` (`RNG.NextSingle(lo, hi)`), from splitmix64.
pub fn random(seed: u64, lo: f32, hi: f32) -> f32 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let unit = (z >> 40) as f32 / (1u64 << 24) as f32;
    lo + unit * (hi - lo)
}

/// Screen px affine for a drawable centred at the stage-local point
/// `(x, y)`, translated by `offset` (playfield units, screen axes),
/// rotated by `degrees` (clockwise) and scaled by `scale`. The stage's
/// up-scroll mirror moves the point but does not flip the drawable.
pub fn placed(l: &Layout, (x, y): (f32, f32), offset: [f32; 2], degrees: f32, scale: [f32; 2]) -> Affine {
    let (sx, sy) = l.to_screen().apply(x, y);
    let s = l.scale;
    let (sin, cos) = degrees.to_radians().sin_cos();
    Affine {
        a: s * cos * scale[0],
        b: s * sin * scale[0],
        c: -s * sin * scale[1],
        d: s * cos * scale[1],
        tx: sx + offset[0] * s,
        ty: sy + offset[1] * s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_are_uniform_and_repeatable() {
        let r = LazerResult { time: 1234.5, column: 2, result: 5 };
        let a = random(r.seed(1), -15.0, 15.0);
        assert_eq!(a, random(r.seed(1), -15.0, 15.0));
        assert_ne!(a, random(r.seed(2), -15.0, 15.0));
        let mean = (0..10000).map(|i| random(i, 0.0, 1.0)).sum::<f32>() / 10000.0;
        assert!((mean - 0.5).abs() < 0.01);
    }
}
