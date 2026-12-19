//! The mania stage's geometry and a small drawing context.
//!
//! Layout ported from lazer (MIT, tag `2026.1117.0-lazer`):
//! `osu.Game.Rulesets.Mania/UI/ManiaPlayfieldAdjustmentContainer.cs` (a
//! 1024×768 `DrawSizePreservingFillContainer`, osu-framework
//! `DrawSizePreservingFillContainer.cs`, strategy Minimum),
//! `UI/Stage.cs` (centred, padded, column flow masked),
//! `UI/ColumnFlow.cs` (widths and spacing as margins),
//! `UI/Components/HitPositionPaddedContainer.cs` and
//! `UI/Components/ColumnHitObjectArea.cs` (the hit position padding).
//!
//! Stage-local space: x from the stage's left edge, y from the top of the
//! padded inner area, in playfield units (768 tall).

use super::spec::StageSpec;
use crate::gpu::quad::{edge_effect, Affine, Container, EdgeEffect, Quad};
use crate::gpu::SpriteBlend;

/// `ManiaPlayfieldAdjustmentContainer` target draw size.
const TARGET: (f32, f32) = (1024.0, 768.0);

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Screen px per playfield unit.
    pub scale: f32,
    /// Stage left edge in playfield units.
    pub stage_x: f32,
    /// Inner area top (the top padding) in playfield units.
    pub top: f32,
    /// Inner area height.
    pub height: f32,
    pub width: f32,
    /// Each column's left edge and width, stage-local.
    pub columns: Vec<(f32, f32)>,
    pub hit_position: f32,
    pub up: bool,
}

impl Layout {
    pub fn new(spec: &StageSpec, canvas: (f32, f32), up: bool) -> Self {
        let scale = (canvas.0 / TARGET.0).min(canvas.1 / TARGET.1);
        let (content_w, content_h) = (canvas.0 / scale, canvas.1 / scale);
        let mut x = 0.0;
        let mut columns = Vec::with_capacity(spec.columns.len());
        for c in &spec.columns {
            x += c.left_spacing;
            columns.push((x, c.width));
            x += c.width + c.right_spacing;
        }
        Layout {
            scale,
            stage_x: (content_w - x) / 2.0,
            top: spec.padding_top,
            height: content_h - spec.padding_top - spec.padding_bottom,
            width: x,
            columns,
            hit_position: spec.hit_position,
            up,
        }
    }

    /// Stage-local → screen px. Scrolling up mirrors the inner area: every
    /// direction-dependent anchor in lazer's mania pieces flips with the
    /// direction, so pieces are laid out for scrolling down only.
    pub fn to_screen(&self) -> Affine {
        let s = self.scale;
        let base = Affine { a: s, b: 0.0, c: 0.0, d: s, tx: self.stage_x * s, ty: self.top * s };
        if self.up {
            base.compose(&Affine { a: 1.0, b: 0.0, c: 0.0, d: -1.0, tx: 0.0, ty: self.height })
        } else {
            base
        }
    }

    /// The scroll length: the inner height less the hit position.
    pub fn scroll_length(&self) -> f32 {
        self.height - self.hit_position
    }

    /// Stage-local y of a hit object's leading (bottom) edge `position`
    /// units ahead of the hit position
    /// (`ScrollingHitObjectContainer.PositionAtTime`, axis inverted).
    pub fn object_edge(&self, position: f32) -> f32 {
        self.scroll_length() - position
    }

    /// The column flow's screen rect (`ColumnFlow.Masking`): l, t, r, b.
    pub fn columns_clip(&self) -> [f32; 4] {
        self.screen_rect([0.0, 0.0, self.width, self.height])
    }

    /// A stage-local rect (x, y, w, h) as a screen rect l, t, r, b.
    pub fn screen_rect(&self, r: [f32; 4]) -> [f32; 4] {
        let m = self.to_screen();
        let (l, t) = m.apply(r[0], r[1]);
        let (rr, b) = m.apply(r[0] + r[2], r[1] + r[3]);
        [l.min(rr), t.min(b), l.max(rr), t.max(b)]
    }
}

/// Collects quads with an ancestor clip rect (axis-aligned masking
/// containers, which osu-framework also scissors).
pub struct Canvas<'a> {
    pub out: &'a mut Vec<Quad>,
    pub white: u32,
    clip: Option<[f32; 4]>,
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t]
}

/// `q` cut to the screen rect `clip`; `None` when nothing is left. Only
/// axis-aligned quads are cut (others pass whole).
pub fn clip_quad(q: &Quad, clip: [f32; 4]) -> Option<Quad> {
    let x = q.xform;
    if x.b != 0.0 || x.c != 0.0 {
        return Some(*q);
    }
    let (x0, x1) = (x.tx, x.tx + x.a);
    let (y0, y1) = (x.ty, x.ty + x.d);
    let (l, r) = (x0.min(x1).max(clip[0]), x0.max(x1).min(clip[2]));
    let (t, b) = (y0.min(y1).max(clip[1]), y0.max(y1).min(clip[3]));
    if l >= r || t >= b {
        return None;
    }
    // Unit-square fractions of the kept part.
    let fx = |px: f32| if x.a == 0.0 { 0.0 } else { (px - x0) / x.a };
    let fy = |py: f32| if x.d == 0.0 { 0.0 } else { (py - y0) / x.d };
    let (u0, u1) = (fx(l).min(fx(r)), fx(l).max(fx(r)));
    let (v0, v1) = (fy(t).min(fy(b)), fy(t).max(fy(b)));
    if (u0, u1, v0, v1) == (0.0, 1.0, 0.0, 1.0) {
        return Some(*q);
    }
    let mut out = *q;
    out.xform = Affine { a: x.a * (u1 - u0), b: 0.0, c: 0.0, d: x.d * (v1 - v0), tx: x0 + x.a * u0, ty: y0 + x.d * v0 };
    let [tu0, tv0, tu1, tv1] = q.uv;
    out.uv = [tu0 + (tu1 - tu0) * u0, tv0 + (tv1 - tv0) * v0, tu0 + (tu1 - tu0) * u1, tv0 + (tv1 - tv0) * v1];
    // Corner colours: top-left, bottom-left, top-right, bottom-right.
    let [tl, bl, tr, br] = q.colours;
    let at = |u: f32, v: f32| lerp4(lerp4(tl, tr, u), lerp4(bl, br, u), v);
    out.colours = [at(u0, v0), at(u0, v1), at(u1, v0), at(u1, v1)];
    Some(out)
}

impl<'a> Canvas<'a> {
    pub fn new(out: &'a mut Vec<Quad>, white: u32) -> Self {
        Canvas { out, white, clip: None }
    }

    /// Runs `f` with `rect` intersected into the clip.
    pub fn clipped(&mut self, rect: [f32; 4], f: impl FnOnce(&mut Canvas<'_>)) {
        let clip = match self.clip {
            Some(c) => [c[0].max(rect[0]), c[1].max(rect[1]), c[2].min(rect[2]), c[3].min(rect[3])],
            None => rect,
        };
        let saved = self.clip.replace(clip);
        f(self);
        self.clip = saved;
    }

    pub fn push(&mut self, q: Quad) {
        if q.colours.iter().all(|c| c[3] <= 0.0) {
            return;
        }
        match self.clip {
            Some(c) => {
                if let Some(q) = clip_quad(&q, c) {
                    self.out.push(q);
                }
            }
            None => self.out.push(q),
        }
    }

    /// Runs `f`, multiplying the colours of everything it draws by `tint`
    /// (a parent's `Colour`, which also reaches edge effects and borders).
    pub fn tinted(&mut self, tint: [f32; 4], f: impl FnOnce(&mut Canvas<'_>)) {
        let from = self.out.len();
        f(self);
        if tint == [1.0; 4] {
            return;
        }
        let mul = |c: &mut [f32; 4]| *c = std::array::from_fn(|i| c[i] * tint[i]);
        for q in &mut self.out[from..] {
            q.colours.iter_mut().for_each(mul);
            if let Some(mask) = &mut q.mask {
                mul(&mut mask.border_colour);
            }
        }
    }

    /// Pushes a quad even when fully transparent (`AlwaysPresent`, for a
    /// masking container's border).
    pub fn push_always(&mut self, q: Quad) {
        match self.clip {
            Some(c) => {
                if let Some(q) = clip_quad(&q, c) {
                    self.out.push(q);
                }
            }
            None => self.out.push(q),
        }
    }

    /// A box (`Box`) over a local rect.
    pub fn rect(&mut self, to_screen: Affine, r: [f32; 4], colour: [f32; 4], blend: SpriteBlend) {
        let q = Quad::new(self.white, to_screen.compose(&Affine::rect(r[0], r[1], r[2], r[3]))).colour(colour);
        self.push(Quad { blend, ..q });
    }

    /// A box with a vertical gradient.
    pub fn gradient(&mut self, to_screen: Affine, r: [f32; 4], top: [f32; 4], bottom: [f32; 4], blend: SpriteBlend) {
        let q = Quad::new(self.white, to_screen.compose(&Affine::rect(r[0], r[1], r[2], r[3]))).gradient_vertical(top, bottom);
        self.push(Quad { blend, ..q });
    }

    /// A box with a horizontal gradient.
    pub fn horizontal(&mut self, to_screen: Affine, r: [f32; 4], left: [f32; 4], right: [f32; 4], blend: SpriteBlend) {
        let mut q = Quad::new(self.white, to_screen.compose(&Affine::rect(r[0], r[1], r[2], r[3])));
        q.colours = [left, left, right, right];
        self.push(Quad { blend, ..q });
    }

    /// A transparent box that is still drawn (`AlwaysPresent`), so its
    /// masking container's border shows.
    pub fn masked_rect_always(&mut self, container: &Container, r: [f32; 4]) {
        let q = Quad::new(self.white, container.to_screen.compose(&Affine::rect(r[0], r[1], r[2], r[3])))
            .colour([1.0, 1.0, 1.0, 0.0])
            .masked(container.mask());
        match self.clip {
            Some(c) => {
                if let Some(q) = clip_quad(&q, c) {
                    self.out.push(q);
                }
            }
            None => self.out.push(q),
        }
    }

    /// A masking container's edge effect, drawn behind its children.
    pub fn edge(&mut self, container: &Container, effect: &EdgeEffect, alpha: f32) {
        if let Some(q) = edge_effect(self.white, &container.mask(), container.to_screen, effect, alpha) {
            self.push(q);
        }
    }

    /// A box filling a masking container.
    pub fn masked_rect(&mut self, container: &Container, r: [f32; 4], colour: [f32; 4], blend: SpriteBlend) {
        let q = Quad::new(self.white, container.to_screen.compose(&Affine::rect(r[0], r[1], r[2], r[3])))
            .colour(colour)
            .masked(container.mask());
        self.push(Quad { blend, ..q });
    }
}

/// osu-framework `Color4Extensions.Multiply(Color4, float)` (RGB, capped at 1).
pub fn multiply(c: [f32; 4], scalar: f32) -> [f32; 4] {
    [(c[0] * scalar).min(1.0), (c[1] * scalar).min(1.0), (c[2] * scalar).min(1.0), c[3]]
}

/// `Lighten`.
pub fn lighten(c: [f32; 4], amount: f32) -> [f32; 4] {
    multiply(c, 1.0 + amount)
}

/// `Darken`.
pub fn darken(c: [f32; 4], amount: f32) -> [f32; 4] {
    multiply(c, 1.0 / (1.0 + amount))
}

/// `Opacity`.
pub fn opacity(c: [f32; 4], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], a]
}

/// Straight RGBA8 → float.
pub fn colour(c: [u8; 4]) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

/// Multiplies the alpha (a parent's fade).
pub fn fade(c: [f32; 4], alpha: f32) -> [f32; 4] {
    [c[0], c[1], c[2], c[3] * alpha]
}

#[cfg(test)]
mod tests {
    use super::super::spec::StageSpec;
    use super::*;

    #[test]
    fn the_playfield_fits_768_units_and_centres_the_stage() {
        let mut spec = StageSpec::unskinned(4);
        spec.padding_top = 30.0;
        spec.padding_bottom = 30.0;
        let l = Layout::new(&spec, (1920.0, 1080.0), false);
        assert_eq!(l.scale, 1080.0 / 768.0);
        // Four 80-wide columns with 1 unit margins on both sides.
        assert_eq!(l.width, 4.0 * 82.0);
        assert_eq!(l.columns[1], (83.0, 80.0));
        assert!((l.stage_x - (1920.0 / l.scale - 328.0) / 2.0).abs() < 1e-4);
        assert_eq!(l.height, 708.0);
        assert_eq!(l.scroll_length(), 708.0 - 110.0);
        assert_eq!(l.object_edge(0.0), 598.0);
        // 4:3 is width-limited.
        assert_eq!(Layout::new(&spec, (1024.0, 1000.0), false).scale, 1.0);
    }

    #[test]
    fn clipping_cuts_uv_and_gradient_colours() {
        let q = Quad::new(0, Affine::rect(0.0, 0.0, 100.0, 100.0)).gradient_vertical([1.0; 4], [0.0, 0.0, 0.0, 1.0]);
        let c = clip_quad(&q, [0.0, 50.0, 100.0, 200.0]).unwrap();
        assert_eq!((c.xform.ty, c.xform.d), (50.0, 50.0));
        assert_eq!(c.uv, [0.0, 0.5, 1.0, 1.0]);
        assert_eq!(c.colours[0], [0.5, 0.5, 0.5, 1.0]);
        assert!(clip_quad(&q, [200.0, 0.0, 300.0, 100.0]).is_none());
    }

    #[test]
    fn colour_helpers_follow_the_framework() {
        assert_eq!(lighten([0.5, 0.4, 0.2, 0.3], 1.0), [1.0, 0.8, 0.4, 0.3]);
        let d = darken([0.6, 0.0, 0.3, 1.0], 5.0);
        for (got, want) in d.iter().zip([0.1, 0.0, 0.05, 1.0]) {
            assert!((got - want).abs() < 1e-6);
        }
    }
}
