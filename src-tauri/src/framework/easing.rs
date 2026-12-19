//! Easing curves and transform interpolation, ported from osu-framework
//! (MIT): `osu.Framework/Graphics/Easing.cs`,
//! `osu.Framework/Graphics/Transforms/DefaultEasingFunction.cs`,
//! `osu.Framework/Utils/Interpolation.cs` (`ValueAt`) and
//! `osu.Framework/Graphics/Transforms/TransformCustom.cs` (`valueAt`).

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Easing {
    None,
    Out,
    In,
    InQuad,
    OutQuad,
    InOutQuad,
    InCubic,
    OutCubic,
    InOutCubic,
    InQuart,
    OutQuart,
    InOutQuart,
    InQuint,
    OutQuint,
    InOutQuint,
    InSine,
    OutSine,
    InOutSine,
    InExpo,
    OutExpo,
    InOutExpo,
    InCirc,
    OutCirc,
    InOutCirc,
    InElastic,
    OutElastic,
    OutElasticHalf,
    OutElasticQuarter,
    InOutElastic,
    InBack,
    OutBack,
    InOutBack,
    InBounce,
    OutBounce,
    InOutBounce,
    OutPow10,
}

const ELASTIC_CONST: f64 = 2.0 * PI / 0.3;
const ELASTIC_CONST2: f64 = 0.3 / 4.0;
const BACK_CONST: f64 = 1.70158;
const BACK_CONST2: f64 = BACK_CONST * 1.525;
const BOUNCE_CONST: f64 = 1.0 / 2.75;

/// 2^-10: keeps the expo curves starting at 0 and ending at 1.
fn expo_offset() -> f64 {
    2f64.powi(-10)
}

impl Easing {
    /// The eased progress for a linear progress `time` (usually 0..=1).
    pub fn apply(self, time: f64) -> f64 {
        let t = time;
        match self {
            Self::None => t,
            Self::In | Self::InQuad => t * t,
            Self::Out | Self::OutQuad => t * (2.0 - t),
            Self::InOutQuad => {
                if t < 0.5 { t * t * 2.0 } else { let t = t - 1.0; t * t * -2.0 + 1.0 }
            }
            Self::InCubic => t * t * t,
            Self::OutCubic => { let t = t - 1.0; t * t * t + 1.0 }
            Self::InOutCubic => {
                if t < 0.5 { t * t * t * 4.0 } else { let t = t - 1.0; t * t * t * 4.0 + 1.0 }
            }
            Self::InQuart => t * t * t * t,
            Self::OutQuart => { let t = t - 1.0; 1.0 - t * t * t * t }
            Self::InOutQuart => {
                if t < 0.5 { t * t * t * t * 8.0 } else { let t = t - 1.0; t * t * t * t * -8.0 + 1.0 }
            }
            Self::InQuint => t * t * t * t * t,
            Self::OutQuint => { let t = t - 1.0; t * t * t * t * t + 1.0 }
            Self::InOutQuint => {
                if t < 0.5 { t * t * t * t * t * 16.0 } else { let t = t - 1.0; t * t * t * t * t * 16.0 + 1.0 }
            }
            Self::InSine => 1.0 - (t * PI * 0.5).cos(),
            Self::OutSine => (t * PI * 0.5).sin(),
            Self::InOutSine => 0.5 - 0.5 * (PI * t).cos(),
            Self::InExpo => 2f64.powf(10.0 * (t - 1.0)) + expo_offset() * (t - 1.0),
            Self::OutExpo => -(2f64.powf(-10.0 * t)) + 1.0 + expo_offset() * t,
            Self::InOutExpo => {
                if t < 0.5 {
                    0.5 * (2f64.powf(20.0 * t - 10.0) + expo_offset() * (2.0 * t - 1.0))
                } else {
                    1.0 - 0.5 * (2f64.powf(-20.0 * t + 10.0) + expo_offset() * (-2.0 * t + 1.0))
                }
            }
            Self::InCirc => 1.0 - (1.0 - t * t).sqrt(),
            Self::OutCirc => { let t = t - 1.0; (1.0 - t * t).sqrt() }
            Self::InOutCirc => {
                let t = t * 2.0;
                if t < 1.0 { 0.5 - 0.5 * (1.0 - t * t).sqrt() } else { let t = t - 2.0; 0.5 * (1.0 - t * t).sqrt() + 0.5 }
            }
            Self::InElastic => {
                -(2f64.powf(-10.0 + 10.0 * t)) * ((1.0 - ELASTIC_CONST2 - t) * ELASTIC_CONST).sin()
                    + 2f64.powi(-11) * (1.0 - t)
            }
            Self::OutElastic => {
                2f64.powf(-10.0 * t) * ((t - ELASTIC_CONST2) * ELASTIC_CONST).sin() + 1.0 - 2f64.powi(-11) * t
            }
            Self::OutElasticHalf => {
                let offset = 2f64.powi(-10) * ((0.5 - ELASTIC_CONST2) * ELASTIC_CONST).sin();
                2f64.powf(-10.0 * t) * ((0.5 * t - ELASTIC_CONST2) * ELASTIC_CONST).sin() + 1.0 - offset * t
            }
            Self::OutElasticQuarter => {
                let offset = 2f64.powi(-10) * ((0.25 - ELASTIC_CONST2) * ELASTIC_CONST).sin();
                2f64.powf(-10.0 * t) * ((0.25 * t - ELASTIC_CONST2) * ELASTIC_CONST).sin() + 1.0 - offset * t
            }
            Self::InOutElastic => {
                let offset = 2f64.powi(-10) * ((1.0 - ELASTIC_CONST2 * 1.5) * ELASTIC_CONST / 1.5).sin();
                let t = t * 2.0;
                if t < 1.0 {
                    -0.5 * (2f64.powf(-10.0 + 10.0 * t) * ((1.0 - ELASTIC_CONST2 * 1.5 - t) * ELASTIC_CONST / 1.5).sin()
                        - offset * (1.0 - t))
                } else {
                    let t = t - 1.0;
                    0.5 * (2f64.powf(-10.0 * t) * ((t - ELASTIC_CONST2 * 1.5) * ELASTIC_CONST / 1.5).sin() - offset * t) + 1.0
                }
            }
            Self::InBack => t * t * ((BACK_CONST + 1.0) * t - BACK_CONST),
            Self::OutBack => { let t = t - 1.0; t * t * ((BACK_CONST + 1.0) * t + BACK_CONST) + 1.0 }
            Self::InOutBack => {
                let t = t * 2.0;
                if t < 1.0 {
                    0.5 * t * t * ((BACK_CONST2 + 1.0) * t - BACK_CONST2)
                } else {
                    let t = t - 2.0;
                    0.5 * (t * t * ((BACK_CONST2 + 1.0) * t + BACK_CONST2) + 2.0)
                }
            }
            Self::InBounce => 1.0 - Self::OutBounce.apply(1.0 - t),
            Self::OutBounce => {
                if t < BOUNCE_CONST {
                    7.5625 * t * t
                } else if t < 2.0 * BOUNCE_CONST {
                    let t = t - 1.5 * BOUNCE_CONST;
                    7.5625 * t * t + 0.75
                } else if t < 2.5 * BOUNCE_CONST {
                    let t = t - 2.25 * BOUNCE_CONST;
                    7.5625 * t * t + 0.9375
                } else {
                    let t = t - 2.625 * BOUNCE_CONST;
                    7.5625 * t * t + 0.984375
                }
            }
            Self::InOutBounce => {
                if t < 0.5 {
                    0.5 - 0.5 * Self::OutBounce.apply(1.0 - t * 2.0)
                } else {
                    Self::OutBounce.apply((t - 0.5) * 2.0) * 0.5 + 0.5
                }
            }
            Self::OutPow10 => { let t = t - 1.0; t * t.powi(10) + 1.0 }
        }
    }
}

/// A transform's value at `time`: the start value before it starts, the
/// end value from its end on, eased in between (`TransformCustom.valueAt`
/// over `Interpolation.ValueAt`).
pub fn value_at(time: f64, from: f64, to: f64, start: f64, end: f64, easing: Easing) -> f64 {
    if time < start {
        return from;
    }
    if time >= end {
        return to;
    }
    if from == to {
        return from;
    }
    let current = time - start;
    let duration = end - start;
    if current == 0.0 {
        return from;
    }
    if duration == 0.0 {
        return to;
    }
    from + easing.apply(current / duration) * (to - from)
}

#[cfg(test)]
mod tests {
    use super::{value_at, Easing, Easing::*};

    const ALL: [Easing; 36] = [
        None, Out, In, InQuad, OutQuad, InOutQuad, InCubic, OutCubic, InOutCubic, InQuart, OutQuart,
        InOutQuart, InQuint, OutQuint, InOutQuint, InSine, OutSine, InOutSine, InExpo, OutExpo,
        InOutExpo, InCirc, OutCirc, InOutCirc, InElastic, OutElastic, OutElasticHalf,
        OutElasticQuarter, InOutElastic, InBack, OutBack, InOutBack, InBounce, OutBounce,
        InOutBounce, OutPow10,
    ];

    #[test]
    fn every_curve_starts_at_zero_and_ends_at_one() {
        for easing in ALL {
            assert!(easing.apply(0.0).abs() < 1e-9, "{easing:?} at 0 = {}", easing.apply(0.0));
            assert!((easing.apply(1.0) - 1.0).abs() < 1e-9, "{easing:?} at 1 = {}", easing.apply(1.0));
        }
    }

    #[test]
    fn midpoints_match_the_framework_formulas() {
        assert_eq!(OutQuint.apply(0.5), 0.96875);
        assert_eq!(OutPow10.apply(0.5), 1.0 - 0.5f64.powi(11));
        assert!((OutBack.apply(0.5) - 1.0876975).abs() < 1e-12);
        assert_eq!(InOutQuad.apply(0.25), 0.125);
        assert_eq!(OutBounce.apply(0.2), 7.5625 * 0.2 * 0.2);
    }

    #[test]
    fn transforms_hold_their_ends_outside_the_window() {
        assert_eq!(value_at(-1.0, 2.0, 4.0, 0.0, 10.0, OutQuint), 2.0);
        assert_eq!(value_at(10.0, 2.0, 4.0, 0.0, 10.0, OutQuint), 4.0);
        assert_eq!(value_at(5.0, 2.0, 4.0, 0.0, 10.0, None), 3.0);
        assert_eq!(value_at(5.0, 2.0, 4.0, 5.0, 5.0, OutQuint), 4.0);
    }
}
