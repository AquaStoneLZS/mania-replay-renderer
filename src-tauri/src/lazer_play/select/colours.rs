//! Song select colours: the overlay colour provider and `OsuColour`'s star
//! and status colours.

use crate::framework::transforms::mix;
use super::spec::status;

pub type Colour = [f32; 4];

pub const WHITE: Colour = [1.0, 1.0, 1.0, 1.0];
pub const BLACK: Colour = [0.0, 0.0, 0.0, 1.0];

pub const fn hex(rgb: u32) -> Colour {
    [
        ((rgb >> 16) & 0xFF) as f32 / 255.0,
        ((rgb >> 8) & 0xFF) as f32 / 255.0,
        (rgb & 0xFF) as f32 / 255.0,
        1.0,
    ]
}

pub fn opacity(c: Colour, alpha: f32) -> Colour {
    [c[0], c[1], c[2], alpha]
}

/// osu-framework `Color4Extensions.Darken`.
pub fn darken(c: Colour, amount: f32) -> Colour {
    let scalar = (1.0 + amount).max(1.0);
    [c[0] / scalar, c[1] / scalar, c[2] / scalar, c[3]]
}

/// osu-framework `Colour4.FromHSL`.
pub fn from_hsl(h: f32, s: f32, l: f32) -> Colour {
    if s == 0.0 {
        return [l, l, l, 1.0];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let channel = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0), 1.0]
}

/// Lazer source: osu.Game/Overlays/OverlayColourProvider.cs, with
/// `OverlayColourScheme.Blue` (hue 200) as `SongSelect` caches it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Provider {
    pub hue: f32,
}

pub const BLUE_SCHEME: Provider = Provider { hue: 200.0 };

impl Provider {
    fn colour(&self, saturation: f32, lightness: f32) -> Colour {
        from_hsl(self.hue / 360.0, saturation, lightness)
    }
    pub fn highlight1(&self) -> Colour { self.colour(1.0, 0.7) }
    pub fn colour0(&self) -> Colour { self.colour(1.0, 0.8) }
    pub fn content1(&self) -> Colour { self.colour(0.4, 1.0) }
    pub fn content2(&self) -> Colour { self.colour(0.4, 0.9) }
    pub fn light1(&self) -> Colour { self.colour(0.4, 0.8) }
    pub fn light2(&self) -> Colour { self.colour(0.4, 0.75) }
    pub fn background1(&self) -> Colour { self.colour(0.1, 0.4) }
    pub fn background2(&self) -> Colour { self.colour(0.1, 0.3) }
    pub fn background3(&self) -> Colour { self.colour(0.1, 0.25) }
    pub fn background4(&self) -> Colour { self.colour(0.1, 0.2) }
    pub fn background5(&self) -> Colour { self.colour(0.1, 0.15) }
    pub fn background6(&self) -> Colour { self.colour(0.1, 0.1) }
}

/// `OsuColour.STAR_DIFFICULTY_SPECTRUM`.
pub(super) const STAR_SPECTRUM: [(f32, u32); 13] = [
    (0.1, 0xaaaaaa), (0.1, 0x4290fb), (1.25, 0x4fc0ff), (2.0, 0x4fffd5), (2.5, 0x7cff4f), (3.3, 0xf6f05c),
    (4.2, 0xff8068), (4.9, 0xff4e6f), (5.8, 0xc645b8), (6.7, 0x6563de), (7.7, 0x18158e), (9.0, 0x000000),
    (10.0, 0x000000),
];

/// `OsuColour.STAR_DIFFICULTY_TEXT_SPECTRUM`.
const STAR_TEXT_SPECTRUM: [(f32, u32); 5] =
    [(9.0, 0xf6f05c), (9.9, 0xff8068), (10.6, 0xff4e6f), (11.5, 0xc645b8), (12.4, 0x6563de)];

pub const STAR_DEFINED_COLOUR_CUTOFF: f64 = 6.5;
const STAR_TEXT_GRADIENT_CUTOFF: f64 = 9.0;
pub const ORANGE1: Colour = hex(0xffd966);
pub const BLUE: Colour = hex(0x66ccff);
pub const GRAY5: Colour = hex(0x555555);
pub const RED1: Colour = hex(0xff6666);
pub const LIME1: Colour = hex(0xb2ff66);

/// Lazer source: osu.Game/Utils/ColourUtils.cs `SampleFromLinearGradient`
/// (osu-framework's linear-light `Interpolation.ValueAt`).
fn sample(gradient: &[(f32, u32)], point: f32) -> Colour {
    if point < gradient[0].0 {
        return hex(gradient[0].1);
    }
    for pair in gradient.windows(2) {
        let ((p0, c0), (p1, c1)) = (pair[0], pair[1]);
        if point >= p1 {
            continue;
        }
        return mix(hex(c0), hex(c1), (point - p0) / (p1 - p0));
    }
    hex(gradient[gradient.len() - 1].1)
}

/// .NET `Math.Round(x, 2, MidpointRounding.AwayFromZero)` then `(float)`.
fn round2(x: f64) -> f32 {
    ((x * 100.0).round() / 100.0) as f32
}

/// `OsuColour.ForStarDifficulty`.
pub fn for_star_difficulty(stars: f64) -> Colour {
    sample(&STAR_SPECTRUM, round2(stars))
}

/// `OsuColour.ForStarDifficultyText`.
pub fn for_star_difficulty_text(stars: f64) -> Colour {
    if stars < STAR_DEFINED_COLOUR_CUTOFF {
        return [0.0, 0.0, 0.0, 0.75];
    }
    if stars < STAR_TEXT_GRADIENT_CUTOFF {
        return ORANGE1;
    }
    sample(&STAR_TEXT_SPECTRUM, round2(stars))
}

/// `OsuColour.ForBeatmapSetOnlineStatus` (`Color4.RosyBrown`,
/// `Color4.OrangeRed`, `Color4.Black` for the named ones).
pub fn for_status(s: i64) -> Option<Colour> {
    Some(match s {
        status::NONE => hex(0xbc8f8f),
        status::LOCALLY_MODIFIED => hex(0xff4500),
        status::RANKED | status::APPROVED => hex(0xb3ff66),
        status::LOVED => hex(0xff66ab),
        status::QUALIFIED => hex(0x66ccff),
        status::PENDING => hex(0xffd966),
        status::WIP => hex(0xff9966),
        status::GRAVEYARD => BLACK,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blue_scheme_matches_lazer_hsl() {
        let h = BLUE_SCHEME.highlight1();
        // HSL(200°, 100 %, 70 %) = #66ccff.
        for (a, b) in h.iter().zip(hex(0x66ccff)) {
            assert!((a - b).abs() < 1e-6);
        }
        assert_eq!(darken([0.6, 0.4, 0.2, 1.0], 1.0), [0.3, 0.2, 0.1, 1.0]);
    }

    #[test]
    fn star_colours_follow_the_spectrum_and_cutoffs() {
        assert_eq!(for_star_difficulty(0.0), hex(0xaaaaaa));
        assert_eq!(for_star_difficulty(2.0), hex(0x4fffd5));
        assert_eq!(for_star_difficulty(12.0), BLACK);
        assert_eq!(for_star_difficulty_text(4.53), [0.0, 0.0, 0.0, 0.75]);
        assert_eq!(for_star_difficulty_text(7.0), ORANGE1);
        assert_eq!(for_status(status::GRAVEYARD), Some(BLACK));
    }
}
