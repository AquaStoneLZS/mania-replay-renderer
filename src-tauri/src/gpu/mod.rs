//! Shared GPU rendering for the WebView preview and native export.
//!
//! The draw lists build sprite geometry and reference the decoded skin
//! textures. The same wgpu pipeline draws those sprites to either target.
//! The tiny-skia renderer remains the preview fallback and CPU reference.

/// The preview WGSL (single source of truth, compiled by both the wasm
/// pipeline and the native validation test -- native wgpu reports shader
/// errors with full line numbers, the web backend defers them to async
/// browser errors that release builds never surface).
pub const SHADER: &str = r#"
// Bisection shader: every tier has its own entry points. Tiers 0-3 draw
// FLAT RED (fs_flat -- texture/sampler/tint bypassed); tier 4 is the
// shipping textured path.
//
// WGSL gotchas learned here: `if` is a STATEMENT (not an expression), and
// the array+dynamic-index form is the FXC-miscompile family -- both were
// silent black-canvas causes during this spike.

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) tint: vec4f,
    @location(2) @interpolate(flat) sampling: vec4f,
    @location(3) @interpolate(flat) single_channel: f32,
};

// Only the diagnostic full-screen quad has fixed coordinates. The
// shipping path receives the current width as an instance attribute.
const DIAGNOSTIC_SIZE: vec2f = vec2f(1920.0, 1080.0);
// Group 0 = the texture layout (the viewport uniform's group was removed
// with it -- the shader groups must match the pipeline layout order).
@group(0) @binding(0) var samp: sampler;
@group(0) @binding(1) var tex: texture_2d<f32>;

@fragment
fn fs_flat(in: VsOut) -> @location(0) vec4f {
    return vec4f(1.0, 0.1, 0.1, 1.0);
}

// tier0: hardcoded NDC quad, zero dependencies.
@vertex
fn vs_bare(@builtin(vertex_index) vi: u32) -> VsOut {
    var c = vec2f(-1.0, 1.0);
    if vi == 1u {
        c = vec2f(1.0, 1.0);
    } else if vi == 2u || vi == 4u {
        c = vec2f(1.0, -1.0);
    } else if vi == 5u {
        c = vec2f(-1.0, -1.0);
    }
    var out: VsOut;
    out.pos = vec4f(c, 0.0, 1.0);
    out.uv = vec2f(0.0, 0.0);
    out.tint = vec4f(1.0, 1.0, 1.0, 1.0);
    out.sampling = vec4f(0.0, 1.0, 0.0, 0.0);
    return out;
}

// tier2: the SHIPPING pipeline shape (instance buffer bound + instanced
// draws) but the vertex position is hardcoded -- isolates the instanced
// draw mechanism itself from the buffer contents.
@vertex
fn vs_inst_hard(@builtin(vertex_index) vi: u32) -> VsOut {
    var px = vec2f(0.0, 0.0);
    if vi == 1u {
        px = vec2f(1920.0, 0.0);
    } else if vi == 2u || vi == 4u {
        px = vec2f(1920.0, 1080.0);
    } else if vi == 5u {
        px = vec2f(0.0, 1080.0);
    }
    let ndc = vec2f(px.x / DIAGNOSTIC_SIZE.x * 2.0 - 1.0, 1.0 - px.y / DIAGNOSTIC_SIZE.y * 2.0);
    var out: VsOut;
    out.pos = vec4f(ndc, 0.0, 1.0);
    out.uv = vec2f(0.0, 0.0);
    out.tint = vec4f(1.0, 1.0, 1.0, 1.0);
    out.sampling = vec4f(0.0, 1.0, 0.0, 0.0);
    return out;
}

// tier3+: the shipping vertex path (instance attributes drive geometry).
@vertex
fn vs(
    @builtin(vertex_index) vi: u32,
    @location(0) dst: vec4f,
    @location(1) uv: vec4f,
    @location(2) tint: vec4f,
    @location(3) texture_info: vec4f,
    @location(4) viewport_and_mask: vec2f,
) -> VsOut {
    var c = vec2f(0.0, 0.0);
    if vi == 1u {
        c = vec2f(1.0, 0.0);
    } else if vi == 2u || vi == 4u {
        c = vec2f(1.0, 1.0);
    } else if vi == 5u {
        c = vec2f(0.0, 1.0);
    }
    var px = dst.xy + c * dst.zw;
    let angle = texture_info.w;
    if angle != 0.0 {
        let d = (c - 0.5) * dst.zw;
        let cs = cos(angle);
        let sn = sin(angle);
        px = dst.xy + 0.5 * dst.zw + vec2f(cs * d.x - sn * d.y, sn * d.x + cs * d.y);
        // Give both backends the same 8-bit subpixel grid before rasterisation.
        // Slightly different rotated corners can shift the interpolated UVs.
        let subpixels = 256.0;
        px = round(px * subpixels) / subpixels;
    }
    let ndc = vec2f(px.x / viewport_and_mask.x * 2.0 - 1.0, 1.0 - px.y / 1080.0 * 2.0);
    var out: VsOut;
    out.single_channel = viewport_and_mask.y;
    out.pos = vec4f(ndc, 0.0, 1.0);
    out.uv = mix(uv.xy, uv.zw, c);
    out.tint = tint;
    // Axis-aligned sprites have a constant sampling footprint. Computing it
    // at the vertices keeps the full-screen static layer on one sample/pixel.
    let uv_per_pixel = (uv.zw - uv.xy) / max(abs(dst.zw), vec2f(0.00001));
    let footprint = abs(uv_per_pixel) * texture_info.xy;
    let longest = max(footprint.x, footprint.y);
    let shortest = max(min(footprint.x, footprint.y), 1.0);
    let taps = clamp(round(longest / shortest), 1.0, texture_info.z);
    let lod = log2(max(shortest, longest / taps));
    let major = select(vec2f(0.0, uv_per_pixel.y), vec2f(uv_per_pixel.x, 0.0), footprint.x >= footprint.y);
    out.sampling = vec4f(lod, taps, major);
    // Analytic sprites encode the shape in uv and use negative tap counts.
    if uv.w == -2000.0 {
        // The two ramp coordinates are evaluated at the top and bottom edges.
        out.uv = vec2f(mix(uv.x, uv.y, c.y), uv.z);
        out.sampling = vec4f(0.0, -2.0, 0.0, 0.0);
    } else if uv.w <= -999.0 {
        // Disc: the quad's own [-1, 1] square is the position.
        out.uv = c * 2.0 - 1.0;
        out.sampling = vec4f(uv.x, -1.0, uv.y, uv.z);
    }
    return out;
}

// Anti-aliased disc / ring / sector coverage at `p` in the quad's [-1, 1]
// square: the outer edge sits one pixel (`aa`, in square units) inside the
// quad, the inner edge at `inner` of the outer radius, the sector runs
// clockwise from 12 o'clock for `span` turns starting at `start` turns.
// Each edge fades over one pixel of signed distance.
fn disc_coverage(p: vec2f, start: f32, span: f32, inner: f32, aa: f32) -> f32 {
    let r = length(p);
    let outer = 1.0 - aa;
    var cov = clamp((outer - r) / aa + 0.5, 0.0, 1.0);
    if inner > 0.0 {
        cov *= clamp((r - inner * outer) / aa + 0.5, 0.0, 1.0);
    }
    if span < 1.0 {
        let tau = 6.28318530718;
        let quarter = 1.57079632679;
        var theta = atan2(p.x, -p.y);
        if theta < 0.0 {
            theta += tau;
        }
        var rel = theta - start * tau;
        rel = rel - floor(rel / tau) * tau;
        let end = span * tau;
        // Distance to the nearer edge ray, negative outside the sector.
        var d = -r * sin(min(min(rel - end, tau - rel), quarter));
        if rel <= end {
            d = r * sin(min(min(rel, end - rel), quarter));
        }
        cov *= clamp(d / aa + 0.5, 0.0, 1.0);
    }
    return cov;
}

@fragment
fn fs(in: VsOut) -> @location(0) vec4f {
    // Derivatives need uniform control flow: take them before any branch.
    let aa = fwidth(in.uv).x;
    let lod = in.sampling.x;
    let taps = in.sampling.y;
    if taps == -2.0 {
        // Mirror render::masks::Mask::coverage. FL has two linear slopes,
        // HD/FI have one softened edge and an opaque region.
        if in.uv.y < 0.0 {
            return in.tint * clamp(abs(in.uv.x) + in.uv.y, 0.0, 1.0);
        }
        let t = clamp(in.uv.x, 0.0, 1.0);
        return in.tint * mix(t, smoothstep(0.0, 1.0, t), in.uv.y);
    }
    if taps < 0.0 {
        return in.tint * disc_coverage(in.uv, in.sampling.x, in.sampling.z, in.sampling.w, aa);
    }
    if taps == 1.0 {
        let color = textureSampleLevel(tex, samp, in.uv, lod);
        return select(color, color.rrrr, in.single_channel > 0.0) * in.tint;
    }
    var color = vec4f(0.0);
    for (var i = 0.0; i < taps; i += 1.0) {
        let offset = ((i + 0.5) / taps - 0.5) * in.sampling.zw;
        color += textureSampleLevel(tex, samp, in.uv + offset, lod);
    }
    return select(color, color.rrrr, in.single_channel > 0.0) * in.tint / taps;
}
"#;

std::thread_local! {
    static RENDER_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

/// Render target pixels per virtual pixel on this thread: 2/3 at 720p,
/// 1 at 1080p or with 1080p supersampling, 2 at 2160p. Draw lists stay
/// in the virtual 1080-high space. CPU rasterisation of text, static
/// layers and thumbnails uses this scale.
pub fn render_scale() -> f32 {
    RENDER_SCALE.get()
}

/// Sets [`render_scale`] on this thread until dropped. An export holds one
/// before it opens its replay.
pub struct RenderScaleGuard(f32);

impl RenderScaleGuard {
    /// Both the native asset workers and WASM prepare images for the same canvas.
    pub(crate) fn for_preview(height: Option<u32>) -> Result<Self, &'static str> {
        let height = height.unwrap_or(1080);
        if !matches!(height, 540 | 720 | 1080 | 1440 | 2160) {
            return Err("unsupported preview height");
        }
        Ok(Self::set(height as f32 / 1080.0))
    }

    pub fn set(scale: f32) -> Self {
        Self(RENDER_SCALE.replace(scale))
    }
}

impl Drop for RenderScaleGuard {
    fn drop(&mut self) {
        RENDER_SCALE.set(self.0);
    }
}

/// The sprite shader for a target `scale` times the virtual viewport. The
/// viewport stays virtual; only what counts real pixels changes (the mip
/// level / tap footprint and the disc's one-pixel inset). At 1 this is
/// [`SHADER`] itself.
pub fn sprite_shader(scale: f32) -> std::borrow::Cow<'static, str> {
    if scale == 1.0 {
        return SHADER.into();
    }
    let mut source = SHADER.to_string();
    for (virtual_px, output_px) in [
        ("let subpixels = 256.0;", "let subpixels = 256.0 * RENDER_SCALE;"),
        ("max(abs(dst.zw), vec2f(0.00001))", "max(abs(dst.zw) * RENDER_SCALE, vec2f(0.00001))"),
        ("let outer = 1.0 - aa;", "let outer = 1.0 - aa * RENDER_SCALE;"),
    ] {
        debug_assert_eq!(source.matches(virtual_px).count(), 1, "{virtual_px}");
        source = source.replace(virtual_px, output_px);
    }
    format!("const RENDER_SCALE: f32 = {scale:?};\n{source}").into()
}

pub mod drawlist;
pub mod hub_draw;
pub mod mod_icons;
pub mod quad;
pub mod triangles;
pub mod results_draw;
pub mod score_meter;
pub mod scoreboard_draw;
pub mod songselect_art;
pub mod songselect_draw;
pub mod skin;

pub mod pipeline;
#[cfg(not(target_arch = "wasm32"))]
pub mod offscreen;

pub use drawlist::{build_frame_draw_list, Sprite, SpriteBlend};
pub use skin::{GpuSkin, GpuTextureMeta};

/// Render tiers of the black-canvas bisection harness (the JS G key cycles
/// CPU → 0 → 1 → 2 → 3 → CPU). Each tier adds exactly one suspect link of
/// the GPU pipeline, so "tier n lit, tier n+1 black" localises the fault:
/// 0 = surface/present/texture-chain only, 1 = + geometry/instancing/blend
/// (guaranteed-white sprites), 2 = + skin texture upload/bind (tap +
/// receptor path), 3 = the full draw list (LN path included) — shipping
/// behaviour.
pub const GPU_TIER_STATIC: u32 = 0;
pub const GPU_TIER_WHITE_RECEP: u32 = 1;
pub const GPU_TIER_TAPS: u32 = 2;
pub const GPU_TIER_FULL: u32 = 3;

/// Texture slot 0: a 1×1 opaque white texture. Solid-colour sprites
/// (fallback blocks) sample it through their premultiplied tint —
/// `white × tint` IS the premultiplied colour block.
pub const SLOT_WHITE: u32 = 0;
/// Texture slot 1: the CPU-generated static stage layer
/// ([`crate::render::StageRenderer::static_layer_rgba`]) re-uploaded
/// whenever its build key changes (canvas size / BG brightness / stage
/// layout+pan — the key lives in `render::StaticLayerKey`) — the
/// full-screen opaque base of every frame.
pub const SLOT_STATIC: u32 = 1;

/// `Sprite::uv[3]` of a disc sprite: the shader then draws an anti-aliased
/// disc, ring or sector instead of sampling, with `uv[0..3]` = start and
/// span (turns, clockwise from 12 o'clock) and the inner radius as a
/// fraction of the outer. See [`drawlist::disc_sprite`].
pub const DISC_MARK: f32 = -1000.0;
pub(crate) const MASK_MARK: f32 = -2000.0;

/// WebGPU texture-copy row alignment (`COPY_BYTES_PER_ROW_ALIGNMENT`): the
/// `bytes_per_row` of every MULTI-ROW texture copy must be a multiple of
/// 256. A shorter stride is a validation error — the copy is dropped and
/// the texture stays uninitialised (all-transparent): a skin whose 75px
/// receptors / 150px notes give unaligned rows uploads nothing and the
/// GPU preview goes black, with no error surfaced anywhere. Lives
/// here (not in the wasm-only pipeline) so the padding math is unit-
/// tested natively.
pub const COPY_BYTES_PER_ROW_ALIGNMENT: u32 = 256;

/// `bytes_per_row` of an rgba8 texture row `width_px` px wide, padded up
/// to [`COPY_BYTES_PER_ROW_ALIGNMENT`]. Already-aligned widths (the
/// 1280px static layer, 128px LN bodies) pass through unchanged.
pub fn padded_bytes_per_row(width_px: u32) -> u32 {
    (width_px.max(1) * 4).div_ceil(COPY_BYTES_PER_ROW_ALIGNMENT)
        * COPY_BYTES_PER_ROW_ALIGNMENT
}

/// Copy a tightly-packed rgba8 image (`width_px * height_px * 4` bytes)
/// into the padded staging layout `write_texture` needs whenever
/// [`padded_bytes_per_row`] exceeds `4 * width_px`: every row except the
/// last is followed by `bytes_per_row − 4*w` padding bytes (the last row
/// stays tight — WebGPU only requires the buffer to cover
/// `bpr*(h−1) + 4w`).
pub fn pad_rgba_rows(rgba: &[u8], width_px: u32, height_px: u32) -> Vec<u8> {
    let (w, h) = (width_px.max(1), height_px.max(1));
    let raw = (4 * w) as usize;
    let bpr = padded_bytes_per_row(w) as usize;
    debug_assert_eq!(rgba.len(), raw * h as usize, "rgba must be tightly packed");
    let mut out = vec![0u8; bpr * (h as usize - 1) + raw];
    for (row, src) in rgba.chunks_exact(raw).enumerate() {
        out[row * bpr..row * bpr + raw].copy_from_slice(src);
    }
    out
}

/// Diagnostics for the black-canvas bisection: one line describing a draw
/// list — sprite count, per-texture-slot histogram, and the full numeric
/// dump (dst/uv/tint, one decimal) of the first three sprites. The GPU
/// pipeline logs it on the first frame of every render tier; the JS host
/// mirrors "gpu:"-prefixed lines into the status bar. Pure so the format
/// is pinned by a native test.
pub fn format_sprite_dump(tier: u32, sprites: &[Sprite]) -> String {
    let mut slots: Vec<(u32, usize)> = Vec::new();
    for sp in sprites {
        match slots.iter_mut().find(|(s, _)| *s == sp.tex) {
            Some(entry) => entry.1 += 1,
            None => slots.push((sp.tex, 1)),
        }
    }
    let slots = slots
        .iter()
        .map(|(s, n)| format!("{s}:{n}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut line = format!("tier={tier} sprites={} slots={{{slots}}}", sprites.len());
    let f4 = |v: &[f32; 4]| v.iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>().join(",");
    for (i, sp) in sprites.iter().take(3).enumerate() {
        line.push_str(&format!(
            " s{i} dst=[{}] uv=[{}] tint=[{}]",
            f4(&sp.dst),
            f4(&sp.uv),
            f4(&sp.tint),
        ));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprite_shader_is_the_original_source_at_scale_one() {
        assert_eq!(sprite_shader(1.0), SHADER);
        assert!(matches!(sprite_shader(1.0), std::borrow::Cow::Borrowed(_)));
        let doubled = sprite_shader(2.0);
        assert!(doubled.starts_with("const RENDER_SCALE: f32 = 2.0;"));
        assert_eq!(doubled.matches("* RENDER_SCALE").count(), 3);
        assert!(doubled.contains("let subpixels = 256.0 * RENDER_SCALE;"));
    }

    #[test]
    fn render_scale_guard_restores_the_previous_scale() {
        assert_eq!(render_scale(), 1.0);
        {
            let _outer = RenderScaleGuard::set(2.0);
            assert_eq!(render_scale(), 2.0);
            assert_eq!(std::thread::spawn(render_scale).join().unwrap(), 1.0);
        }
        assert_eq!(render_scale(), 1.0);
    }

    #[test]
    fn padded_bytes_per_row_hits_webgpu_alignment() {
        assert_eq!(padded_bytes_per_row(1), 256);
        assert_eq!(padded_bytes_per_row(64), 256); // 256B exactly
        // Skin widths that fail their upload when unaligned:
        assert_eq!(padded_bytes_per_row(75), 512); // receptors/arrows → 300B
        assert_eq!(padded_bytes_per_row(150), 768); // @2x notes → 600B
        assert_eq!(padded_bytes_per_row(26), 256); // fit_to_max body → 104B
        // Aligned widths pass through unchanged:
        assert_eq!(padded_bytes_per_row(128), 512); // LN bodies
        assert_eq!(padded_bytes_per_row(1280), 5120); // static layer
        for w in 1..=1024 {
            let bpr = padded_bytes_per_row(w);
            assert_eq!(bpr % COPY_BYTES_PER_ROW_ALIGNMENT, 0);
            assert!(bpr >= 4 * w);
            assert!(bpr - 4 * w < COPY_BYTES_PER_ROW_ALIGNMENT);
        }
    }

    #[test]
    fn pad_rgba_rows_preserves_pixels_and_size() {
        // 3x2 → raw rows 12B, padded rows 256B; the last row stays tight.
        let rgba: Vec<u8> = (0..24).collect();
        let out = pad_rgba_rows(&rgba, 3, 2);
        assert_eq!(out.len(), 256 + 12);
        assert_eq!(&out[..12], &rgba[..12]);
        assert_eq!(&out[256..268], &rgba[12..24]);
        assert!(out[12..256].iter().all(|&b| b == 0)); // padding stays zero
        // An aligned width needs no staging at all (round-trips 1:1):
        let rgba = vec![7u8; 128 * 2 * 4];
        assert_eq!(pad_rgba_rows(&rgba, 128, 2), rgba);
    }

    #[test]
    fn sprite_dump_line_formats_slots_and_first_three() {
        let sp = |tex: u32, dst: [f32; 4]| Sprite {
            tex,
            tint: [1.0, 0.5, 0.25, 1.0],
            dst,
            uv: [0.0, 0.0, 1.0, 1.0],
            angle: 0.0,
            mode: SpriteBlend::Normal,
        };
        let list = vec![
            sp(SLOT_STATIC, [0.0, 0.0, 1920.0, 1080.0]),
            sp(7, [550.0, 138.0, 45.0, 45.0]),
        ];
        // Exact format (the status-mirrored diagnostic contract): count,
        // slot histogram, then up to three full numeric dumps at 1 decimal
        // (0.25 pins the rounding).
        assert_eq!(
            format_sprite_dump(GPU_TIER_TAPS, &list),
            "tier=2 sprites=2 slots={1:1,7:1} \
             s0 dst=[0.0,0.0,1920.0,1080.0] uv=[0.0,0.0,1.0,1.0] tint=[1.0,0.5,0.2,1.0] \
             s1 dst=[550.0,138.0,45.0,45.0] uv=[0.0,0.0,1.0,1.0] tint=[1.0,0.5,0.2,1.0]"
        );
        // Fewer than three sprites → dump just stops; empty list → bare prefix.
        assert_eq!(
            format_sprite_dump(GPU_TIER_STATIC, &list[..1]),
            "tier=0 sprites=1 slots={1:1} \
             s0 dst=[0.0,0.0,1920.0,1080.0] uv=[0.0,0.0,1.0,1.0] tint=[1.0,0.5,0.2,1.0]"
        );
        assert_eq!(format_sprite_dump(GPU_TIER_FULL, &[]), "tier=3 sprites=0 slots={}");
    }
}
