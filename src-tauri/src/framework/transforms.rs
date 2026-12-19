//! One property driven by transforms, evaluated at any time without frame
//! history (osu-framework `TargetGroupingTransformTracker`, MIT):
//! - adding a transform drops the ones that start after it (`AddTransform`);
//! - the last transform that has started decides the value; it reads its
//!   start value from the earlier transforms evaluated at its own start
//!   time (`UpdateTransforms`: `u.Apply(t.StartTime)` before
//!   `ReadIntoStartValue`).
//!
//! Values interpolate as osu-framework `Interpolation.ValueAt` does for
//! their type (`osu.Framework/Utils/Interpolation.cs`).

use super::easing::Easing;

/// A value a transform can drive.
pub trait Lerp: Copy + PartialEq {
    /// The value at eased progress `t` (unclamped, as the easing gives it).
    fn lerp(from: Self, to: Self, t: f64) -> Self;
}

impl Lerp for f32 {
    fn lerp(from: f32, to: f32, t: f64) -> f32 {
        (f64::from(from) + t * (f64::from(to) - f64::from(from))) as f32
    }
}

impl Lerp for [f32; 2] {
    fn lerp(from: [f32; 2], to: [f32; 2], t: f64) -> [f32; 2] {
        [f32::lerp(from[0], to[0], t), f32::lerp(from[1], to[1], t)]
    }
}

/// A straight sRGB colour, interpolated in linear light with the progress
/// clamped to 0..=1 (`ValueAt(Color4)`: `ToLinear`, lerp, `ToSRGB`; alpha
/// stays linear).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub [f32; 4]);

/// osu-framework `Color4Extensions.GAMMA`.
const GAMMA: f32 = 2.4;

pub fn to_linear(c: f32) -> f32 {
    if c == 1.0 {
        return 1.0;
    }
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(GAMMA) }
}

pub fn to_srgb(c: f32) -> f32 {
    if c == 1.0 {
        return 1.0;
    }
    if c < 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1.0 / GAMMA) - 0.055 }
}

impl Lerp for Rgba {
    fn lerp(from: Rgba, to: Rgba, t: f64) -> Rgba {
        let t = (t as f32).clamp(0.0, 1.0);
        let (a, b) = (from.0, to.0);
        let mix = |i: usize| {
            let (x, y) = (to_linear(a[i]), to_linear(b[i]));
            to_srgb(x + t * (y - x))
        };
        Rgba([mix(0), mix(1), mix(2), a[3] + t * (b[3] - a[3])])
    }
}

/// `Interpolation.ValueAt(float, Color4, Color4, 0, 1)`: a fixed mix.
pub fn mix(from: [f32; 4], to: [f32; 4], t: f32) -> [f32; 4] {
    Rgba::lerp(Rgba(from), Rgba(to), f64::from(t)).0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform<T> {
    pub start: f64,
    pub duration: f64,
    pub to: T,
    pub easing: Easing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track<T: Lerp = f32> {
    initial: T,
    transforms: Vec<Transform<T>>,
}

/// `TransformCustom.valueAt` for any value: the edges as in
/// [`value_at`], the type's interpolation in between.
fn transform_value<T: Lerp>(time: f64, from: T, to: T, start: f64, end: f64, easing: Easing) -> T {
    if time < start {
        return from;
    }
    if time >= end {
        return to;
    }
    if from == to {
        return from;
    }
    let (current, duration) = (time - start, end - start);
    if current == 0.0 {
        return from;
    }
    if duration == 0.0 {
        return to;
    }
    T::lerp(from, to, easing.apply(current / duration))
}

impl<T: Lerp> Track<T> {
    pub fn new(initial: T) -> Self {
        Track { initial, transforms: Vec::new() }
    }

    /// `TransformTo(to, duration, easing)` issued at `start`.
    pub fn push(&mut self, start: f64, duration: f64, to: T, easing: Easing) {
        self.transforms.retain(|t| t.start <= start);
        self.transforms.push(Transform { start, duration, to, easing });
    }

    /// A sequence step chained with `Then()`: starts where the last ends.
    pub fn then(&mut self, duration: f64, to: T, easing: Easing) {
        let start = self.end();
        self.push(start, duration, to, easing);
    }

    /// `Then().Delay(delay)` followed by a step.
    pub fn then_after(&mut self, delay: f64, duration: f64, to: T, easing: Easing) {
        let start = self.end() + delay;
        self.push(start, duration, to, easing);
    }

    /// When the last transform ends (0 without any).
    pub fn end(&self) -> f64 {
        self.transforms.last().map_or(0.0, |t| t.start + t.duration)
    }

    pub fn value(&self, time: f64) -> T {
        let last = self.transforms.partition_point(|t| t.start <= time);
        self.value_with(last, time)
    }

    /// The value at `time` from the first `count` transforms.
    fn value_with(&self, count: usize, time: f64) -> T {
        let Some(t) = self.transforms[..count].iter().rposition(|t| t.start <= time) else {
            return self.initial;
        };
        let tr = self.transforms[t];
        let from = self.value_with(t, tr.start);
        transform_value(time, from, tr.to, tr.start, tr.start + tr.duration, tr.easing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_transforms_read_their_start_from_earlier_ones() {
        // DefaultColumnBackground: press at 0, release at 25.
        let mut t = Track::new(0.0f32);
        t.push(0.0, 50.0, 1.0, Easing::None);
        t.then(250.0, 0.5, Easing::None);
        assert_eq!(t.value(25.0), 0.5);
        t.push(25.0, 250.0, 0.0, Easing::None);
        // The pending 0.5 step starts after the release and is dropped.
        assert_eq!(t.transforms.len(), 2);
        assert_eq!(t.value(25.0), 0.5);
        assert_eq!(t.value(150.0), 0.25);
        assert_eq!(t.value(400.0), 0.0);
        assert_eq!(t.value(-1.0), 0.0);
    }

    #[test]
    fn an_uninterrupted_sequence_runs_to_its_end() {
        let mut t = Track::new(0.0f32);
        t.push(100.0, 50.0, 1.0, Easing::None);
        t.then(250.0, 0.5, Easing::None);
        assert_eq!(t.value(150.0), 1.0);
        assert_eq!(t.value(275.0), 0.75);
        assert_eq!(t.value(1000.0), 0.5);
    }

    #[test]
    fn colours_mix_in_linear_light() {
        // Half way from black to white is linear 0.5, not sRGB 0.5.
        let grey = mix([0.0, 0.0, 0.0, 0.0], [1.0; 4], 0.5);
        assert!((grey[0] - 0.7353569).abs() < 1e-5);
        assert_eq!(grey[3], 0.5);
    }
}
