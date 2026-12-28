//! Quads for the lazer render mode (decision D14): osu-framework's textured
//! quad with its masking (rounded corners, border, edge effects), four
//! corner colours and the circular-progress shape, drawn by their own
//! pipeline so the stable sprite path stays untouched.
//!
//! Ported from osu-framework (MIT):
//! `osu.Framework/Resources/Shaders/sh_Masking.h` (`getRoundedColor`),
//! `sh_CircularProgressUtils.h`, `sh_CircularProgress.fs`,
//! `osu.Framework/Graphics/Containers/CompositeDrawable.DrawNode.cs`
//! (masking info, `drawEdgeEffect`), `CompositeDrawable.cs`
//! (`effectiveCornerRadius`), `osu.Framework/Graphics/Rendering/Renderer.cs`
//! (border thickness in blend-range units) and
//! `osu.Framework/Graphics/UserInterface/CircularProgress.cs` (texel size).
//!
//! Colours are straight (not premultiplied) RGBA, as in osu-framework; the
//! shader premultiplies after interpolating. Not ported yet: per-corner
//! border colours (one colour here), nested masks (osu-framework scissors
//! outer masks to their bounding box) and `EdgeSmoothness`.

use super::SpriteBlend;

/// A 2D affine map: `p' = (a·x + c·y + tx, b·x + d·y + ty)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Affine {
    pub const IDENTITY: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };

    /// Maps the unit square onto the axis-aligned rect `x, y, w, h`.
    pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { a: w, b: 0.0, c: 0.0, d: h, tx: x, ty: y }
    }

    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.c * y + self.tx, self.b * x + self.d * y + self.ty)
    }

    /// `self ∘ inner`: `p ↦ self(inner(p))`.
    pub fn compose(&self, inner: &Affine) -> Affine {
        Affine {
            a: self.a * inner.a + self.c * inner.b,
            b: self.b * inner.a + self.d * inner.b,
            c: self.a * inner.c + self.c * inner.d,
            d: self.b * inner.c + self.d * inner.d,
            tx: self.a * inner.tx + self.c * inner.ty + self.tx,
            ty: self.b * inner.tx + self.d * inner.ty + self.ty,
        }
    }

    pub fn inverse(&self) -> Affine {
        let det = self.a * self.d - self.b * self.c;
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Affine { a, b, c, d, tx: -(a * self.tx + c * self.ty), ty: -(b * self.tx + d * self.ty) }
    }

    /// Length of the mapped x and y unit vectors (osu-framework
    /// `MatrixExtensions.ExtractScale`).
    pub fn scale(&self) -> (f32, f32) {
        (self.a.hypot(self.b), self.c.hypot(self.d))
    }
}

/// A masking container's state for its children (`MaskingInfo`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mask {
    /// Screen px → masking space (the container's local space).
    pub to_mask: Affine,
    /// Masking rect in masking space: left, top, right, bottom.
    pub rect: [f32; 4],
    pub corner_radius: f32,
    pub corner_exponent: f32,
    /// Width of the anti-aliased edge, masking-space units.
    pub blend_range: f32,
    pub border_thickness: f32,
    pub border_colour: [f32; 4],
    pub alpha_exponent: f32,
    pub edge_offset: [f32; 2],
    /// Hollow edge effect: the corner radius of the discarded inside.
    pub hollow_corner_radius: Option<f32>,
    /// The container's own blend range, carried by hollow edge effects
    /// (the framework's per-vertex blend-range hack).
    pub vertex_blend_range: f32,
}

/// Masking container settings (`CompositeDrawable` properties).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Container {
    /// Local draw rect: x, y, w, h.
    pub rect: [f32; 4],
    /// Local → screen px.
    pub to_screen: Affine,
    pub corner_radius: f32,
    /// `CornerExponent` (framework default 2).
    pub corner_exponent: f32,
    pub border_thickness: f32,
    pub border_colour: [f32; 4],
    /// `MaskingSmoothness` (framework default 1).
    pub smoothness: f32,
}

impl Container {
    pub fn new(rect: [f32; 4], to_screen: Affine) -> Self {
        Self {
            rect,
            to_screen,
            corner_radius: 0.0,
            corner_exponent: 2.0,
            border_thickness: 0.0,
            border_colour: [0.0; 4],
            smoothness: 1.0,
        }
    }

    /// The masking info its children draw with (`CompositeDrawable.DrawNode`).
    pub fn mask(&self) -> Mask {
        let to_mask = self.to_screen.inverse();
        let (sx, sy) = to_mask.scale();
        let r = self.corner_radius;
        let [x, y, w, h] = self.rect;
        Mask {
            to_mask,
            rect: [x.min(x + w), y.min(y + h), x.max(x + w), y.max(y + h)],
            // `effectiveCornerRadius`: keeps the corner visually the same
            // size as the exponent departs from a circle.
            corner_radius: r * 0.8 * self.corner_exponent / 2.0 + 0.2 * r,
            corner_exponent: self.corner_exponent,
            // About one screen pixel in masking space.
            blend_range: self.smoothness.max(0.01) * (sx + sy) / 2.0,
            border_thickness: self.border_thickness,
            border_colour: self.border_colour,
            alpha_exponent: 1.0,
            edge_offset: [0.0, 0.0],
            hollow_corner_radius: None,
            vertex_blend_range: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeEffectKind {
    /// Additive.
    Glow,
    /// Alpha blended.
    Shadow,
}

/// `EdgeEffectParameters`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeEffect {
    pub kind: EdgeEffectKind,
    pub colour: [f32; 4],
    pub radius: f32,
    pub roundness: f32,
    pub offset: [f32; 2],
    pub hollow: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Textured,
    /// `CircularProgress`: `inner_radius` relative to the radius (0..=1);
    /// `texel_size` = 1.5 / screen width of the drawable.
    CircularProgress { progress: f32, inner_radius: f32, rounded_caps: bool, texel_size: f32 },
    /// An equilateral triangle outline (`gpu::triangles`): apex at uv
    /// (0.5, 0), base along v = 1; `thickness` and `texel_size` in units of
    /// the side. Our own shading, not lazer's osu-resources shader.
    TriangleBorder { thickness: f32, texel_size: f32 },
    /// Draws where the mask does not: colour × (1 − mask coverage). Stands
    /// in for subtracting a masked layer's alpha from a filled buffer
    /// (`BlendingEquation.ReverseSubtract`, as lazer's
    /// `DefaultBodyPiece` does), which gives the same coverage.
    InvertMask,
    /// Only the masking border, tinted by the quad's four corner colours.
    MaskBorder,
    /// An independently drawn rounded path for the Argon health display.
    ArgonBar {
        size: [f32; 2],
        range: [f32; 2],
        radius: f32,
        padding: f32,
        inner_radius: f32,
        antialias: f32,
        glow: [f32; 4],
    },
    /// lazer's mania flashlight (`ModFlashlight`, `RectangularFlashlight`):
    /// the colour's alpha scales by the length of the per-axis smoothstep
    /// from `size` to `size · smoothness` of the distance to `centre`
    /// (capped at 1). `centre` and `size` are in the quad's unit square.
    /// Our own shading, not lazer's osu-resources shader.
    Flashlight { centre: [f32; 2], size: [f32; 2], smoothness: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub tex: u32,
    /// Unit square → screen px (a parallelogram).
    pub xform: Affine,
    /// Normalized source uv: u0, v0, u1, v1.
    pub uv: [f32; 4],
    /// Straight RGBA per corner: top-left, bottom-left, top-right,
    /// bottom-right (`ColourInfo`).
    pub colours: [[f32; 4]; 4],
    pub mask: Option<Mask>,
    pub shape: Shape,
    pub blend: SpriteBlend,
}

impl Quad {
    /// An untinted, unmasked full-texture quad.
    pub fn new(tex: u32, xform: Affine) -> Self {
        Self {
            tex,
            xform,
            uv: [0.0, 0.0, 1.0, 1.0],
            colours: [[1.0; 4]; 4],
            mask: None,
            shape: Shape::Textured,
            blend: SpriteBlend::Normal,
        }
    }

    pub fn colour(mut self, colour: [f32; 4]) -> Self {
        self.colours = [colour; 4];
        self
    }

    /// `ColourInfo.GradientVertical`.
    pub fn gradient_vertical(mut self, top: [f32; 4], bottom: [f32; 4]) -> Self {
        self.colours = [top, bottom, top, bottom];
        self
    }

    pub fn masked(mut self, mask: Mask) -> Self {
        self.mask = Some(mask);
        self
    }
}

/// The quad a masking container's edge effect draws behind its children
/// (`CompositeDrawable.DrawNode.drawEdgeEffect`), or `None` when it draws
/// nothing. `alpha` is the container's draw alpha; `from_mask` maps
/// masking space to screen px.
pub fn edge_effect(white: u32, mask: &Mask, from_mask: Affine, effect: &EdgeEffect, alpha: f32) -> Option<Quad> {
    if effect.radius <= 0.0 || effect.colour[3] <= 0.0 {
        return None;
    }
    let [l, t, r, b] = mask.rect;
    let (ox, oy) = (effect.offset[0], effect.offset[1]);
    let rect = [l - effect.radius + ox, t - effect.radius + oy, r + effect.radius + ox, b + effect.radius + oy];
    let unit = Affine::rect(rect[0], rect[1], rect[2] - rect[0], rect[3] - rect[1]);
    let mut colour = effect.colour;
    colour[3] *= alpha;
    let mask = Mask {
        rect,
        corner_radius: mask.corner_radius + effect.radius + effect.roundness,
        border_thickness: 0.0,
        // The framework reuses the blend range as the effect's linear fade.
        blend_range: effect.radius,
        alpha_exponent: 2.0,
        edge_offset: effect.offset,
        hollow_corner_radius: effect.hollow.then_some(mask.corner_radius + effect.radius),
        vertex_blend_range: mask.blend_range,
        ..*mask
    };
    Some(Quad {
        blend: match effect.kind {
            EdgeEffectKind::Glow => SpriteBlend::Additive,
            EdgeEffectKind::Shadow => SpriteBlend::Normal,
        },
        ..Quad::new(white, from_mask.compose(&unit)).colour(colour).masked(mask)
    })
}

impl Quad {
    /// The same quad after `map` moves screen px elsewhere (its mask keeps
    /// its masking space).
    pub fn reproject(&self, map: Affine) -> Quad {
        let mut quad = *self;
        quad.xform = map.compose(&self.xform);
        if let Some(mask) = &mut quad.mask {
            mask.to_mask = mask.to_mask.compose(&map.inverse());
        }
        quad
    }
}

impl Quad {
    /// The same quad for a target `scale` times the virtual viewport: the
    /// widths that stand for one screen pixel (masking smoothness, the
    /// shapes' anti-aliasing) shrink to one output pixel.
    pub fn at_render_scale(mut self, scale: f32) -> Quad {
        if let Some(mask) = &mut self.mask {
            // An edge effect (the only mask with a vertex blend range) fades
            // over its radius, not over a pixel.
            if mask.vertex_blend_range == 0.0 {
                mask.blend_range /= scale;
            }
            mask.vertex_blend_range /= scale;
        }
        match &mut self.shape {
            Shape::CircularProgress { texel_size, .. } | Shape::TriangleBorder { texel_size, .. } => *texel_size /= scale,
            Shape::ArgonBar { antialias, .. } => *antialias /= scale,
            _ => {}
        }
        self
    }
}

/// A `BufferedContainer` with blur (osu-framework
/// `BufferedDrawNode.cs`, `BufferedContainer.DrawNode.cs`): its children
/// render into a framebuffer covering `rect`, are blurred horizontally then
/// vertically, and the result is bound to texture `slot` for the main
/// pass's quads to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct BlurLayer {
    /// Screen rect the framebuffer covers: x, y, w, h.
    pub rect: [f32; 4],
    /// `FrameBufferScale`.
    pub scale: f32,
    /// `BlurSigma`: x, y.
    pub sigma: [f32; 2],
    /// `BlurRotation`, degrees.
    pub rotation: f32,
    /// `BackgroundColour` the framebuffer is cleared to (straight RGBA).
    pub clear: [f32; 4],
    /// Children, in screen px.
    pub quads: Vec<Quad>,
    pub slot: u32,
}

impl BlurLayer {
    /// Framebuffer size: the rect times the scale, rounded up.
    pub fn size(&self) -> (u32, u32) {
        ((self.rect[2] * self.scale).ceil().max(1.0) as u32, (self.rect[3] * self.scale).ceil().max(1.0) as u32)
    }

    /// Intermediate blur passes use a fixed projection independently
    /// of the main frame's aspect ratio.
    pub fn projection(&self) -> Affine {
        let [x, y, w, h] = self.rect;
        let (sx, sy) = (1920.0 / w, 1080.0 / h);
        Affine { a: sx, b: 0.0, c: 0.0, d: sy, tx: -x * sx, ty: -y * sy }
    }

    /// The layer for a target `scale` times the virtual viewport: the
    /// framebuffer and the sigma (in framebuffer px) grow together. A blur
    /// whose larger kernel would not fit the shader's taps stays at virtual
    /// resolution, where it looks the same.
    pub fn at_render_scale(&self, scale: f32) -> BlurLayer {
        let mut layer = self.clone();
        layer.apply_render_scale(scale);
        layer
    }

    pub(crate) fn apply_render_scale(&mut self, scale: f32) {
        let sigma = self.sigma.map(|s| s * scale);
        if sigma.iter().any(|&s| kernel_size(s) >= MAX_KERNEL) {
            return;
        }
        self.scale *= scale;
        self.sigma = sigma;
    }

    /// Blur passes in order: (kernel radius, sigma, direction).
    pub fn passes(&self) -> Vec<(u32, f32, [f32; 2])> {
        [(self.sigma[0], self.rotation), (self.sigma[1], self.rotation + 90.0)]
            .into_iter()
            .filter_map(|(sigma, degrees)| {
                let radius = kernel_size(sigma);
                let radians = degrees.to_radians();
                (radius > 0).then_some((radius, sigma, [radians.cos(), radians.sin()]))
            })
            .collect()
    }
}

/// osu-framework `Blur.EvalGaussian`.
fn gaussian(x: f32, sigma: f32) -> f64 {
    0.39894 * (-0.5 * f64::from(x) * f64::from(x) / (f64::from(sigma) * f64::from(sigma))).exp() / f64::from(sigma)
}

/// The blur shader's tap limit.
const MAX_KERNEL: u32 = 200;

/// osu-framework `Blur.KernelSize` (cut-off at 10 % of the peak).
pub fn kernel_size(sigma: f32) -> u32 {
    if sigma == 0.0 {
        return 0;
    }
    let threshold = 0.1 * gaussian(0.0, sigma);
    for i in 0..MAX_KERNEL {
        if gaussian(i as f32, sigma) < threshold {
            return i.saturating_sub(1);
        }
    }
    MAX_KERNEL
}

/// One blur pass's parameters: texture size, kernel radius, sigma,
/// direction (two vec4s, instance attributes — no uniforms).
pub const BLUR_FLOATS: usize = 8;

pub fn pack_blur(size: (u32, u32), radius: u32, sigma: f32, direction: [f32; 2]) -> [f32; BLUR_FLOATS] {
    [size.0 as f32, size.1 as f32, radius as f32, sigma, direction[0], direction[1], 0.0, 0.0]
}

/// osu-framework `sh_Blur.fs`: a gaussian along one direction, sampling
/// between texel pairs (offsets i − 0.5, weights doubled) with linear
/// filtering.
pub const BLUR_SHADER: &str = r#"
struct BlurOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) params: vec4f,
    @location(2) @interpolate(flat) direction: vec2f,
};

@group(0) @binding(0) var samp: sampler;
@group(0) @binding(1) var tex: texture_2d<f32>;

@vertex
fn vs_blur(@builtin(vertex_index) vi: u32, @location(0) params: vec4f, @location(1) direction: vec4f) -> BlurOut {
    var c = vec2f(0.0, 0.0);
    if vi == 1u {
        c = vec2f(1.0, 0.0);
    } else if vi == 2u || vi == 4u {
        c = vec2f(1.0, 1.0);
    } else if vi == 5u {
        c = vec2f(0.0, 1.0);
    }
    var out: BlurOut;
    out.pos = vec4f(c.x * 2.0 - 1.0, 1.0 - c.y * 2.0, 0.0, 1.0);
    out.uv = c;
    out.params = params;
    out.direction = direction.xy;
    return out;
}

fn gauss(x: f32, sigma: f32) -> f32 {
    return 0.39894 * exp(-0.5 * x * x / (sigma * sigma)) / sigma;
}

@fragment
fn fs_blur(in: BlurOut) -> @location(0) vec4f {
    let size = in.params.xy;
    let radius = in.params.z;
    let sigma = in.params.w;
    var factor = gauss(0.0, sigma);
    var sum = textureSampleLevel(tex, samp, in.uv, 0.0) * factor;
    var total = factor;
    for (var i = 2.0; i <= 200.0; i += 2.0) {
        let x = i - 0.5;
        factor = gauss(x, sigma) * 2.0;
        total += 2.0 * factor;
        sum += textureSampleLevel(tex, samp, in.uv + in.direction * x / size, 0.0) * factor;
        sum += textureSampleLevel(tex, samp, in.uv - in.direction * x / size, 0.0) * factor;
        if i >= radius {
            break;
        }
    }
    return sum / total;
}
"#;

/// Vertex attributes per quad: 14 × vec4.
pub const QUAD_FLOATS: usize = 56;

pub fn pack(q: &Quad) -> [f32; QUAD_FLOATS] {
    let mut f = [0f32; QUAD_FLOATS];
    let x = q.xform;
    f[0..4].copy_from_slice(&[x.a, x.b, x.c, x.d]);
    f[4..6].copy_from_slice(&[x.tx, x.ty]);
    f[8..12].copy_from_slice(&q.uv);
    for (i, colour) in q.colours.iter().enumerate() {
        f[12 + i * 4..16 + i * 4].copy_from_slice(colour);
    }
    if let Some(m) = &q.mask {
        let t = m.to_mask;
        f[28..32].copy_from_slice(&[t.a, t.b, t.c, t.d]);
        f[32..36].copy_from_slice(&[t.tx, t.ty, 1.0, m.vertex_blend_range]);
        f[36..40].copy_from_slice(&m.rect);
        // Border thickness in blend-range units (`Renderer.setMaskingInfo`).
        f[40..44].copy_from_slice(&[m.corner_radius, m.corner_exponent, m.blend_range, m.border_thickness / m.blend_range]);
        f[44..48].copy_from_slice(&[m.alpha_exponent, m.hollow_corner_radius.unwrap_or(0.0), m.edge_offset[0], m.edge_offset[1]]);
        f[48..52].copy_from_slice(&m.border_colour);
        f[6] = if m.hollow_corner_radius.is_some() { 1.0 } else { 0.0 };
    }
    if let Shape::CircularProgress { progress, inner_radius, rounded_caps, texel_size } = q.shape {
        let texel = if rounded_caps { -texel_size } else { texel_size };
        f[52..56].copy_from_slice(&[1.0, progress.abs(), inner_radius.clamp(0.0, 1.0), texel]);
    }
    if let Shape::TriangleBorder { thickness, texel_size } = q.shape {
        f[52..56].copy_from_slice(&[2.0, thickness, texel_size, 0.0]);
    }
    if q.shape == Shape::InvertMask {
        f[52] = 3.0;
    }
    if q.shape == Shape::MaskBorder {
        f[52] = 4.0;
    }
    if let Shape::ArgonBar { size, range, radius, padding, inner_radius, antialias, glow } = q.shape {
        f[36..40].copy_from_slice(&[size[0], size[1], padding, inner_radius]);
        f[44] = antialias;
        f[48..52].copy_from_slice(&glow);
        f[52..56].copy_from_slice(&[5.0, radius, range[0], range[1]]);
    }
    if let Shape::Flashlight { centre, size, smoothness } = q.shape {
        f[36..40].copy_from_slice(&[centre[0], centre[1], size[0], size[1]]);
        f[52..56].copy_from_slice(&[6.0, smoothness, 0.0, 0.0]);
    }
    f
}

/// The quad pipeline's shader (separate from the sprite `SHADER`).
pub const QUAD_SHADER: &str = r#"
struct QuadOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) colour: vec4f,
    @location(2) mask_pos: vec2f,
    @location(3) local: vec2f,
    @location(4) @interpolate(flat) mask_rect: vec4f,
    @location(5) @interpolate(flat) mask_a: vec4f,
    @location(6) @interpolate(flat) mask_b: vec4f,
    @location(7) @interpolate(flat) border: vec4f,
    @location(8) @interpolate(flat) shape: vec4f,
    @location(9) @interpolate(flat) flags: vec4f,
};

// xform_b.w carries the virtual width of this pass.
const HALF_PI: f32 = 1.57079632679;
const TWO_PI: f32 = 6.28318530718;

@group(0) @binding(0) var samp: sampler;
@group(0) @binding(1) var tex: texture_2d<f32>;

@vertex
fn vs_quad(
    @builtin(vertex_index) vi: u32,
    @location(0) xform_a: vec4f,
    @location(1) xform_b: vec4f,
    @location(2) uv: vec4f,
    @location(3) col_tl: vec4f,
    @location(4) col_bl: vec4f,
    @location(5) col_tr: vec4f,
    @location(6) col_br: vec4f,
    @location(7) mask_xa: vec4f,
    @location(8) mask_xb: vec4f,
    @location(9) mask_rect: vec4f,
    @location(10) mask_a: vec4f,
    @location(11) mask_b: vec4f,
    @location(12) border: vec4f,
    @location(13) shape: vec4f,
) -> QuadOut {
    // osu-framework's quad order (BL, BR, TR, TL) drawn as (0,1,2) + (2,3,0):
    // the shared diagonal runs bottom-left to top-right.
    var c = vec2f(0.0, 1.0);
    var colour = col_bl;
    if vi == 1u {
        c = vec2f(1.0, 1.0);
        colour = col_br;
    } else if vi == 2u || vi == 3u {
        c = vec2f(1.0, 0.0);
        colour = col_tr;
    } else if vi == 4u {
        c = vec2f(0.0, 0.0);
        colour = col_tl;
    }
    let px = vec2f(
        xform_a.x * c.x + xform_a.z * c.y + xform_b.x,
        xform_a.y * c.x + xform_a.w * c.y + xform_b.y,
    );
    var out: QuadOut;
    out.pos = vec4f(px.x / xform_b.w * 2.0 - 1.0, 1.0 - px.y / 1080.0 * 2.0, 0.0, 1.0);
    out.uv = mix(uv.xy, uv.zw, c);
    out.colour = colour;
    out.mask_pos = vec2f(
        mask_xa.x * px.x + mask_xa.z * px.y + mask_xb.x,
        mask_xa.y * px.x + mask_xa.w * px.y + mask_xb.y,
    );
    out.local = c;
    out.mask_rect = mask_rect;
    out.mask_a = mask_a;
    out.mask_b = mask_b;
    out.border = border;
    out.shape = shape;
    // x: masking, y: per-vertex blend range, z: hollow, w: R8 coverage.
    let single_channel = floor(xform_b.z * 0.5);
    out.flags = vec4f(mask_xb.z, mask_xb.w, xform_b.z - 2.0 * single_channel, single_channel);
    return out;
}

fn premultiply(c: vec4f) -> vec4f {
    return vec4f(c.rgb * c.a, c.a);
}

// sh_Masking.h distanceFromRoundedRect.
fn rounded_distance(pos: vec2f, rect: vec4f, radius: f32, exponent: f32) -> f32 {
    let top_left = rect.xy - pos;
    let bottom_right = pos - rect.zw;
    var d = max(bottom_right + vec2f(radius), top_left + vec2f(radius));
    let max_dist = max(d.x, d.y);
    if max_dist <= 0.0 {
        return max_dist;
    }
    d = max(vec2f(0.0), d);
    return pow(pow(d.x, exponent) + pow(d.y, exponent), 1.0 / exponent);
}

// sh_Masking.h getRoundedColor, on premultiplied colours.
fn rounded(c: vec4f, in: QuadOut) -> vec4f {
    if in.flags.x == 0.0 {
        return c;
    }
    let radius = in.mask_a.x;
    let exponent = in.mask_a.y;
    let blend = in.mask_a.z;
    var dist = rounded_distance(in.mask_pos, in.mask_rect, radius, exponent);
    var alpha = 1.0;
    if in.flags.z != 0.0 {
        let inner_radius = in.mask_b.y;
        let edge_offset = in.mask_b.zw;
        var inner_dist = dist;
        if edge_offset.x != 0.0 || edge_offset.y != 0.0 || inner_radius != radius {
            inner_dist = rounded_distance(in.mask_pos + edge_offset, in.mask_rect, inner_radius, exponent);
        }
        let inner_blend = (inner_radius - blend - inner_dist) / in.flags.y;
        if inner_blend > 1.0 {
            return vec4f(0.0);
        }
        alpha = pow(min(1.0 - inner_blend, 1.0), 1.0 / in.mask_b.x);
    }
    dist = dist / blend;
    var correction = max(0.0, blend - radius);
    if radius <= 0.0 {
        correction = blend;
    }
    let fade_start = (radius + correction) / blend;
    alpha = alpha * min(fade_start - dist, 1.0);
    if alpha <= 0.0 {
        return vec4f(0.0);
    }
    alpha = pow(alpha, in.mask_b.x);
    let weight = min(1.0 + fade_start - in.mask_a.w - dist, 1.0);
    if weight == 1.0 {
        return c * alpha;
    }
    let border = premultiply(in.border);
    if weight <= 0.0 {
        return border * alpha;
    }
    let b = border * (1.0 - weight);
    return b + c * alpha * (1.0 - b.a);
}

// sh_CircularProgressUtils.h.
fn distance_to_line(start: vec2f, end: vec2f, p: vec2f) -> f32 {
    let dir = end - start;
    let length_squared = dot(dir, dir);
    if length_squared < 0.000001 {
        return distance(p, start);
    }
    let t = clamp(dot(p - start, dir), 0.0, length_squared) / length_squared;
    return distance(p, start + dir * t);
}

fn distance_to_progress(p: vec2f, progress: f32, inner_radius: f32, caps: bool, texel: f32) -> f32 {
    var angle = atan2(0.5 - p.y, 0.5 - p.x) - HALF_PI;
    if angle < 0.0 {
        angle = angle + TWO_PI;
    }
    let progress_angle = TWO_PI * progress;
    let path_radius = 0.25 * inner_radius;
    let half_texel = texel * 0.5;
    if progress >= 1.0 || angle < progress_angle {
        return abs(distance(p, vec2f(0.5)) - (0.5 - path_radius - half_texel)) - path_radius + half_texel;
    }
    let cs = vec2f(cos(progress_angle - HALF_PI), sin(progress_angle - HALF_PI));
    if caps {
        let arc_start = vec2f(0.5, path_radius + half_texel);
        let arc_end = vec2f(0.5) + cs * vec2f(0.5 - path_radius - half_texel);
        return min(distance(p, arc_start), distance(p, arc_end)) + half_texel - path_radius;
    }
    let idle = distance_to_line(vec2f(0.5, texel), vec2f(0.5, 2.0 * path_radius), p);
    let top = vec2f(0.5) + cs * vec2f(0.5 - texel);
    let bottom = vec2f(0.5) + cs * vec2f(0.5 - 2.0 * path_radius);
    return min(idle, distance_to_line(top, bottom, p));
}

fn progress_alpha(p: vec2f, progress: f32, inner_radius_in: f32, caps: bool, texel: f32) -> f32 {
    let sub_aa = clamp(inner_radius_in / (texel * 2.0), 0.1, 1.0);
    let inner_radius = max(inner_radius_in, texel * 2.0);
    let d = distance_to_progress(p, progress, inner_radius, caps, texel);
    // smoothstep(texel, 0.0, d), written out (descending edges).
    let t = clamp((d - texel) / (0.0 - texel), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t) * sub_aa;
}

// Inward distance from the edge p0→p1 (positive on the opposite vertex's side).
fn edge_distance(p0: vec2f, p1: vec2f, opposite: vec2f, q: vec2f) -> f32 {
    let d = p1 - p0;
    let n = normalize(vec2f(-d.y, d.x));
    return dot(q - p0, n) * sign(dot(opposite - p0, n));
}

// Coverage of an equilateral triangle outline, measured in side units.
fn triangle_border_alpha(uv: vec2f, thickness: f32, texel: f32) -> f32 {
    let h = 0.866;
    let q = vec2f(uv.x, uv.y * h);
    let a = vec2f(0.5, 0.0);
    let b = vec2f(0.0, h);
    let c = vec2f(1.0, h);
    let inside = min(min(edge_distance(a, b, c, q), edge_distance(b, c, a, q)), edge_distance(c, a, b, q));
    let outer = clamp(inside / texel + 0.5, 0.0, 1.0);
    let inner = clamp((thickness - inside) / texel + 0.5, 0.0, 1.0);
    return min(outer, inner);
}

// Independently authored path coverage for the Argon HUD. A short
// smoothstep curve joins two level sections and the result is stroked
// using capsule distance. No osu-resources shader code is used.
fn argon_bar(in: QuadOut) -> vec4f {
    let size = in.mask_rect.xy;
    let padding = in.mask_rect.z;
    let inner = in.mask_rect.w;
    let radius = in.shape.y;
    let position = in.local * (size + 2.0 * padding) - vec2f(padding);
    let first = min(vec2f(10.0), size * 0.5);
    let tip = max(size - vec2f(10.0), size * 0.5);
    let bend_start = max(first.x, tip.x - 70.0);
    let bend_end = max(first.x, tip.x - 40.0);
    var points: array<vec2f, 11>;
    points[0] = first;
    for (var i = 0u; i <= 8u; i++) {
        let t = f32(i) / 8.0;
        points[i + 1u] = vec2f(
            mix(bend_start, bend_end, t),
            mix(first.y, tip.y, smoothstep(0.0, 1.0, t))
        );
    }
    points[10] = tip;
    var lengths: array<f32, 10>;
    var total = 0.0;
    for (var i = 0u; i < 10u; i++) {
        lengths[i] = length(points[i + 1u] - points[i]);
        total += lengths[i];
    }
    let a = clamp(in.shape.z, 0.0, 1.0) * total;
    let b = clamp(in.shape.w, 0.0, 1.0) * total;
    var offset = 0.0;
    var d = 100000.0;
    for (var i = 0u; i < 10u; i++) {
        let segment = lengths[i];
        if segment > 1e-5 && b >= offset && a <= offset + segment {
            let start = clamp(a - offset, 0.0, segment);
            let end = clamp(b - offset, 0.0, segment);
            let direction = (points[i + 1u] - points[i]) / segment;
            let relative = position - points[i];
            let nearest = direction * clamp(dot(relative, direction), start, end);
            d = min(d, length(relative - nearest));
        }
        offset += segment;
    }
    let aa = in.mask_b.x;
    let core = 1.0 - smoothstep(inner - aa, inner + aa, d);
    let glow = 1.0 - smoothstep(inner, max(inner + 0.001, radius), d);
    let base = premultiply(in.colour) * core;
    let edge = premultiply(in.border) * glow * (1.0 - core);
    return base + edge;
}

// Flashlight coverage: per axis, a smoothstep from `size` to
// `size * smoothness` of the distance from the centre; the vector's
// length, capped at 1. Independently written for the effect lazer's mania
// flashlight describes; no osu-resources shader code is used.
fn flashlight_alpha(local: vec2f, params: vec4f, smoothness: f32) -> f32 {
    let size = params.zw;
    let t = clamp((abs(local - params.xy) - size) / max(size * (smoothness - 1.0), vec2f(1e-6)), vec2f(0.0), vec2f(1.0));
    return min(length(t * t * (3.0 - 2.0 * t)), 1.0);
}

@fragment
fn fs_quad(in: QuadOut) -> @location(0) vec4f {
    // osu-framework samples with a -0.9 LOD bias.
    let sampled = textureSampleBias(tex, samp, in.uv, -0.9);
    let texel = select(sampled, sampled.rrrr, in.flags.w > 0.0);
    if in.shape.x == 3.0 {
        return texel * premultiply(in.colour) * (1.0 - rounded(vec4f(1.0), in).a);
    }
    if in.shape.x == 4.0 {
        var border = in;
        border.border = in.colour;
        return rounded(vec4f(0.0), border);
    }
    if in.shape.x == 5.0 {
        return argon_bar(in);
    }
    if in.shape.x == 6.0 {
        return premultiply(in.colour) * flashlight_alpha(in.local, in.mask_rect, in.shape.y);
    }
    var c = rounded(texel * premultiply(in.colour), in);
    if in.shape.x == 1.0 {
        c = c * progress_alpha(in.local, in.shape.y, in.shape.z, in.shape.w < 0.0, abs(in.shape.w));
    } else if in.shape.x == 2.0 {
        c = c * triangle_border_alpha(in.uv, in.shape.y, in.shape.z);
    }
    return c;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affine_inverse_round_trips() {
        let m = Affine { a: 2.0, b: 0.5, c: -0.3, d: 1.5, tx: 10.0, ty: -4.0 };
        let (x, y) = m.inverse().apply(m.apply(3.0, 7.0).0, m.apply(3.0, 7.0).1);
        assert!((x - 3.0).abs() < 1e-4 && (y - 7.0).abs() < 1e-4);
        let r = m.compose(&Affine::rect(1.0, 2.0, 3.0, 4.0));
        assert_eq!(r.apply(1.0, 1.0), m.apply(4.0, 6.0));
    }

    #[test]
    fn container_mask_follows_the_framework() {
        let mut c = Container::new([0.0, 0.0, 100.0, 50.0], Affine::rect(10.0, 20.0, 2.0, 2.0));
        c.corner_radius = 10.0;
        c.corner_exponent = 2.5;
        let m = c.mask();
        // r · 0.8 · e / 2 + 0.2 · r
        assert!((m.corner_radius - 12.0).abs() < 1e-5);
        // Scaled ×2: one screen pixel is half a local unit.
        assert!((m.blend_range - 0.5).abs() < 1e-6);
        assert_eq!(m.rect, [0.0, 0.0, 100.0, 50.0]);
    }

    #[test]
    fn render_scale_shrinks_pixel_widths_and_grows_blur_buffers() {
        let container = Container::new([0.0, 0.0, 100.0, 50.0], Affine::IDENTITY);
        let quad = Quad::new(0, Affine::IDENTITY).masked(container.mask()).at_render_scale(2.0);
        assert_eq!(quad.mask.unwrap().blend_range, 0.5);
        // An edge effect keeps its fade (the radius).
        let effect = EdgeEffect {
            kind: EdgeEffectKind::Shadow,
            colour: [1.0; 4],
            radius: 8.0,
            roundness: 0.0,
            offset: [0.0; 2],
            hollow: true,
        };
        let edge = edge_effect(0, &container.mask(), Affine::IDENTITY, &effect, 1.0).unwrap().at_render_scale(2.0);
        let mask = edge.mask.unwrap();
        assert_eq!((mask.blend_range, mask.vertex_blend_range), (8.0, 0.5));
        let layer = BlurLayer {
            rect: [0.0, 0.0, 100.0, 50.0], scale: 0.5, sigma: [4.0, 0.0], rotation: 0.0,
            clear: [0.0; 4], quads: Vec::new(), slot: 1,
        };
        let doubled = layer.at_render_scale(2.0);
        assert_eq!((doubled.size(), doubled.sigma), ((100, 50), [8.0, 0.0]));
        let heavy = BlurLayer { sigma: [85.0; 2], ..layer };
        assert_eq!(heavy.at_render_scale(2.0), heavy);
    }

    #[test]
    fn edge_effects_widen_the_mask_by_their_radius() {
        let c = Container { corner_radius: 5.0, ..Container::new([0.0, 0.0, 100.0, 50.0], Affine::IDENTITY) };
        let effect = EdgeEffect {
            kind: EdgeEffectKind::Glow,
            colour: [1.0, 0.5, 0.0, 0.8],
            radius: 8.0,
            roundness: 2.0,
            offset: [0.0, 3.0],
            hollow: true,
        };
        let q = edge_effect(0, &c.mask(), Affine::IDENTITY, &effect, 0.5).unwrap();
        let m = q.mask.unwrap();
        assert_eq!(m.rect, [-8.0, -5.0, 108.0, 61.0]);
        assert_eq!((m.corner_radius, m.blend_range, m.alpha_exponent), (15.0, 8.0, 2.0));
        assert_eq!(m.hollow_corner_radius, Some(13.0));
        assert_eq!(q.colours[0][3], 0.4);
        assert_eq!(q.blend, SpriteBlend::Additive);
        assert_eq!(q.xform.apply(1.0, 1.0), (108.0, 61.0));
    }
}
