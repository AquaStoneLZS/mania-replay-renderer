//! Single-frame stage renderer.
//!
//! Renders one deterministic frame of mania gameplay with tiny-skia (pure
//! CPU 2D raster; decision D3: the SAME code renders preview frames and export
//! frames). Inputs: a [`crate::skin::LoadedSkin`], the chart's
//! [`crate::judge::NoteData`], and per-frame state (time, scroll speed,
//! pressed keys, hit/held sets from the judgement processor).
//!
//! Geometry: osu! playfield coordinates are a 640×480 space (skin.ini
//! values live there); they are scaled by `canvas_h / 480`. The stage is
//! either placed at the skin's ColumnStart (follow-skin, the UI default)
//! or centred plus a manual pan offset ([`stage_origin_x`]).
//!
//! Fallback layer 2 (decision D8) lives here: elements missing from the skin
//! or failing to decode render as flat colour blocks, so any key count
//! always renders.

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) mod lazer_cpu;
mod geometry;
mod light;
mod masks;
pub mod scroll;

pub(crate) use geometry::{HoldSpan, StageGeometry};
use light::LightBlend;
pub use masks::StageMasks;

use std::collections::HashSet;
use std::sync::Arc;

use tiny_skia::{Color, FilterQuality, Paint, Pixmap, PixmapPaint, Transform};

use crate::judge::{NoteCell, NoteData};
use crate::skin::{ElementKind, LoadedSkin};

/// osu! playfield height in skin coordinates. `pub(crate)`: the GPU
/// pipeline's draw-list builder mirrors draw()'s geometry against the same
/// constants.
pub(crate) const PLAYFIELD_H: f32 = 480.0;
/// Playfield width (skin.ini X values like ColumnStart live in this space).
pub(crate) const PLAYFIELD_W: f32 = 640.0;
/// Stable mania scroll is TIME-based and **HitPosition-independent**: a
/// note crosses the FULL 480-unit playfield in ≈13720/scroll-setting ms
/// (stable 实机录像反推: 13720 is the distance from the top to the max
/// hit position of 480); the skin's HitPosition only sets WHERE a note is
/// judged — i.e. how much of that travel is visible lead-in — never how
/// fast notes fall. Scaling by HitPosition instead would make every skin
/// fall at a different speed for the same setting and halve clamped-low
/// skins.
pub const SCROLL_TIME_MS: f32 = 13720.0;

/// Scroll speed in osu units per real millisecond for a resolved setting.
pub fn scroll_speed_px_per_ms(setting: f32) -> f32 {
    PLAYFIELD_H * setting / SCROLL_TIME_MS
}

/// Convert the real scroll speed to the chart clock used by the renderer.
pub fn chart_scroll_speed_px_per_ms(setting: f32, playback_rate: f32) -> f32 {
    scroll_speed_px_per_ms(setting) / playback_rate
}

/// Manual stage-pan limit in osu units (± from centre) — wide enough to
/// slide any common key count's stage edge to the canvas edge. The
/// frontend mirror is `STAGE_PAN_LIMIT` in src/js/core/loop.js (drawer
/// feeds it into the slider range); keep the two in sync.
pub const STAGE_PAN_LIMIT: f32 = 240.0;

/// Manual alpha is linear opacity, independent of the skin's alpha rules.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct LaneColours {
    pub mode: LaneColourMode,
    pub uniform: [u8; 4],
    pub individual: std::collections::BTreeMap<usize, Vec<Option<[u8; 4]>>>,
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LaneColourMode {
    Skin,
    Uniform,
    Individual,
}

type LaneOverrides = [Option<[u8; 4]>; crate::judge::MAX_KEYS];

/// Start with a fully dimmed gameplay background.
pub const DEFAULT_BG_BRIGHTNESS: f32 = 0.0;

/// Keep brightness suitable for both opacity and a floating-point cache key.
/// Non-finite input falls back to the default.
pub fn normalize_bg_brightness(value: f64) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0) as f32
    } else {
        DEFAULT_BG_BRIGHTNESS
    }
}

/// Stage left-edge X in **playfield space** (osu units, the 640-wide
/// baseline) — the one walk origin shared by CPU `draw`/`build_static_layer`
/// and the GPU draw list (pitfalls §10: the two pipeline implementations
/// must never drift).
///
/// Skin mode: skin X values (ColumnStart) live in **stable's screen space**,
/// NOT in the 640-wide playfield — stable normalises the window width to a
/// 480-tall space (16:9 → 854 wide, measured on live stable:
/// width = winW / (winH/480)) and the playfield is just the 640-wide
/// centre band of it. Folding into playfield space subtracts the playfield's
/// left edge in screen units (`origin_x / scale`); the pixel walk
/// `origin_x + stage_x·scale` then collapses to `skin_x · scale` — identical
/// to stable in the same window at ANY aspect ratio (a 4K skin's
/// ColumnStart 277 = centred in 854; pixel-calibrated against a live stable
/// screenshot).
///
/// Centred mode (manual): our own semantics — playfield-centred plus the
/// manual pan offset (see [`FrameParams::stage_pan_x`]).
pub(crate) fn stage_origin_x(
    stage_centered: bool,
    stage_pan_x: f32,
    canvas_w: u32,
    canvas_h: u32,
    total_w: f32,
    column_start: f32,
) -> f32 {
    if stage_centered {
        (PLAYFIELD_W - total_w) / 2.0 + stage_pan_x
    } else {
        let scale = canvas_h as f32 / PLAYFIELD_H;
        let origin_x = (canvas_w as f32 - PLAYFIELD_W * scale) / 2.0;
        column_start - origin_x / scale
    }
}

/// Each scene lays out at 1080 units high. Only the final raster scale
/// changes with preview or export resolution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Deserialize)]
pub enum AspectRatio {
    #[default]
    #[serde(rename = "16:9")]
    Wide16x9,
    #[serde(rename = "16:10")]
    Wide16x10,
    #[serde(rename = "4:3")]
    Standard4x3,
}

impl AspectRatio {
    pub fn from_size(width: u32, height: u32) -> Option<Self> {
        let (w, h) = (u64::from(width), u64::from(height));
        if h == 0 { return None; }
        if w * 9 == h * 16 { return Some(Self::Wide16x9); }
        if w * 10 == h * 16 { return Some(Self::Wide16x10); }
        if w * 3 == h * 4 { return Some(Self::Standard4x3); }
        None
    }

    pub fn width(self) -> u32 {
        match self {
            Self::Wide16x9 => 1920,
            Self::Wide16x10 => 1728,
            Self::Standard4x3 => 1440,
        }
    }

    pub fn canvas(self) -> [f32; 2] {
        [self.width() as f32, 1080.0]
    }
}

pub struct FrameParams {
    /// Absolute chart time, ms.
    pub now_ms: f32,
    /// Downward scroll speed in osu units/ms.
    pub scroll_px_per_ms: f32,
    pub canvas_w: u32,
    pub canvas_h: u32,
    /// true = centre the stage (+ `stage_pan_x`); false = follow the
    /// skin's ColumnStart. The UI switch drives this (default = follow
    /// skin); the CLI sets it via `--stage`.
    pub stage_centered: bool,
    /// Manual horizontal stage offset in osu units, applied ONLY to the
    /// centred position (the UI's manual mode): 0 = exactly centred.
    /// Finite values clamped to [`STAGE_PAN_LIMIT`] at the intake (wasm
    /// setter / CLI) — a NaN here would make the static-layer key compare
    /// unequal on every frame (rebuild + GPU re-upload per frame).
    pub stage_pan_x: f32,
    /// Bitmask of currently pressed columns.
    pub pressed: u16,
    /// Per-column ms elapsed since the last real hit (judge
    /// `Processor::hit_elapsed`, same axis as `update`'s chart_time — see
    /// the judge docs). Drives the `lightingN` hit flash; an EMPTY vec
    /// (test shorthand) means the feature is off. Indexed by column;
    /// [`NO_HIT`] marks "no recent hit".
    pub hit_elapsed_ms: Vec<f32>,
    /// Per-column lighting edge clocks (judge
    /// `Processor::light_fx_elapsed`): drives the lightingL and stage-light
    /// fades. Empty vecs (test shorthand) disable the fades.
    pub light_fx: LightFx,
    pub masks: StageMasks,
    /// hub HUD 快照（仅 GPU 管线绘制；决策 D11：hub 只铺 GPU）。None =
    /// hub 关闭（CPU 管线/测试 shorthand）——HUD 精灵整体缺席。
    pub hub: Option<crate::hub::HubSnapshot>,
    /// BG 显示亮度 0..1（stable 玩家"背景暗化"滑条；1.0 = 全亮）。
    /// 仅影响静态层的 BG 绘制（无 BG 时无意义）。
    pub bg_brightness: f32,
}

/// Lighting edge clocks, per column (see [`FrameParams::light_fx`]).
#[derive(Debug, Clone, Default)]
pub struct LightFx {
    /// ms since the column's hold-start edge — lightingL's fade-in clock
    /// AND frame clock (a re-grab restarts both, lazer ClearTransforms +
    /// GotoFrame(0) parity). `NO_HIT` = never.
    pub since_hold_start_ms: Vec<f32>,
    /// ms since the column's hold-release edge — lightingL's fade-out clock.
    pub since_hold_release_ms: Vec<f32>,
    /// ms since the column's key-release edge — stage-light fade/squash.
    pub since_key_release_ms: Vec<f32>,
}

/// Sentinel for "no recent hit on this column" in [`FrameParams::hit_elapsed_ms`].
pub const NO_HIT: f32 = f32::MAX;

/// A decoded skin texture; placeholder colour when the skin lacks the
/// element (fallback layer 2). `is2x` marks an `@2x` variant: draw helpers
/// that preserve aspect don't care, but absolute-size draws (stage hint)
/// must halve the pixel size back to skin units.
#[derive(Clone)]
struct Texture {
    pixmap: Option<Arc<Pixmap>>,
    /// Flat fallback colour per element kind.
    fallback: [u8; 4],
    is2x: bool,
    /// Fraction of pixels with visible opacity (alpha > 10), computed once
    /// at load. A cap whose coverage is negligible (投皮 skins hide their
    /// tail behind a fully transparent 1×1/128×1 image; some even carry
    /// ONE stray opaque texel on a 1000² canvas) cannot cover the
    /// body's seam overlap; an "any opaque pixel" test is fooled by exactly
    /// that stray texel.
    opaque_ratio: f32,
    /// Whether painting this texture can change any pixel in its blend mode,
    /// computed once at load alongside `opaque_ratio` — a per-call scan
    /// would walk the WHOLE bitmap on every draw call, a troll-sized body
    /// (128×40000) turning into megabytes of scanning per visible LN per
    /// frame.
    paints_any: bool,
}

/// All mutable inputs to the stable stage. The GPU upload version is
/// derived from cache misses. Keep the pan and brightness finite.
#[derive(Clone, Copy, PartialEq, Debug)]
struct StaticLayerKey {
    w: u32,
    h: u32,
    bg_brightness: f32,
    stage_centered: bool,
    stage_pan_x: f32,
    lane_overrides: LaneOverrides,
}

pub struct StageRenderer {
    skin_dir: std::path::PathBuf,
    layout: crate::skin::ManiaLayout,
    lane_overrides: LaneOverrides,
    keys: usize,
    textures: std::collections::HashMap<ElementKind, Texture>,
    /// Frame sequences (stable `-N` naming). An entry takes draw priority
    /// over the same kind's static texture; the frame INDEX is picked by
    /// the shared `skin::anim` module so CPU and GPU never drift.
    anims: std::collections::HashMap<ElementKind, ElementAnim>,
    /// Reused CPU canvas. The preview reads its RGBA pixels directly.
    frame: Option<Pixmap>,
    pending_lights: Vec<PendingLight>,
    /// Cached static stage layer (background/columns/lines/sides/hint):
    /// rebuilt only when its KEY changes and blitted per frame.
    static_layer: Option<Pixmap>,
    /// When set, the shared static layer holds a CPU-only lazer background.
    #[cfg(any(target_arch = "wasm32", test))]
    lazer_background: Option<lazer_cpu::BackgroundKey>,
    static_layer_key: StaticLayerKey,
    /// 静态层重建版本号：每次构建 +1。GPU 侧据此判定重传。**担保边界**：
    /// version 是重建的派生物不是独立失效源——新失效维度必须进
    /// ensure_static_layer 的 key（version 只负责 GPU 重传判定）。
    static_layer_version: u32,
    /// The GPU path's static layer is this times the canvas
    /// ([`crate::gpu::render_scale`] when built); the CPU path draws 1:1.
    render_scale: f32,
    /// Resident LN-body scratch, reused across holds and frames
    /// (grow-only, cleared before each use).
    scratch: Option<Pixmap>,
    /// 谱面 BG（hub 域 L0：伪键 __bg__.png；None = 无 BG，静态层维持
    /// 纯色填充）。解码一次，静态层重建时按亮度绘制。
    bg_image: Option<Arc<Pixmap>>,
}

/// One loaded frame sequence: decoded frames plus the element class's
/// timing (lazer per-piece frame-length rules, see `skin::anim::AnimTiming`).
struct ElementAnim {
    frames: Vec<Texture>,
    timing: crate::skin::anim::AnimTiming,
}


/// Decode image bytes into a premultiplied-RGBA8 [`Pixmap`]. `pub(crate)`:
/// the GPU pipeline builds its upload textures from the same decode path.
/// In the preview, decodes are cached by content and the native side may
/// send a cache marker in place of the bytes (`content_cache`).
pub(crate) fn decode_pixmap_bytes(bytes: &[u8]) -> Option<Arc<Pixmap>> {
    #[cfg(target_arch = "wasm32")]
    {
        use crate::content_cache::{self, preview};
        if let Some(key) = content_cache::marker_key(bytes) {
            let cached = preview::pixmap(key);
            if cached.is_none() {
                eprintln!("warning: cached image {key} is gone");
            }
            return cached;
        }
        let key = content_cache::key(bytes);
        if let Some(cached) = preview::pixmap(&key) {
            return Some(cached);
        }
        let pixmap = Arc::new(decode_pixmap_uncached(bytes)?);
        preview::store_pixmap(key, Arc::clone(&pixmap));
        Some(pixmap)
    }
    #[cfg(not(target_arch = "wasm32"))]
    decode_pixmap_uncached(bytes).map(Arc::new)
}

pub(crate) fn decode_pixmap_uncached(bytes: &[u8]) -> Option<Pixmap> {
    let rgba = image::load_from_memory(bytes).ok()?.into_rgba8();
    let size = tiny_skia::IntSize::from_wh(rgba.width(), rgba.height())?;
    let mut data = rgba.into_raw();
    // Hand the decoder's allocation to tiny-skia. Keep truncating the product.
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u32;
        for channel in &mut px[..3] {
            *channel = ((*channel as u32 * a) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, size)
}

/// Resolved names include the skin layer. Share unmodified pixels across
/// the CPU and GPU tables only while building one session.
pub(crate) struct SkinPixels<'a> {
    probe: crate::skin::elements::Probe<'a>,
    files: std::collections::HashMap<String, Option<Arc<Pixmap>>>,
}

impl<'a> SkinPixels<'a> {
    pub(crate) fn new(probe: crate::skin::elements::Probe<'a>) -> Self {
        Self { probe, files: Default::default() }
    }

    pub(crate) fn get(&mut self, name: &str) -> Option<Arc<Pixmap>> {
        if let Some(pm) = self.files.get(name) {
            return pm.clone();
        }
        let pm = (self.probe)(name).and_then(|bytes| decode_pixmap_bytes(&bytes));
        self.files.insert(name.to_owned(), pm.clone());
        pm
    }

    pub(crate) fn element(&mut self, kind: &ElementKind, name: &str) -> Option<Arc<Pixmap>> {
        self.get(name).or_else(|| {
            eprintln!("warning: element {kind:?} failed to decode ({name}), using fallback colour");
            None
        })
    }
}

/// Element texture + its load-time metadata (fallback colour, @2x marker,
/// opacity stats). One source of truth for statics and animation frames
/// alike.
fn build_texture(kind: &ElementKind, name: &str, pixmap: Option<Arc<Pixmap>>) -> Texture {
    let fallback = fallback_color(kind);
    let is2x = name.to_lowercase().contains("@2x");
    let opaque_ratio = pixmap.as_ref().map_or(1.0, |pm| {
        let d = pm.data();
        let n = d.len() / 4;
        if n == 0 {
            1.0
        } else {
            d.chunks_exact(4).filter(|px| px[3] > 10).count() as f32 / n as f32
        }
    });
    // For a multiplicative stage light, premultiplied white (RGB = A)
    // stays white through bilinear sampling and fading, so its factor
    // is 255 / 255. All other elements still count any nonzero alpha.
    let paints_any = pixmap
        .as_ref()
        .map(|pm| {
            let (pixels, _) = pm.data().as_chunks::<4>();
            if matches!(kind, ElementKind::StageLight) {
                pixels.iter().any(|px| *px != [px[3]; 4])
            } else {
                pixels.iter().any(|px| px[3] > 0)
            }
        })
        .unwrap_or(true); // fallback colour block paints
    Texture { pixmap, fallback, is2x, opaque_ratio, paints_any }
}

fn blend_light(
    pm: &mut Pixmap,
    src: &Pixmap,
    dst_x: f32,
    dst_y: f32,
    dst_w: f32,
    dst_h: f32,
    mode: LightBlend,
    alpha: f32,
) {
    let tile = [0, 0, pm.width() as usize, pm.height() as usize];
    light::blend(
        pm.data_mut(),
        tile,
        src.data(),
        [src.width() as usize, src.height() as usize],
        0,
        [dst_x, dst_y, dst_w, dst_h],
        mode,
        alpha,
    );
}

/// Keep the selected animation frame alive while the preview processes row bands.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
struct PendingLight {
    src: Arc<Pixmap>,
    rect: [f32; 4],
    alpha: f32,
}

impl StageRenderer {
    /// Decode every element the skin provides; remember a fallback colour
    /// for the rest (fallback layer 2 — never fails to render). Element
    /// bytes come from a probe over the found file NAMES (relative to the
    /// skin root) — the native host reads the filesystem, the wasm preview
    /// reads its byte map.
    pub fn new(skin: &LoadedSkin) -> StageRenderer {
        let skin_dir = skin.skin_dir.clone();
        let probe = |name: &str| std::fs::read(skin_dir.join(name)).ok();
        StageRenderer::with_probe(skin, &probe)
    }

    pub fn with_probe(skin: &LoadedSkin, probe: &dyn Fn(&str) -> Option<Vec<u8>>) -> StageRenderer {
        Self::with_pixels(skin, &mut SkinPixels::new(probe))
    }

    pub(crate) fn with_pixels(skin: &LoadedSkin, pixels: &mut SkinPixels<'_>) -> StageRenderer {
        // Skip animated kinds in the static table, not their file names.
        // Another element may use one of the frames as a static image.
        let mut anims: std::collections::HashMap<ElementKind, ElementAnim> =
            std::collections::HashMap::new();
        for (kind, frames) in &skin.anims {
            if frames.is_empty() {
                continue;
            }
            let count = frames.len();
            let timing =
                crate::skin::anim::timing_for(kind, count, &skin.layout);
            let decoded: Vec<Texture> = frames
                .iter()
                .map(|name| {
                    let name = name.to_string_lossy().to_string();
                    let pixmap = pixels.element(kind, &name);
                    build_texture(kind, &name, pixmap)
                })
                .collect();
            anims.insert(kind.clone(), ElementAnim { frames: decoded, timing });
        }

        let mut textures = std::collections::HashMap::new();
        for (kind, name) in &skin.found {
            if anims.contains_key(kind) {
                continue;
            }
            let name = name.to_string_lossy();
            let pixmap = pixels.element(kind, &name);
            textures.insert(kind.clone(), build_texture(kind, &name, pixmap));
        }
        // 谱面 BG（hub 域 L0：伪键 __bg__.png；None = 无 BG）。
        let bg_image = pixels.get("__bg__.png");
        StageRenderer {
            skin_dir: skin.skin_dir.clone(),
            layout: skin.layout.clone(),
            lane_overrides: [None; crate::judge::MAX_KEYS],
            keys: skin.layout.keys,
            textures,
            anims,
            bg_image,
            frame: None,
            pending_lights: Vec::new(),
            static_layer: None,
            #[cfg(any(target_arch = "wasm32", test))]
            lazer_background: None,
            static_layer_key: StaticLayerKey {
                w: 0,
                h: 0,
                bg_brightness: 0.0,
                stage_centered: false,
                stage_pan_x: 0.0,
                lane_overrides: [None; crate::judge::MAX_KEYS],
            },
            static_layer_version: 0,
            render_scale: crate::gpu::render_scale(),
            scratch: None,
        }
    }

    pub(crate) fn lane_overrides(&self) -> &[Option<[u8; 4]>] {
        &self.lane_overrides
    }

    pub fn set_lane_colours(&mut self, colours: &LaneColours) {
        let lanes = &mut self.lane_overrides;
        lanes.fill(None);
        match colours.mode {
            LaneColourMode::Skin => {}
            LaneColourMode::Uniform => lanes.fill(Some(colours.uniform)),
            LaneColourMode::Individual => {
                let Some(values) = colours.individual.get(&self.keys) else { return };
                let count = values.len().min(lanes.len());
                lanes[..count].copy_from_slice(&values[..count]);
            }
        }
    }

    /// Lazer source: osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyStageBackground.cs
    /// and osu.Game/Skinning/LegacyColourCompatibility.cs (ApplyWithDoubledAlpha).
    /// Skin alpha affects both the drawable and its colour. Round once to RGBA8.
    pub(crate) fn skin_lane_colour(&self, column: usize) -> [u8; 4] {
        let [r, g, b, a] = self.layout.column_colours.get(column).copied().unwrap_or([0, 0, 0, 255]);
        let a = u16::from(a);
        [r, g, b, ((a * a + 127) / 255) as u8]
    }

    /// Hit position in skin units (window-math input for the frame's
    /// visible-row range, see `judge::NoteData::visible_end_row`).
    pub fn hit_position(&self) -> f32 {
        self.layout.hit_position as f32
    }

    /// GPU path: the cached static stage layer, built for `p` if its KEY
    /// changed (see [`StaticLayerKey`] — [`Self::ensure_static_layer`]).
    /// Fully opaque and canvas-sized; the GPU path uploads it as one
    /// texture instead of blitting. Read-only access to the same cache:
    /// [`Self::cached_static_layer`].
    pub fn static_layer_rgba(&mut self, p: &FrameParams) -> &[u8] {
        self.ensure_static_layer(p, self.render_scale);
        self.static_layer
            .as_ref()
            .map(|l| l.data())
            .unwrap_or(&[])
    }

    fn ensure_static_layer(&mut self, p: &FrameParams, scale: f32) {
        // A CPU lazer background may have replaced a matching stable layer.
        // Rebuild it and bump the GPU upload version through the normal path.
        #[cfg(any(target_arch = "wasm32", test))]
        if self.lazer_background.take().is_some() {
            self.static_layer = None;
        }
        debug_assert!(p.stage_pan_x.is_finite(), "static-layer pan key must be finite");
        let brightness = normalize_bg_brightness(f64::from(p.bg_brightness));
        let [w, h] = [p.canvas_w, p.canvas_h].map(|v| (v as f32 * scale).round() as u32);
        let key = StaticLayerKey {
            w,
            h,
            bg_brightness: brightness,
            stage_centered: p.stage_centered,
            stage_pan_x: p.stage_pan_x,
            lane_overrides: self.lane_overrides,
        };
        let stale = self.static_layer.as_ref().map_or(true, |l| {
            l.width() != w
                || l.height() != h
                || self.static_layer_key != key
        });
        if stale {
            self.static_layer = Some(self.build_static_layer(p, (w, h), brightness));
            self.static_layer_key = key;
            self.static_layer_version = self.static_layer_version.wrapping_add(1);
        }
    }

    /// GPU path: the already-built static layer, if any (`framePrepareGpu`
    /// ensures it exists before `gpuDraw` reads it — no `&mut` needed at
    /// submit time). Fourth item = rebuild VERSION: the GPU pipeline uses
    /// it as the re-upload key.
    pub fn cached_static_layer(&self) -> Option<(&[u8], u32, u32, u32)> {
        #[cfg(any(target_arch = "wasm32", test))]
        if self.lazer_background.is_some() {
            return None;
        }
        self.static_layer
            .as_ref()
            .map(|l| (l.data(), l.width(), l.height(), self.static_layer_version))
    }

    /// Row-visit upper bound used by `draw`'s break condition, as units:
    /// hit + canvas_h/scale + 2*PLAYFIELD_H. The canvas term collapses
    /// (canvas_h/scale == PLAYFIELD_H), so this is a per-skin constant.
    pub fn horizon_units(&self) -> f32 {
        self.layout.hit_position as f32 + 3.0 * PLAYFIELD_H
    }

    fn texture(&self, kind: &ElementKind) -> Option<&Texture> {
        self.textures.get(kind)
    }

    /// Frame-aware lookup: an animated kind picks its frame by elapsed
    /// time via the shared `skin::anim::frame_index` (the GPU draw list
    /// calls the same function — never drift); static kinds fall through
    /// to the plain texture map.
    fn texture_anim(&self, kind: &ElementKind, elapsed_ms: f32) -> Option<&Texture> {
        if let Some(anim) = self.anims.get(kind) {
            let idx = crate::skin::anim::frame_index(anim.frames.len(), anim.timing, elapsed_ms);
            return anim.frames.get(idx);
        }
        self.textures.get(kind)
    }

    /// Render one frame into a fresh Pixmap (native CLI/tests).
    pub fn render(
        &mut self,
        notes: &NoteData,
        hidden: &HashSet<(usize, usize)>,
        held: &HashSet<(usize, usize)>,
        reheld: &HashSet<(usize, usize)>,
        dropped: &HashSet<(usize, usize)>,
        missed: &HashSet<(usize, usize)>,
        p: &FrameParams,
    ) -> Pixmap {
        let mut pm = Pixmap::new(p.canvas_w, p.canvas_h).unwrap();
        self.draw(&mut pm, notes, hidden, held, reheld, dropped, missed, p, None);
        pm
    }

    /// Draw into the resident canvas. Compositing over an opaque base keeps
    /// alpha at 255, so the premultiplied pixels are already straight RGBA.
    pub fn render_into(
        &mut self,
        notes: &NoteData,
        hidden: &HashSet<(usize, usize)>,
        held: &HashSet<(usize, usize)>,
        reheld: &HashSet<(usize, usize)>,
        dropped: &HashSet<(usize, usize)>,
        missed: &HashSet<(usize, usize)>,
        p: &FrameParams,
    ) {
        self.render_cpu(notes, hidden, held, reheld, dropped, missed, p, false);
    }

    fn take_cpu_frame(&mut self, p: &FrameParams) -> Pixmap {
        self.frame.take()
            .filter(|pm| pm.width() == p.canvas_w && pm.height() == p.canvas_h)
            .unwrap_or_else(|| Pixmap::new(p.canvas_w, p.canvas_h).expect("frame buffer allocation"))
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn render_lazer_cpu(
        &mut self,
        p: &FrameParams,
        skin: &crate::gpu::GpuSkin,
        quads: &[crate::gpu::quad::Quad],
        layers: &[crate::gpu::quad::BlurLayer],
    ) {
        self.pending_lights.clear();
        let mut pm = self.take_cpu_frame(p);
        lazer_cpu::draw(
            &mut pm,
            skin,
            quads,
            layers,
            &mut self.static_layer,
            &mut self.lazer_background,
        );
        self.frame = Some(pm);
    }

    pub(crate) fn render_cpu(
        &mut self,
        notes: &NoteData,
        hidden: &HashSet<(usize, usize)>,
        held: &HashSet<(usize, usize)>,
        reheld: &HashSet<(usize, usize)>,
        dropped: &HashSet<(usize, usize)>,
        missed: &HashSet<(usize, usize)>,
        p: &FrameParams,
        split: bool,
    ) {
        let mut pm = self.take_cpu_frame(p);
        let mut lights = std::mem::take(&mut self.pending_lights);
        lights.clear();
        self.draw(
            &mut pm,
            notes,
            hidden,
            held,
            reheld,
            dropped,
            missed,
            p,
            // The fullscreen mask must darken the additive lights as well.
            (split && !p.masks.mods.has(crate::mods::bits::FLASHLIGHT)).then_some(&mut lights),
        );
        self.pending_lights = lights;
        self.frame = Some(pm);
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn cpu_frame(&self) -> Option<&Pixmap> {
        self.frame.as_ref()
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn cpu_frame_mut(&mut self) -> Option<&mut Pixmap> {
        self.frame.as_mut()
    }

    /// Each command is [RGBA pointer, width, height, x, y, w, h, alpha].
    /// A band appends [first source row, exclusive end row] to each command.
    /// Read the pixels before replacing the frame or freeing the session.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn light_commands(&self, band: Option<(usize, usize)>) -> Vec<f64> {
        let tile = if let Some((start, end)) = band {
            let Some(pm) = &self.frame else {
                return Vec::new();
            };
            let end = end.min(pm.height() as usize);
            if start >= end {
                return Vec::new();
            }
            Some([0, start, pm.width() as usize, end - start])
        } else {
            None
        };
        let command_len = if tile.is_some() { 10 } else { 8 };
        let mut out = Vec::with_capacity(self.pending_lights.len() * command_len);
        for light in &self.pending_lights {
            let src = &light.src;
            let rows = if let Some(tile) = tile {
                let Some(rows) =
                    light::source_rows(tile, light.rect, light.alpha, src.height() as usize)
                else {
                    continue;
                };
                Some(rows)
            } else {
                None
            };
            out.extend([
                src.data().as_ptr() as usize as f64,
                src.width() as f64,
                src.height() as f64,
            ]);
            out.extend(light.rect.map(f64::from));
            out.push(f64::from(light.alpha));
            if let Some([first, end]) = rows {
                out.extend([first as f64, end as f64]);
            }
        }
        out
    }

    /// Composite an unprocessed band once, in the original draw order.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn blend_cpu_rows(&mut self, start: usize, end: usize) {
        let Some(pm) = self.frame.as_mut() else {
            return;
        };
        let end = end.min(pm.height() as usize);
        if start >= end {
            return;
        }
        let width = pm.width() as usize;
        let tile = [0, start, width, end - start];
        let rows = &mut pm.data_mut()[start * width * 4..end * width * 4];
        for light in &self.pending_lights {
            let src = &light.src;
            light::blend(
                rows,
                tile,
                src.data(),
                [src.width() as usize, src.height() as usize],
                0,
                light.rect,
                LightBlend::Additive,
                light.alpha,
            );
        }
    }

    fn draw_lanes(&self, pm: &mut Pixmap, geometry: &StageGeometry) {
        let height = pm.height() as f32;
        let line_width = self.layout.column_line_width.first().copied().unwrap_or(2.0);
        let mut edges = Vec::with_capacity(self.keys + 1);
        let mut last_right = 0.0;
        for (i, (left, right)) in geometry.edges().enumerate() {
            edges.push(left);
            last_right = right;
            // A shared pixel boundary avoids antialiasing seams over a visible background.
            let (left, right) = (left.round(), right.round());
            let [r, g, b, a] =
                self.lane_overrides.get(i).copied().flatten().unwrap_or_else(|| self.skin_lane_colour(i));
            if a == 0 || right <= left {
                continue;
            }
            let rect = tiny_skia::Rect::from_ltrb(left, 0.0, right, height).unwrap();
            let mut paint = Paint::default();
            paint.set_color_rgba8(r, g, b, a);
            pm.fill_rect(rect, &paint, Transform::identity(), None);
        }

        if line_width <= 0.0 {
            return;
        }
        edges.push(last_right);
        let [r, g, b, a] = self.layout.column_line_colour;
        let mut line = Paint::default();
        line.set_color_rgba8(r, g, b, a);
        // The same minimum line width applies whichever pipeline built the cache.
        let width = (line_width * geometry.scale).max(self.render_scale);
        for edge in edges {
            let rect = tiny_skia::Rect::from_xywh(edge - width / 2.0, 0.0, width, height).unwrap();
            pm.fill_rect(rect, &line, Transform::identity(), None);
        }
    }

    fn build_static_layer(
        &self,
        p: &FrameParams,
        (canvas_w, canvas_h): (u32, u32),
        brightness: f32,
    ) -> Pixmap {
        let mut pm = Pixmap::new(canvas_w, canvas_h).expect("static layer allocation");
        match self.bg_image.as_deref() {
            Some(bg) => {
                pm.fill(Color::from_rgba8(0, 0, 0, 255));
                let bw = bg.width() as f32;
                let bh = bg.height() as f32;
                let cover = (canvas_w as f32 / bw).max(canvas_h as f32 / bh);
                let w = bw * cover;
                let h = bh * cover;
                let mut paint = PixmapPaint::default();
                paint.opacity = brightness;
                paint.quality = FilterQuality::Bilinear;
                let dx = ((canvas_w as f32 - w) / 2.0).round();
                let dy = ((canvas_h as f32 - h) / 2.0).round();
                pm.draw_pixmap(
                    0,
                    0,
                    bg.as_ref(),
                    &paint,
                    Transform::from_translate(dx, dy).pre_scale(cover, cover),
                    None,
                );
            }
            None => pm.fill(Color::from_rgba8(10, 10, 12, 255)),
        }

        let geometry = StageGeometry::new(&self.layout, p, canvas_w, canvas_h);
        self.draw_lanes(&mut pm, &geometry);
        let scale = geometry.scale;
        let hit_y = self.layout.hit_position as f32 * scale;
        let stage_px_x = geometry.pixel_x(0.0);
        let stage_px_w = geometry.total_w * scale;
        // Stage side pieces: fit the canvas height, width follows aspect.
        // Stage side images live in stable's 768px-tall screen space: the
        // width keeps the texture's own pixels (converted to osu units by
        // 480/768), the height is stretched to the playfield height (lazer
        // LegacyStageBackground: Scale = (1, DrawHeight/Height), whose
        // space is 768 tall). For panels designed ~768 tall (one skin's
        // 800×770 art) this is visually aspect-preserving; an 8×768
        // sliver stays a sliver.
        if let Some(t) = self.texture(&ElementKind::StageLeft) {
            if let Some(src) = &t.pixmap {
                let div = if t.is2x { 2.0 } else { 1.0 };
                let w = src.width() as f32 * scale / div * (PLAYFIELD_H / 768.0);
                // Right edge flush with the stage's left edge — stable shows
                // no gap between the side art and the columns.
                draw_texture_scaled(&mut pm, t, stage_px_x - w, 0.0, w, canvas_h as f32);
            }
        }
        if let Some(t) = self.texture(&ElementKind::StageRight) {
            if let Some(src) = &t.pixmap {
                let div = if t.is2x { 2.0 } else { 1.0 };
                let w = src.width() as f32 * scale / div * (PLAYFIELD_H / 768.0);
                draw_texture_scaled(&mut pm, t, stage_px_x + stage_px_w, 0.0, w, canvas_h as f32);
            }
        }
        // Judgement line (stage hint): stage-wide, aspect preserved,
        // TEXTURE CENTRE on the hit position.
        if let Some(t) = self.texture(&ElementKind::StageHint) {
            // stable stretches the hint across the stage width and keeps
            // the texture at its own size vertically (no Y
            // scaling; strip thickness / column width ≈ 14/75 on a measured
            // skin). Anchor: wiki — "The judgement line is drawn in the
            // centre of the image"; lazer LegacyHitTarget Origin=CentreLeft
            // on the HitPosition line. Pixel-verified against stable glow
            // art (content bottom ≠ texture centre — a "content bottom"
            // rule overlit/gobbled the line depending on the art's bottom
            // padding).
            let h = match (&t.pixmap, t.is2x) {
                (Some(src), false) => src.height() as f32 * scale,
                (Some(src), true) => src.height() as f32 * scale / 2.0,
                (None, _) => 6.0 * scale,
            };
            draw_texture_scaled(&mut pm, t, stage_px_x, hit_y - h / 2.0, stage_px_w, h);
        }
        // osu 官方 wiki (Skinning/skin.ini) and lazer 源码:
        // osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyHitTarget.cs.
        // The optional box starts at the hint centre and is one 768-space unit tall.
        if self.layout.judgement_line {
            let height = canvas_h as f32 / 768.0;
            if let Some(rect) = tiny_skia::Rect::from_xywh(stage_px_x, hit_y, stage_px_w, height) {
                let [r, g, b, a] = self.layout.judgement_line_colour;
                let alpha = if a == 0 { 255 } else { a };
                let mut line = Paint::default();
                line.set_color_rgba8(r, g, b, (f32::from(alpha) * 0.9).round() as u8);
                pm.fill_rect(rect, &line, Transform::identity(), None);
            }
        }

        pm
    }

    fn draw(
        &mut self,
        pm: &mut Pixmap,
        notes: &NoteData,
        hidden: &HashSet<(usize, usize)>,
        held: &HashSet<(usize, usize)>,
        reheld: &HashSet<(usize, usize)>,
        dropped: &HashSet<(usize, usize)>,
        missed: &HashSet<(usize, usize)>,
        p: &FrameParams,
        mut deferred: Option<&mut Vec<PendingLight>>,
    ) {
        // Static stage layer (background + columns + lines + side pieces +
        // hint): rebuilt only when its KEY changes (see ensure_static_layer),
        // blitted per frame.
        self.ensure_static_layer(p, 1.0);
        if let Some(layer) = self.static_layer.as_ref() {
            // The static layer is fully opaque and canvas-sized: a plain
            // byte copy equals the identity-translate source-over blit
            // exactly (src a=255 ⇒ dst = src, no rounding) at memcpy speed
            // instead of tiny-skia's per-pixel composite — measured 3.7ms
            // vs ~0.3ms per frame at 1280×720, the single largest fixed
            // cost of a preview frame.
            debug_assert_eq!((layer.width(), layer.height()), (pm.width(), pm.height()));
            if layer.width() == pm.width() && layer.height() == pm.height() {
                pm.data_mut().copy_from_slice(layer.data());
            } else {
                let paint = PixmapPaint::default();
                pm.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), None);
            }
        }

        let geometry = StageGeometry::new(&self.layout, p, p.canvas_w, p.canvas_h);
        let col_x_px = geometry.column_positions();
        let scale = geometry.scale;
        let widths = &geometry.widths;

        // --- stage light (pressed column glow) -----------------------------
        // Geometry per lazer LegacyColumnBackground: width = the column,
        // height = the texture's own (1x px / 1.6 units), BOTTOM edge on
        // LightPosition (top-measured like HitPosition) — NOT the full
        // canvas. Press: instant full bright; release: 250ms fade + vertical
        // squash toward the bottom edge (lazer's hardcoded 250ms; lazer
        // source's own TODO suspects stable uses 40000/BPM — not yet
        // confirmed against live stable).
        // Missing art draws nothing (multiplicative fallback would darken
        // the column; stable falls back to default-skin art we don't ship).
        if let Some(tex) = self.texture_anim(&ElementKind::StageLight, p.now_ms) {
            if tex.paints_any {
                if let Some(src) = tex.pixmap.as_ref() {
                    let tex_h_1x = src.height() as f32 / if tex.is2x { 2.0 } else { 1.0 };
                    let full_h = tex_h_1x / 1.6 * scale;
                    let bottom = self.layout.light_position as f32 * scale;
                    for (k, &x) in col_x_px.iter().enumerate() {
                        let (alpha, squash) = if (p.pressed >> k) & 1 == 1 {
                            (1.0, 1.0)
                        } else {
                            match p.light_fx.since_key_release_ms.get(k).copied() {
                                Some(t) if t < 250.0 => (1.0 - t / 250.0, 1.0 - t / 250.0),
                                _ => continue,
                            }
                        };
                        let h = full_h * squash;
                        if h >= 0.5 {
                            blend_light(
                                pm,
                                src,
                                x,
                                bottom - h,
                                widths[k] as f32 * scale,
                                h,
                                LightBlend::Multiplicative,
                                alpha,
                            );
                        }
                    }
                }
            }
        }

        // --- receptors (KeysUnderNotes: 1 → under the notes) -------------
        if self.layout.keys_under_notes {
            self.draw_receptors(pm, &col_x_px, widths, scale, p);
        }

        // --- barlines (measure lines) ------------------------------------
        // Under everything dynamic (stable draws them into the playfield
        // below notes/receptors): full stage width, pure ColourBarline
        // rects scrolling with the notes. Height: wiki default 1.2 — the
        // one size key consumed WITHOUT the stable ×1.6 (lazer stores it
        // raw in the 768-unit stage) → /1.6 in our 480-unit space.
        // Centre-anchored on the note-scroll formula; like notes, lines
        // past the judgement line keep falling off the canvas bottom.
        let bl_h = (self.layout.barline_height / 1.6 * scale).max(1.0);
        let lc = self.layout.barline_colour;
        let hit_u = self.layout.hit_position as f32;
        let sp = p.scroll_px_per_ms;
        // SV: distance-domain window + position (ΔD in normalized units,
        // ×sp = px).
        let now_f = p.now_ms as f64;
        let first_bl = notes.barlines.partition_point(|&t| {
            notes.scroll.dist_between(now_f, t) * (sp as f64)
                < hit_u as f64 - p.canvas_h as f64 / scale as f64 - bl_h as f64
        });
        let stage_l = col_x_px[0];
        let stage_r = col_x_px[col_x_px.len() - 1] + widths[widths.len() - 1] as f32 * scale;
        for &t in &notes.barlines[first_bl..] {
            let cy = (hit_u - notes.scroll.dist_between(now_f, t) as f32 * sp) * scale;
            if cy < -bl_h {
                break;
            }
            fill_block(pm, stage_l, cy - bl_h / 2.0, stage_r - stage_l, bl_h, lc);
        }

        // --- notes -------------------------------------------------------
        // Column x positions (px) were computed in the background walk.
        let height_width = self.layout.note_height_width(widths) * scale;
        let speed = p.scroll_px_per_ms;
        let first_visible = notes.first_visible_row(p.now_ms, speed, self.layout.hit_position as f32);
        // Upper bound: past this row time the head is more than a full
        // screen above the canvas top — its draws (and everything later,
        // rows being time-sorted) would be rejected off-screen. 2x
        // playfield of margin absorbs any cap aspect.
        let horizon_units = self.layout.hit_position as f32
            + p.canvas_h as f32 / scale
            + 2.0 * PLAYFIELD_H;
        // SV: rows are placed by scroll DISTANCE (normalized ΔD × speed =
        // 480-units); a uniform chart's map is a single constant segment,
        // making ΔD == Δt — i.e. the plain linear model.
        let units_per_norm = speed;
        let now_f = p.now_ms as f64;
        let dist_row = |t: f32| notes.scroll.dist_between(now_f, t as f64) as f32;
        for (ri, row) in notes.rows.iter().enumerate().skip(first_visible) {
            if dist_row(row.time) * units_per_norm > horizon_units {
                break;
            }
            for (k, cell) in row.cells.iter().enumerate() {
                let is_hold_head = *cell == NoteCell::HoldHead;
                if *cell == NoteCell::Nothing || *cell == NoteCell::HoldTail {
                    continue;
                }
                let is_hidden = hidden.contains(&(ri, k));
                // A hidden tap is skipped on hit. LN heads are NOT (yet):
                // the head sprite lives from its hit until the hold ENDS —
                // pinned at the line while cleanly held, falling freely
                // before its time. Once the hold is over (tail finished →
                // vanishes entirely; released/re-grabbed → head stays gone)
                // the branches below decide; nothing scrolls out finished.
                if is_hidden && !is_hold_head {
                    continue;
                }
                let col_w = widths[k] as f32 * scale;
                let col_x = col_x_px[k];
                // miss 灰化：caps 按（未命中且过各自晚窗的）视觉 miss
                // 集合；LN body/tail 还看断连（dropped，stable hold break
                // 同灰）与尾件 formal miss。重抓 latched 头由后续闸门隐藏，
                // 灰分支不会画到它。
                let dropped_note = dropped.contains(&(ri, k));
                let head_missed = missed.contains(&(ri, k));
                let tail_missed = notes.tail_row[ri][k] >= 0
                    && missed.contains(&(notes.tail_row[ri][k] as usize, k));
                let body_gray = dropped_note || head_missed || tail_missed;

                // Head Y. Notes FALL: a future note sits ABOVE the line
                // (smaller y); ANCHOR = the cap's BOTTOM edge (the hit
                // moment is when the bottom touches the judgement line).
                // Free fall is the single source of truth for every LN
                // state: a cleanly-held head clamps at the line (an early
                // press keeps falling to it and freezes there, a late
                // press snaps back up to it — min() does both); a dropped
                // or re-grabbed head never clamps and keeps falling past
                // the line (stable keeps that free-fall position — lazer's
                // sticky `DroppedHoldAfter` matches it).
                let head_free_units = self.layout.hit_position as f32
                    - dist_row(row.time) * units_per_norm;
                let holding = held.contains(&(ri, k));
                let reheld_note = reheld.contains(&(ri, k));
                // A released hold's head sprite is gone for good (caught
                // once, then dropped — stable behaviour: a released
                // short LN reads as "hit then vanished", not a falling
                // head); body and tail keep free-falling. Same never-return
                // rule as the re-grabbed head; a PLAIN missed head stays
                // visible (that fall IS stable's miss look).
                // Releasing WITHIN the tail window (ReleaseAccepted) and
                // overholding finish the hold without changing its look:
                // stable keeps the head pinned at the line and the body
                // shrinking until the tail reaches the line, where the
                // whole LN vanishes (stable behaviour: releasing ~100ms
                // early reads IDENTICAL to holding; the release itself is
                // invisible). Same clamp as holding, gated on "head was
                // hit + tail still above the line + no never-return latch"
                // -- past the line the vanish branch below takes over.
                let settle_pending = is_hold_head
                    && is_hidden
                    && !reheld_note
                    && !dropped_note
                    && notes
                        .tail_time(ri, k)
                        .map_or(false, |t| t > p.now_ms);
                let head_y_units = if holding || settle_pending {
                    head_free_units.min(self.layout.hit_position as f32)
                } else {
                    head_free_units
                };
                let head_y = head_y_units * scale;
                let head_cap = Cap {
                    x: col_x,
                    bottom: head_y,
                    width: col_w,
                    height_width,
                };
                if is_hold_head {
                    // Body spans head → tail (drawn even when the head is
                    // hidden, as long as the hold is being held).
                    if let Some(tail_t) = notes.tail_time(ri, k) {
                        // COMPLETED hold: the head was hit (hidden) and the
                        // tail has reached the line with no latching state
                        // (held/regrabbed/dropped) keeping the sprite up —
                        // stable makes the whole LN vanish the moment its
                        // tail finishes (holds read as "hit then GONE";
                        // without this they would keep scrolling out and
                        // every short hold would look like a miss). A
                        // released hold
                        // latches `dropped` and its remnant keeps falling;
                        // a missed head never entered `hidden` and falls
                        // visibly — both stay on the fall path.
                        if is_hidden && !holding && !reheld_note && !dropped_note && tail_t <= p.now_ms {
                            continue;
                        }
                        let mut tail_y_units = self.layout.hit_position as f32
                            - dist_row(tail_t) * units_per_norm;
                        // Overhold: while the key stays down past the tail
                        // time, stable eats the LN at the judgement line —
                        // body shrinks onto the line and the tail cap STOPS
                        // there, never falling to the stage bottom (lazer
                        // PR #9909 "As per stable"; ppy/osu#8754). Without
                        // the clamp the tail cap scrolls past the line and
                        // pokes out under the receptor on skins with
                        // visible tail art.
                        // Re-held/deep-dropped tails have no completion
                        // standing and keep free-falling (deliberate).
                        if holding {
                            tail_y_units = tail_y_units.min(self.layout.hit_position as f32);
                        }
                        let tail_y = tail_y_units * scale;
                        // Take the resident scratch out of self up front:
                        // the texture lookups below borrow self immutably
                        // and must not overlap the &mut scratch — it goes
                        // back after the last texture use.
                        let mut scratch = self.scratch.take();
                        // Match the seam to the current animation frame's
                        // height. Undecoded caps use a 1:1 source aspect.
                        // A missing tail with no head fallback draws no cap.
                        let head_tex = self
                            .texture_anim(&ElementKind::NoteHead { column: k }, p.now_ms)
                            .or_else(|| self.texture_anim(&ElementKind::Note { column: k }, p.now_ms));
                        let head_cap_h = head_tex.map_or(height_width, |t| cap_height_px(t, height_width));
                        let tail_tex = self
                            .texture_anim(&ElementKind::NoteTail { column: k }, p.now_ms)
                            .or_else(|| self.texture_anim(&ElementKind::NoteHead { column: k }, p.now_ms));
                        let tail_cap_h = tail_tex.map_or(0.0, |t| cap_height_px(t, height_width));
                        // Seam semantics (lazer DrawableHoldNote + interlude
                        // Playfield.fs): the body reaches half a cap INTO
                        // each cap's vertical midline (+1px against
                        // anti-alias gaps); the caps drawn later cover the
                        // overlap. Same expression held or falling (a held
                        // head_y stays pinned at the HitPosition). The
                        // reach-under only while the cap can actually COVER
                        // it: a fully transparent or sub-pixel cap texture
                        // (投皮 skins hide the tail behind a 1×1 / 128×1
                        // transparent image) would leave the overlap band
                        // exposed, showing the previous body tile's bottom
                        // slice as a stray line/rectangle above the tail
                        // anchor — there the body stops
                        // exactly at the anchor, as stable shows it.
                        let tail_covers = tail_tex.is_some_and(|t| t.covers_seam(tail_cap_h));
                        // A re-grabbed or released hold's head sprite is
                        // gone, so it can not cover the body's reach-under
                        // even if its texture would.
                        let head_covers = !reheld_note
                            && !dropped_note
                            && head_tex.map_or(head_cap_h.is_finite(), |t| t.covers_seam(head_cap_h));
                        let true_top = tail_y.min(head_y);
                        let span = HoldSpan::new(
                            head_y, tail_y, head_covers.then_some(head_cap_h), tail_covers.then_some(tail_cap_h),
                            (holding || settle_pending) && !body_gray,
                        );
                        let clip_top = span.body_top.max(0.0);
                        let clip_bottom = span.body_bottom.min(p.canvas_h as f32);
                        if clip_bottom > clip_top {
                            // Body frames play from the hold's head time and
                            // only while the hold is down (lazer
                            // LegacyBodyPiece: IsPlaying gated on IsHolding,
                            // GotoFrame(0) on release) — anything else
                            // freezes frame 0. settle_pending (accepted
                            // early release) reads identical to holding in
                            // stable, so its animation keeps playing.
                            let body_playing = holding || reheld_note || settle_pending;
                            let body_elapsed = if body_playing { p.now_ms - row.time } else { 0.0 };
                            match self.texture_anim(&ElementKind::NoteBody { column: k }, body_elapsed)
                            {
                                Some(t) => draw_hold_body(
                                    pm,
                                    t,
                                    col_x,
                                    col_w,
                                    clip_top,
                                    clip_bottom,
                                    true_top,
                                    head_y,
                                    self.layout.note_body_style,
                                    &mut scratch,
                                    body_gray,
                                ),
                                None => {
                                    let fb = if body_gray { gray_rgba([120, 60, 200, 255]) } else { [120, 60, 200, 255] };
                                    fill_block(pm, col_x, clip_top, col_w, clip_bottom - clip_top, fb)
                                }
                            }
                            // Tail cap on the tail time; stable draws the
                            // sprite whenever it's on screen (tiny-skia
                            // clips) — gating on the head's position would
                            // hide falling tails while the head is still
                            // below the canvas bottom. Flip = v2.5+ engine
                            // default, key-gated and version-gated.
                            if let Some(t) = tail_tex {
                                let tail_cap = Cap { bottom: tail_y, ..head_cap };
                                if span.tail_bottom < tail_y {
                                    draw_clipped_tail(pm, t, tail_cap, self.layout.note_tail_flipped, span.tail_bottom);
                                } else {
                                    draw_note_cap_maybe_gray(pm, t, tail_cap, self.layout.note_tail_flipped, body_gray);
                                }
                            }
                        }
                        self.scratch = scratch;
                    }
                    // Head cap: visible while the head is alive — pinned at
                    // the line while cleanly held, falling with the body
                    // before its time. Gone for good once the hold is
                    // released or re-grabbed (dropped_note / reheld_note;
                    // stable behaviour, see the dropped_note comment above).
                    if !reheld_note && !dropped_note {
                        let img = self
                            .texture_anim(&ElementKind::NoteHead { column: k }, p.now_ms)
                            .or_else(|| self.texture_anim(&ElementKind::Note { column: k }, p.now_ms));
                        let fallback = Texture {
                            pixmap: None,
                            fallback: [220, 90, 160, 255],
                            is2x: false,
                            opaque_ratio: 1.0,
                            paints_any: true,
                        };
                        draw_note_cap_maybe_gray(pm, img.unwrap_or(&fallback), head_cap, false, head_missed);
                    }
                } else {
                    let img = self.texture_anim(&ElementKind::Note { column: k }, p.now_ms);
                    let fallback = Texture {
                        pixmap: None,
                        fallback: [220, 90, 160, 255],
                        is2x: false,
                        opaque_ratio: 1.0,
                        paints_any: true,
                    };
                    draw_note_cap_maybe_gray(pm, img.unwrap_or(&fallback), head_cap, false, head_missed);
                }
            }
        }

        if let Some(mask) = p.masks.lanes(&geometry, &self.layout) {
            mask.blend(pm);
        }

        // --- receptors on top (default KeysUnderNotes: 0) ----------------
        if !self.layout.keys_under_notes {
            self.draw_receptors(pm, &col_x_px, widths, scale, p);
        }

        // The stage foreground covers notes and keys, below hit lighting.
        if let Some(tex) = self.texture_anim(&ElementKind::StageBottom, p.now_ms) {
            if let Some(src) = &tex.pixmap {
                let [x, y, w, h] = geometry.stage_bottom(src.width(), src.height(), tex.is2x, self.layout.upside_down);
                draw_texture_scaled(pm, tex, x, y, w, h);
            }
        }

        // --- hit/hold lighting (lightingN / lightingL) --------------------
        // Additive glows centred on the column × judgement-line point
        // (lazer LegacyHitExplosion / LegacyBodyPiece). Size = texture's
        // own 1x width through `ManiaLayout::light_draw_units` (pixel-
        // verified against stable: the base is the texture, NOT the
        // column). N: one-shot
        // 80ms-in / 120ms-out over a 200ms window on the column's last
        // real hit (judge::hit_elapsed clock). L: 80ms fade-in on the hold
        // start edge, looping while held (held ∪ reheld — lazer's IsHolding
        // survives a re-grab), 120ms fade-out on the release edge with the
        // frame clock frozen there; re-trigger restarts both clocks
        // (ClearTransforms + GotoFrame(0) parity). Same no-fallback rule
        // as the stage light. Mirror of the GPU list block.
        {
            let tile = [0, 0, pm.width() as usize, pm.height() as usize];
            let mut glow = |src: &Arc<Pixmap>, rect: [f32; 4], alpha: f32| {
                if let Some(lights) = deferred.as_mut() {
                    if light::bounds(tile, rect, alpha).is_some() {
                        lights.push(PendingLight { src: Arc::clone(src), rect, alpha });
                    }
                } else {
                    let [x, y, w, h] = rect;
                    blend_light(pm, src, x, y, w, h, LightBlend::Additive, alpha);
                }
            };
            let hit_y_px = self.layout.hit_position as f32 * scale;
            let mut holding = vec![false; self.keys];
            for &(_, k) in held.iter().chain(reheld.iter()) {
                if k < self.keys {
                    holding[k] = true;
                }
            }
            for (k, &x) in col_x_px.iter().enumerate() {
                let col_w = widths[k] as f32 * scale;
                let centre_x = x + col_w / 2.0;
                if let Some(&elapsed) = p.hit_elapsed_ms.get(k) {
                    if elapsed < 200.0 {
                        if let Some(tex) = self.texture_anim(&ElementKind::LightingN, elapsed) {
                            if tex.paints_any {
                                if let Some(src) = tex.pixmap.as_ref() {
                                    let alpha = ((elapsed / 80.0).min(1.0)
                                        * ((200.0 - elapsed) / 120.0).min(1.0))
                                    .clamp(0.0, 1.0);
                                    let tex_w_1x = src.width() as f32
                                        / if tex.is2x { 2.0 } else { 1.0 };
                                    let w = self.layout.light_draw_units(
                                        tex_w_1x,
                                        self.layout.lighting_n_width.get(k).copied().unwrap_or(0.0),
                                        k,
                                    ) * scale;
                                    let h = if src.width() > 0 {
                                        w * src.height() as f32 / src.width() as f32
                                    } else {
                                        w
                                    };
                                    glow(src, [centre_x - w / 2.0, hit_y_px - h / 2.0, w, h], alpha);
                                }
                            }
                        }
                    }
                }
                // L: held → fade in on the start edge; released → fade out
                // on the release edge (frame frozen at that instant).
                let since_start =
                    p.light_fx.since_hold_start_ms.get(k).copied().unwrap_or(f32::MAX);
                let since_rel =
                    p.light_fx.since_hold_release_ms.get(k).copied().unwrap_or(f32::MAX);
                let (alpha, frame_elapsed) = if holding[k] && since_start.is_finite() {
                    ((since_start / 80.0).min(1.0), since_start)
                } else if !holding[k] && since_rel < 120.0 && since_start.is_finite() {
                    (1.0 - since_rel / 120.0, (since_start - since_rel).max(0.0))
                } else {
                    continue;
                };
                if let Some(tex) = self.texture_anim(&ElementKind::LightingL, frame_elapsed) {
                    if tex.paints_any {
                        if let Some(src) = tex.pixmap.as_ref() {
                            let tex_w_1x =
                                src.width() as f32 / if tex.is2x { 2.0 } else { 1.0 };
                            let w = self.layout.light_draw_units(
                                tex_w_1x,
                                self.layout.lighting_l_width.get(k).copied().unwrap_or(0.0),
                                k,
                            ) * scale;
                            let h = if src.width() > 0 {
                                w * src.height() as f32 / src.width() as f32
                            } else {
                                w
                            };
                            glow(src, [centre_x - w / 2.0, hit_y_px - h / 2.0, w, h], alpha);
                        }
                    }
                }
            }
        }
        if let Some(mask) = p.masks.flashlight(p.canvas_w, p.canvas_h) {
            mask.blend(pm);
        }
    }

    /// Receptor walk (content stretched into a column-width square,
    /// texture BOTTOM at the playfield bottom 480u). Call order against the
    /// note walk is the skin's call: wiki `KeysUnderNotes` — "Should the
    /// keys be covered by notes when passing them?" (default 0).
    fn draw_receptors(&self, pm: &mut Pixmap, col_x_px: &[f32], widths: &[f32], scale: f32, p: &FrameParams) {
        for k in 0..self.keys {
            let col_w = widths[k] as f32 * scale;
            let col_x = col_x_px[k];
            let pressed = (p.pressed >> k) & 1 == 1;
            let kind = if pressed {
                ElementKind::KeyDown { column: k }
            } else {
                ElementKind::Key { column: k }
            };
            // Receptor frames loop on the chart clock (same rule as notes;
            // neither stable nor lazer restart the key animation on press).
            let img = self.texture_anim(&kind, p.now_ms);
            // Receptor placement (lazer LegacyKeyArea — the stable-faithful
            // MIT reference; its decoder cites stable's SkinMania.cs): the
            // texture rect's BOTTOM sits on the playfield bottom (480u, NOT
            // the hit position), the texture renders at NATIVE texel scale
            // vertically (1 texel(1x) = 1/1.6 playfield units — the ini
            // 480-baseline world ×1.6 = the 768-unit stage; scale/1.6
            // converts), width stretches to the column. NO content-span
            // stretching: skins pad receptor textures deliberately and the
            // padding hangs past the stage bottom, landing the visible ring
            // just above the judgement line (bottom padding 37u / 26.5u /
            // 40u on three measured skins → rings at ≈685/695/682px@720,
            // 1–5 units above the line). A column-square stretch floats
            // such receptors most of a column too high.
            let disp_h = match img.and_then(|t| t.pixmap.as_ref()) {
                Some(src) => {
                    let div = if img.unwrap().is2x { 2.0 } else { 1.0 };
                    src.height() as f32 / div * (scale / 1.6)
                }
                None => col_w, // fallback block: square
            };
            let bottom_screen = PLAYFIELD_H * scale;
            match img {
                Some(t) => {
                    draw_texture_scaled(
                        pm,
                        t,
                        col_x,
                        bottom_screen - disp_h,
                        col_w,
                        disp_h,
                    );
                }
                None => fill_block(
                    pm,
                    col_x,
                    bottom_screen - disp_h,
                    col_w,
                    disp_h,
                    if pressed { [80, 160, 255, 255] } else { [40, 40, 48, 255] },
                ),
            }
        }
    }
}

/// Convert premultiplied RGBA → straight alpha in place. KEPT FOR
/// REFERENCE, currently unused: preview frames are fully opaque (opaque
/// base fill + over-compositing keeps a=255), where premultiplied already
/// equals straight. Re-wire into [`StageRenderer::render_into`] only if
/// semi-transparent frames ever appear.
#[allow(dead_code)]
fn unpremultiply_into(pixels: &mut [u8]) {
    let mut it = pixels.chunks_exact_mut(16);
    for group in it.by_ref() {
        let ok = group.chunks_exact(4).all(|px| px[3] == 255 || px[3] == 0);
        if ok {
            continue;
        }
        for px in group.chunks_exact_mut(4) {
            fix_px(px);
        }
    }
    for px in it.into_remainder().chunks_exact_mut(4) {
        fix_px(px);
    }
}

#[allow(dead_code)]
fn fix_px(px: &mut [u8]) {
    let a = px[3] as u32;
    if a == 255 || a == 0 {
        return;
    }
    for c in &mut px[..3] {
        *c = (((*c as u32) * 255 + a / 2) / a) as u8;
    }
}

/// miss 灰化常数：lazer FadeColour(Colour4.DarkGray)（"matches
/// stable"，PR#37008）——DarkGray = (169,169,169)，premultiplied RGB 乘 k。
const MISS_GRAY: f32 = 169.0 / 255.0;

fn gray_rgba(c: [u8; 4]) -> [u8; 4] {
    [
        (c[0] as f32 * MISS_GRAY) as u8,
        (c[1] as f32 * MISS_GRAY) as u8,
        (c[2] as f32 * MISS_GRAY) as u8,
        c[3],
    ]
}

fn tint_gray_texture(t: &mut Texture) {
    if let Some(pm) = t.pixmap.as_mut() {
        // Only the missed note is tinted, never the cached image or other slots.
        for px in Arc::make_mut(pm).data_mut().chunks_exact_mut(4) {
            px[0] = (px[0] as f32 * MISS_GRAY) as u8;
            px[1] = (px[1] as f32 * MISS_GRAY) as u8;
            px[2] = (px[2] as f32 * MISS_GRAY) as u8;
        }
    }
    t.fallback = gray_rgba(t.fallback);
}

/// A tap or hold cap meets the judgement line at its bottom edge.
/// Its width follows the column. Its height is the shared reference
/// width times the texture's height-to-width ratio.
#[derive(Clone, Copy)]
struct Cap {
    x: f32,
    bottom: f32,
    width: f32,
    height_width: f32,
}

/// Cull before a miss can clone and tint the entire image. Leave a pixel
/// of margin at the raster edges and keep the fallback block's clamping.
fn skip_cap(pm: &Pixmap, tex: &Texture, cap: Cap, flipped: bool) -> bool {
    let Cap { x, bottom, width, height_width } = cap;
    let height = cap_height_px(tex, height_width);
    if !height.is_finite() {
        return true;
    }
    let Some(src) = tex.pixmap.as_ref() else {
        return false;
    };
    if !tex.paints_anything() || x > pm.width() as f32 + 1.0 {
        return true;
    }
    let (sw, sh) = (src.width() as f32, src.height() as f32);
    if x < 0.0 && x + width / sw * sw < -1.0 {
        return true;
    }
    if (0.0..=pm.height() as f32).contains(&bottom) {
        return false;
    }
    // Match both transforms' operation order even for very tall sprites.
    let span = height / sh * sh;
    let (top, end) = if flipped {
        (bottom - span, bottom)
    } else {
        let top = bottom - height_width * (sh / sw);
        (top, top + span)
    };
    end < -1.0 || top > pm.height() as f32 + 1.0
}

// Limit the destination rows, not the source transform. Only clean, pinned
// tails reach this path, so no grey copy or temporary bitmap is required.
fn draw_clipped_tail(pm: &mut Pixmap, tex: &Texture, cap: Cap, flipped: bool, limit: f32) {
    let h = cap_height_px(tex, cap.height_width);
    if !tex.paints_anything() || !h.is_finite() || limit <= cap.bottom - h || cap.width <= 0.0 {
        return;
    }
    let Some(src) = tex.pixmap.as_deref() else {
        fill_block(pm, cap.x, cap.bottom - h, cap.width, limit - (cap.bottom - h), tex.fallback);
        return;
    };
    let width = pm.width();
    let rows = (limit.round() as u32).min(pm.height());
    let n = rows as usize * width as usize * 4;
    let Some(mut region) = tiny_skia::PixmapMut::from_bytes(&mut pm.data_mut()[..n], width, rows) else {
        return;
    };
    let (y, height) = if flipped {
        (cap.bottom, -h)
    } else {
        let aspect = src.height() as f32 / src.width() as f32;
        (cap.bottom - cap.height_width * aspect, h)
    };
    draw_scaled_pixels(&mut region, src, cap.x, y, cap.width, height);
}

fn draw_note_cap_maybe_gray(pm: &mut Pixmap, tex: &Texture, cap: Cap, flipped: bool, gray: bool) {
    if skip_cap(pm, tex, cap, flipped) {
        return;
    }
    let draw = if flipped { draw_note_cap_vflip } else { draw_note_cap };
    if gray {
        let mut tinted = tex.clone();
        tint_gray_texture(&mut tinted);
        draw(pm, &tinted, cap);
    } else {
        draw(pm, tex, cap);
    }
}

fn draw_note_cap(pm: &mut Pixmap, tex: &Texture, cap: Cap) {
    let aspect = match &tex.pixmap {
        Some(src) => src.height() as f32 / src.width() as f32,
        None => 1.0,
    };
    // Keep the original rounding order for the anchor and the scale separately.
    let top = cap.bottom - cap.height_width * aspect;
    let h = cap_height_px(tex, cap.height_width);
    draw_texture_scaled(pm, tex, cap.x, top, cap.width, h);
}

/// Undecoded caps use a 1:1 source aspect.
fn cap_height_px(tex: &Texture, height_width: f32) -> f32 {
    match &tex.pixmap {
        Some(src) => height_width * src.height() as f32 / src.width() as f32,
        None => height_width,
    }
}

impl Texture {
    /// Whether a cap drawn from this texture can cover the body's seam
    /// overlap: decoded content with NEGLIGIBLE-coverage-proof opacity AND
    /// a real (≥2px) drawn height. 投皮 skins hide the tail behind a fully
    /// transparent 1×1 / 128×1 image (or a big canvas with a single stray
    /// texel — an "any opaque pixel" test is fooled by exactly that), so
    /// the judgement is a COVERAGE RATIO: ≥ 0.25 counts as covering,
    /// calibrated on the available real skins (a measured skin ≈ 0.8,
    /// troll tails ≈ 0). Sparse-outline caps below it would lose the
    /// ±1px reach-under — a 1px seam risk traded against a 50px troll
    /// band; recalibrate if such a skin shows up (docs/dev/pitfalls §4/§5).
    fn covers_seam(&self, height: f32) -> bool {
        height.is_finite() && (self.pixmap.is_none() || (self.opaque_ratio >= 0.25 && height >= 2.0))
    }

    /// Whether painting this texture can change any pixel: an undecoded
    /// texture paints its opaque fallback block, but a decoded fully
    /// transparent one (投皮 tails) is a no-op — the whole draw call can be
    /// skipped. Computed once at load to avoid a scan on every draw.
    fn paints_anything(&self) -> bool {
        self.paints_any
    }
}

/// Draw a LN tail cap flipped VERTICALLY — stable v2.5+ flips the tail
/// sprite top-to-bottom by default (osu! wiki: the element is "flipped",
/// never "rotated"; `NoteFlipWhenUpsideDownT=0` disables it). Same footprint
/// as [`draw_note_cap`] ([bottom_y − h, bottom_y]), X preserved: one skin's
/// asymmetric tail art (left margin 10 / right 12 texel) pixel-verified
/// flush against the body rails only under a pure Y mirror — a 180°
/// rotation shifts it ≈1.7px and breaks the seam (docs/dev/pitfalls §5). The
/// flip happens at draw time: the Texture may be shared with NoteHead
/// through the fallback chain and must never be mutated.
fn draw_note_cap_vflip(pm: &mut Pixmap, tex: &Texture, cap: Cap) {
    let Cap { x, bottom: bottom_y, width: w, height_width } = cap;
    let h = cap_height_px(tex, height_width);
    let Some(src) = tex.pixmap.as_deref() else {
        fill_block(pm, x, bottom_y - h, w, h, tex.fallback);
        return;
    };
    if !tex.paints_anything() {
        return;
    }
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let paint = PixmapPaint::default();
    // Translate to the footprint's bottom-left corner, positive X scale +
    // NEGATIVE Y scale: source top row lands at bottom_y, left stays left.
    pm.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_translate(x, bottom_y).pre_scale(
            w / src.width() as f32,
            -h / src.height() as f32,
        ),
        None,
    );
}

/// Long-note body between the on-screen span `clip_top`..`clip_bottom`,
/// following stable's `NoteBodyStyle` skin.ini setting (skin version ≥ 2.5;
/// semantics per lazer issue #35502):
/// 0 = stretch the whole texture over the body, 1 (default) = tile from
/// NoteT to NoteH, 2 = tile from NoteH to NoteT. Tiles keep the texture's
/// own aspect: one tile is `w` wide and `w·img_h/img_w` tall.
///
/// Troll skins ("投皮") exploit mode 1: the body texture is huge (e.g.
/// 128×40000) with the tail visual painted at its very top, so one tile
/// towers over the whole playfield and only the top slice is ever visible —
/// the visual tail is shorter than the real hold (docs/dev/pitfalls §4).
///
/// Tile PHASE anchors to the UNCLIPPED ends (stable draws the body as one
/// rigid sprite, origin TopCentre = tail side): mode 1 lays tile 0's top at
/// `phase_tail` = min(tail_y, head_y), mode 2 pins the LAST tile's bottom
/// at `phase_head` = head_y. Viewport clipping must never re-anchor the
/// phase: while a long LN's tail is still above the screen top the pattern
/// keeps scrolling from the off-screen tail position (the "卷纸" scroll) —
/// clamping to the clip edge would re-root the pattern there and the
/// visual tail would jump once the tail enters the screen. With the head
/// held at the hit line, mode 1 keeps flowing down and is clipped at the
/// body end while mode 2 freezes at the line.
#[allow(clippy::too_many_arguments)]
fn draw_hold_body(
    pm: &mut Pixmap,
    t: &Texture,
    x: f32,
    w: f32,
    clip_top: f32,
    clip_bottom: f32,
    phase_tail: f32,
    phase_head: f32,
    style: i32,
    scratch: &mut Option<Pixmap>,
    gray: bool,
) {
    if clip_bottom <= clip_top || w <= 0.0 {
        return;
    }
    // A fully transparent body texture (投皮 hiding tails) paints nothing —
    // skip the scratch and tiling entirely.
    if t.opaque_ratio <= 0.0 {
        return;
    }
    let Some(src) = t.pixmap.as_ref() else {
        fill_block(pm, x, clip_top, w, clip_bottom - clip_top, t.fallback);
        return;
    };
    let tile_h = w * src.height() as f32 / src.width() as f32;
    if tile_h <= 0.0 {
        return;
    }
    // Tiles are rastered into a body-sized scratch pixmap so a tile taller
    // than the body clips at `bottom` (stable clips the body sprite to the
    // hold's extent) instead of spilling past the head cap / receptors.
    let scratch_h = clip_bottom - clip_top;
    let want_w = (w.ceil() as u32).max(1);
    let want_h = (scratch_h.ceil() as u32).max(1);
    // Reuse the resident scratch across holds and frames (grow-only);
    // clear before use instead of trusting the tile loops' coverage.
    if scratch
        .as_ref()
        .map_or(true, |s| s.width() < want_w || s.height() < want_h)
    {
        *scratch = Pixmap::new(want_w, want_h);
    }
    let Some(sub) = scratch.as_mut() else {
        return;
    };
    // Restrict rasterisation as well as clearing to the rows we blit.
    // A tall tile can otherwise paint a previous hold's entire scratch.
    let stride = sub.width();
    let n = want_h as usize * stride as usize * 4;
    let Some(mut region) = tiny_skia::PixmapMut::from_bytes(&mut sub.data_mut()[..n], stride, want_h)
    else {
        return;
    };
    region.data_mut().fill(0);
    let mut tile = |y, h| draw_scaled_pixels(&mut region, src, 0.0, y, w, h);
    match style {
        0 => tile(0.0, scratch_h),
        1 => {
            // Tile 0's top at the (unclipped) tail end; step back up first
            // so the cap-overlap sliver above the anchor stays tiled.
            let mut y = phase_tail - clip_top;
            while y > 0.0 {
                y -= tile_h;
            }
            // Keep the exact sequence of floating-point additions for
            // phase, but avoid rasterising tiles fully above the scratch.
            let span = tile_h / src.height() as f32 * src.height() as f32;
            while y + span < -1.0 {
                y += tile_h;
            }
            while y < scratch_h {
                tile(y, tile_h);
                y += tile_h;
            }
        }
        _ => {
            // Last tile's bottom edge at the (unclipped) head end; tiles
            // past the scratch edge are clipped, keeping the anchor intact.
            let mut lower = phase_head - clip_top;
            while lower - tile_h > want_h as f32 + 1.0 {
                lower -= tile_h;
            }
            while lower > 0.0 {
                tile(lower - tile_h, tile_h);
                lower -= tile_h;
            }
        }
    }
    if gray {
        // miss 灰化：body 全体 DarkGray 乘（premultiplied RGB×k，α 不动）。
        for px in region.data_mut().chunks_exact_mut(4) {
            px[0] = (px[0] as f32 * MISS_GRAY) as u8;
            px[1] = (px[1] as f32 * MISS_GRAY) as u8;
            px[2] = (px[2] as f32 * MISS_GRAY) as u8;
        }
    }
    blit_hold_body(pm, region.as_ref(), x, clip_top);
}

/// Nearest-neighbour translation of the already scaled, premultiplied body.
fn blit_hold_body(pm: &mut Pixmap, src: tiny_skia::PixmapRef<'_>, x: f32, y: f32) {
    // Stay within 4K coordinates and leave 1/32 px around half-pixel
    // boundaries for raster edge rounding. Delegate clipping as well.
    let inside = |pos: f32, length: u32, limit: u32| {
        pos >= 0.0 && pos + length as f32 <= limit.min(4096) as f32
            && (pos.round() - pos).abs() <= 0.5 - 1.0 / 32.0
    };
    if !inside(x, src.width(), pm.width()) || !inside(y, src.height(), pm.height()) {
        pm.draw_pixmap(0, 0, src, &PixmapPaint::default(), Transform::from_translate(x, y), None);
        return;
    }
    let (x, y) = (x.round() as usize, y.round() as usize);
    let stride = pm.width() as usize;
    let w = src.width() as usize;
    let (dest, _) = pm.data_mut().as_chunks_mut::<4>();
    let (source, _) = src.data().as_chunks::<4>();
    for (row, pixels) in dest[y * stride..].chunks_exact_mut(stride).zip(source.chunks_exact(w)) {
        for (d, s) in row[x..x + w].iter_mut().zip(pixels) {
            // SourceOver: scale two destination channels per word by
            // (255 - alpha) / 255, rounded to nearest in each 16-bit lane.
            let inverse = 255 - u32::from(s[3]);
            let pair = |value: u32| {
                const MASK: u32 = 0x00ff_00ff;
                let n = (value & MASK) * inverse + 0x0080_0080;
                ((n + ((n >> 8) & MASK)) >> 8) & MASK
            };
            let old = u32::from_le_bytes(*d);
            // Premultiplied channels never carry into the next byte.
            *d = (u32::from_le_bytes(*s) + (pair(old) | (pair(old >> 8) << 8))).to_le_bytes();
        }
    }
}

fn draw_texture_scaled(
    pm: &mut Pixmap,
    t: &Texture,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) {
    let Some(src) = t.pixmap.as_deref() else {
        fill_block(pm, x, y, w, h, t.fallback);
        return;
    };
    if !t.paints_anything() {
        return;
    }
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    draw_scaled_pixels(&mut pm.as_mut(), src, x, y, w, h);
}

fn draw_scaled_pixels(pm: &mut tiny_skia::PixmapMut<'_>, src: &Pixmap, x: f32, y: f32, w: f32, h: f32) {
    let sx = w / src.width() as f32;
    let sy = h / src.height() as f32;
    let paint = PixmapPaint::default();
    pm.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_translate(x, y).pre_scale(sx, sy),
        None,
    );
}

fn fill_block(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, rgba: [u8; 4]) {
    let x = x.max(0.0);
    let y = y.max(0.0);
    let w = w.min(pm.width() as f32 - x);
    let h = h.min(pm.height() as f32 - y);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let rect = tiny_skia::Rect::from_xywh(x, y, w, h).unwrap();
    let paint = Paint {
        shader: tiny_skia::Shader::SolidColor(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3])),
        ..Paint::default()
    };
    pm.fill_rect(rect, &paint, Transform::identity(), None);
}

/// Flat fallback colour per element kind. `pub(crate)`: the GPU
/// pipeline's texture metadata uses the same mapping. **逐变体显式臂**（无
/// `_ =>` 通配——新增 ElementKind 时此处在编译期报漏）。
pub(crate) fn fallback_color(kind: &ElementKind) -> [u8; 4] {
    match kind {
        ElementKind::Note { .. } => [220, 90, 160, 255],
        ElementKind::NoteHead { .. } => [220, 90, 160, 255],
        ElementKind::NoteBody { .. } => [120, 60, 200, 255],
        ElementKind::NoteTail { .. } => [90, 200, 220, 255],
        ElementKind::Key { .. } => [40, 40, 48, 255],
        ElementKind::KeyDown { .. } => [80, 160, 255, 255],
        ElementKind::StageHint => [255, 255, 255, 120],
        ElementKind::StageLeft
        | ElementKind::StageRight
        | ElementKind::StageBottom
        | ElementKind::WarningArrow
        | ElementKind::StageLight
        | ElementKind::LightingN
        | ElementKind::LightingL
        | ElementKind::Hit0
        | ElementKind::Hit50
        | ElementKind::Hit100
        | ElementKind::Hit200
        | ElementKind::Hit300
        | ElementKind::Hit300g
        | ElementKind::ScoreDigit { .. }
        | ElementKind::ScoreComma
        | ElementKind::ScoreDot
        | ElementKind::ScorePercent
        | ElementKind::ScoreX
        | ElementKind::ComboDigit { .. }
        | ElementKind::ScorebarBg
        | ElementKind::ScorebarColour
        | ElementKind::RankingPanel
        | ElementKind::RankingTitle
        | ElementKind::RankingGraph
        | ElementKind::RankingHit { .. }
        | ElementKind::RankingMaxCombo
        | ElementKind::RankingAccuracy
        | ElementKind::RankingPerfect
        | ElementKind::RankingBackgroundOverlay
        | ElementKind::RankingGrade { .. }
        | ElementKind::RankingRetry
        | ElementKind::RankingReplay
        | ElementKind::SongselectTop
        | ElementKind::SongselectBottom
        | ElementKind::MenuButtonBackground
        | ElementKind::SelectionNorecords
        | ElementKind::SelectionMode
        | ElementKind::SelectionMods
        | ElementKind::SelectionRandom
        | ElementKind::SelectionOptions
        | ElementKind::Star
        | ElementKind::ModeManiaSmall
        | ElementKind::ModeMania
        | ElementKind::Countdown(_)
        | ElementKind::PlaySkip
        | ElementKind::ScoreEntryGlyph(_)
        | ElementKind::ScoreboardExplosion(_)
        | ElementKind::EditorRateArrow
        | ElementKind::ModIcon(_)
        | ElementKind::SelectionTab
        | ElementKind::Cursor
        | ElementKind::SelectExtra(_)
        | ElementKind::MenuBack
        | ElementKind::RankingGradeSmall { .. } => [30, 30, 34, 255],
    }
}

impl NoteData {
    /// Tail time for the hold whose head sits at row `ri`, column `k`.
    /// Tail time via the precomputed head→tail index (O(1); a linear scan
    /// would make dense-LN charts O(rows²) per rendered frame).
    pub fn tail_time(&self, ri: usize, k: usize) -> Option<f32> {
        let tail_ri = *self.tail_row.get(ri)?.get(k)?;
        if tail_ri < 0 {
            return None;
        }
        Some(self.rows[tail_ri as usize].time)
    }

    /// Index of the first row whose notes can still be on screen at
    /// `now_ms` (rows are time-sorted → binary search). Everything earlier
    /// has already fallen past the canvas bottom.
    pub fn first_visible_row(&self, now_ms: f32, speed: f32, hit_position: f32) -> usize {
        // TIME-domain window (SV/reverse-safe): the fastest segment reaches
        // a given distance in the least time, so scaling the lookback by
        // the model's peak velocity is conservative for every segment.
        // Reverse-scroll segments (negative velocity — some charts' intro
        // rewind, negative-BPM red lines) have no forward-time bound at all
        // and are included from their start. A uniform chart (peak 1)
        // reduces to the plain linear bound.
        let peak = self.scroll.peak_velocity() as f32 * speed; // units/ms
        let lookback_ms = if peak > 0.0 {
            hit_position / peak + self.max_hold_ms + 500.0
        } else {
            f32::INFINITY
        };
        let mut bound = now_ms - lookback_ms;
        if let Some(t) = self.scroll.reverse_start_time() {
            bound = bound.min(t as f32);
        }
        self.rows.partition_point(|row| row.time < bound)
    }

    /// Index past the last row the renderer visits — the mirror of
    /// [`Self::first_visible_row`]: rows past the horizon can no longer be
    /// on screen. TIME-domain bound: the SLOWEST forward segment is the
    /// last to reach the horizon distance, so scaling by the smallest
    /// positive velocity is conservative; zero-speed stops never leave the
    /// screen and are included to the end. Restricting the per-frame
    /// state-set collection to first_visible..here is semantics-preserving
    /// (the renderer never queries state sets outside this range) and turns
    /// it from O(all rows) into O(visible rows).
    pub fn visible_end_row(&self, now_ms: f32, speed: f32, horizon_units: f32) -> usize {
        let vmin = self.scroll.min_positive_velocity() as f32 * speed; // units/ms
        let bound = if vmin > 0.0 && vmin.is_finite() {
            now_ms + horizon_units / vmin
        } else {
            f32::INFINITY
        };
        self.rows.partition_point(|row| row.time <= bound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn judgement_line_overlays_the_hint_only_inside_the_stage() {
        let params = FrameParams {
            now_ms: 0.0, scroll_px_per_ms: 1.0, canvas_w: 1024, canvas_h: 768,
            stage_centered: false, stage_pan_x: 0.0, pressed: 0, hit_elapsed_ms: vec![],
            masks: Default::default(),
            light_fx: Default::default(), hub: None, bg_brightness: 0.0,
        };
        let draw = |settings: &str| {
            let ini = format!("[Mania]\nKeys: 4\nColumnStart: 20\nColumnWidth: 30\nHitPosition: 400\n{settings}");
            let probe = |name: &str| (name == "skin.ini").then(|| ini.as_bytes().to_vec());
            let mut renderer = StageRenderer::with_probe(&crate::skin::load_with(&probe, 4), &probe);
            let mut hint = Pixmap::new(2, 20).unwrap();
            hint.fill(Color::from_rgba8(0, 0, 255, 255));
            let kind = ElementKind::StageHint;
            renderer.textures.insert(kind.clone(), build_texture(&kind, "hint.png", Some(Arc::new(hint))));
            renderer.build_static_layer(&params, (1024, 768), 0.0)
        };
        let off = draw("JudgementLine: 0");
        let red = draw("JudgementLine: 1\nColourJudgementLine: 255,0,0");
        let white = draw("JudgementLine: 1");
        assert_eq!(off.pixel(100, 640).unwrap().blue(), 255);
        assert!(red.pixel(100, 640).unwrap().red() >= 229);
        assert_eq!(red.pixel(100, 640).unwrap().green(), 0);
        assert!(white.pixel(100, 640).unwrap().green() >= 229);
        for (x, y) in [(31, 640), (224, 640), (100, 639), (100, 641)] {
            assert_eq!(red.pixel(x, y), off.pixel(x, y));
        }
    }

    #[test]
    fn decode_premultiplies_with_truncation_at_every_alpha() {
        let src = image::RgbaImage::from_fn(256, 1, |x, _| image::Rgba([255, 127, 1, x as u8]));
        let mut png = std::io::Cursor::new(Vec::new());
        src.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let pm = decode_pixmap_uncached(png.get_ref()).unwrap();
        assert_eq!((pm.width(), pm.height()), (256, 1));
        for (a, pixel) in pm.data().chunks_exact(4).enumerate() {
            assert_eq!(pixel, [a as u8, (127 * a / 255) as u8, (a / 255) as u8, a as u8]);
        }
        assert!(decode_pixmap_uncached(&[]).is_none());
    }

    #[test]
    fn white_stage_light_is_neutral_only_for_multiplication() {
        let mut light = Pixmap::new(256, 1).unwrap();
        for (a, texel) in light.data_mut().chunks_exact_mut(4).enumerate() {
            texel.fill(a as u8); // Premultiplied white at every opacity.
        }
        let mut dst = Pixmap::new(257, 1).unwrap();
        for (i, pixel) in dst.data_mut().chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(&[i as u8, !(i as u8), 119, 255]);
        }
        let original = dst.clone();
        for alpha in [0.13, 0.5, 1.0] {
            blend_light(&mut dst, &light, -0.25, 0.0, 257.5, 1.0, LightBlend::Multiplicative, alpha);
            assert_eq!(dst.data(), original.data());
        }

        let mut pixels = Arc::new(light);
        let paints = |kind, pixels: &Arc<Pixmap>| {
            build_texture(&kind, "light.png", Some(Arc::clone(pixels))).paints_any
        };
        assert!(!paints(ElementKind::StageLight, &pixels));
        assert!(paints(ElementKind::LightingN, &pixels));
        assert!(paints(ElementKind::LightingL, &pixels));
        Arc::make_mut(&mut pixels).data_mut()[255 * 4] = 254;
        assert!(paints(ElementKind::StageLight, &pixels));
    }

    #[test]
    fn light_blending_matches_scalar_bilinear_sampling() {
        let mut src = Pixmap::new(3, 2).unwrap();
        src.data_mut().copy_from_slice(&[
            0, 0, 0, 0,  127, 16, 40, 128,  255, 0, 213, 255,
            6, 5, 1, 6,  24, 31, 60, 64,  100, 180, 65, 216,
        ]);
        let base = [230, 117, 19, 255];
        for mode in [LightBlend::Additive, LightBlend::Multiplicative] {
            for (x, y, w, h, alpha) in [
                (-3.75, 0.25, 527.5, 5.2, 0.73),
                (1.25, -1.5, 513.75, 10.25, 1.0),
                (-8.0, 1.0, 3.0, 4.0, 1.0),
                (530.0, -1.0, 5.0, 3.0, 1.0),
            ] {
                let mut dst = Pixmap::new(521, 7).unwrap();
                dst.data_mut().chunks_exact_mut(4).for_each(|p| p.copy_from_slice(&base));
                blend_light(&mut dst, &src, x, y, w, h, mode, alpha);
                for (i, pixel) in dst.data().chunks_exact(4).enumerate() {
                    let (px, py) = ((i % 521) as f32, (i / 521) as f32);
                    let mut expected = base;
                    if px + 1.0 > x && px < x + w && py + 1.0 > y && py < y + h {
                        // Evaluate each channel directly at the destination pixel centre.
                        let u = ((px + 0.5 - x) / w * 3.0 - 0.5).clamp(0.0, 2.0);
                        let v = ((py + 0.5 - y) / h * 2.0 - 0.5).clamp(0.0, 1.0);
                        let sample = |c: usize| {
                            let row = |j: usize| {
                                let at = |k: usize| src.data()[(j * 3 + k) * 4 + c] as f32;
                                at(u.floor() as usize) * (1.0 - u.fract()) + at(u.ceil() as usize) * u.fract()
                            };
                            (row(0) * (1.0 - v) + row(1) * v) * alpha
                        };
                        for c in 0..3 {
                            let d = base[c] as f32;
                            let value = match mode {
                                LightBlend::Additive => d + sample(c),
                                LightBlend::Multiplicative => d * (sample(c) + (255.0 - sample(3))) / 255.0,
                            };
                            expected[c] = value.round().min(255.0) as u8;
                        }
                    }
                    assert_eq!(pixel, expected, "{mode:?} at ({px}, {py}), origin ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn cpu_light_tiles_match_overlapping_clipped_lights() {
        let src = [
            0, 0, 0, 0,  127, 16, 40, 128,  255, 0, 213, 255,
            6, 5, 1, 6,  24, 31, 60, 64,  100, 180, 65, 216,
        ];
        let draw = |tile: [usize; 4]| {
            let mut pixels = [21, 92, 141, 255].repeat(tile[2] * tile[3]);
            for (rect, alpha) in [
                ([-10.25, -7.125, 301.5, 16.0], 0.73),
                ([126.5, 4.75, 237.75, 11.25], 0.5),
                ([309.0, 9.5, 4.0, 2.25], 1.0),
            ] {
                light::blend(&mut pixels, tile, &src, [3, 2], 0, rect, LightBlend::Additive, alpha);
            }
            pixels
        };
        let full = draw([0, 0, 321, 13]);
        for [left, top, width, height] in [[17, 2, 267, 6], [101, 8, 220, 5], [0, 0, 1, 1]] {
            let tile = draw([left, top, width, height]);
            for (y, row) in tile.chunks_exact(width * 4).enumerate() {
                let offset = ((top + y) * 321 + left) * 4;
                assert_eq!(row, &full[offset..offset + row.len()]);
            }
        }
    }

    #[test]
    fn cpu_light_source_bands_include_bilinear_neighbours() {
        let src: Vec<u8> = (0..37 * 5).flat_map(|i| [i, 255 - i, i / 2, 255]).collect();
        let mode = LightBlend::Additive;
        for rect in [
            [1.25, -3.75, 9.5, 54.25],
            [-1.75, 2.125, 14.0, 5.75],
            [1.5, 33.5, 10.0, 37.0],
        ] {
            let mut full = vec![0; 13 * 77 * 4];
            light::blend(&mut full, [0, 0, 13, 77], &src, [5, 37], 0, rect, mode, 0.73);
            for height in [1, 7, 11] {
                for top in (0..77).step_by(height) {
                    let tile = [0, top, 13, height];
                    let mut pixels = vec![0; 13 * height * 4];
                    if let Some([first, end]) = light::source_rows(tile, rect, 0.73, 37) {
                        assert!(first < end && end <= 37);
                        let bytes = &src[first * 20..end * 20];
                        light::blend(&mut pixels, tile, bytes, [5, 37], first, rect, mode, 0.73);
                    }
                    assert_eq!(pixels, &full[top * 52..(top + height) * 52]);
                }
            }
        }
    }

    #[test]
    fn single_texel_light_rounds_half_up_and_saturates() {
        let mut src = Pixmap::new(1, 1).unwrap();
        src.data_mut().copy_from_slice(&[1, 3, 7, 7]);
        for (alpha, red) in [(0.0, 0), (f32::from_bits(0.5f32.to_bits() - 1), 0), (0.5, 1)] {
            let mut dst = Pixmap::new(1, 1).unwrap();
            dst.data_mut().copy_from_slice(&[0, 42, 254, 255]);
            blend_light(&mut dst, &src, -0.5, -0.5, 1.5, 1.5, LightBlend::Additive, alpha);
            let expected = if alpha == 0.0 { [0, 42, 254, 255] } else { [red, 44, 255, 255] };
            assert_eq!(dst.data(), expected);
        }
    }

    #[test]
    fn shared_height_keeps_column_widths_and_aligns_hold_seams() {
        let ini = b"[General]\nVersion: 2.5\n[Mania]\nKeys: 4\nColumnStart: 20\n\
            ColumnWidth: 8,32,16,28\nColumnSpacing: 0\nColumnLineWidth: 0\n\
            HitPosition: 400\nWidthForNoteHeightScale: 24\nColourBarline: 0,0,0,0\n";
        let probe = |name: &str| (name == "skin.ini").then(|| ini.to_vec());
        let mut renderer = StageRenderer::with_probe(&crate::skin::load_with(&probe, 4), &probe);
        let mut tap = Pixmap::new(2, 1).unwrap();
        tap.fill(Color::WHITE);
        let mut head = Pixmap::new(2, 2).unwrap();
        head.data_mut()[..8].fill(255); // The transparent half exposes the body seam.
        for (kind, sprite) in [
            (ElementKind::Note { column: 0 }, Some(tap)),
            (ElementKind::NoteHead { column: 1 }, Some(head)),
            (ElementKind::Note { column: 3 }, None),
        ] {
            let tex = build_texture(&kind, "note.png", sprite.map(Arc::new));
            renderer.textures.insert(kind, tex);
        }
        let chart = crate::osu::Beatmap::parse(
            "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize: 4\n[HitObjects]\n\
             64,192,1000,1,0,0:0:0:0:\n192,192,1000,128,0,1160:0:0:0:0:\n\
             320,192,1000,1,0,0:0:0:0:\n448,192,1000,1,0,0:0:0:0:\n",
        )
        .unwrap();
        let notes = crate::judge::note_data(&chart).unwrap();
        let params = FrameParams {
            now_ms: 900.0,
            scroll_px_per_ms: 1.0,
            canvas_w: 640,
            canvas_h: 480,
            stage_centered: false,
            stage_pan_x: 0.0,
            pressed: 0,
            hit_elapsed_ms: vec![],
            masks: Default::default(),
            light_fx: Default::default(),
            hub: None,
            bg_brightness: 0.0,
        };
        let empty = HashSet::new();
        let pm = renderer.render(&notes, &empty, &empty, &empty, &empty, &empty, &params);
        let pixel = |x: usize, y: usize| &pm.data()[(y * 640 + x) * 4..][..4];
        let white = [255; 4];
        let body = [120, 60, 200, 255];
        let block = [220, 90, 160, 255];
        assert_ne!(pixel(20, 287), white);
        assert_eq!(pixel(20, 288), white);
        assert_eq!(pixel(27, 299), white);
        assert_ne!(pixel(28, 299), white);
        for x in [60, 75, 76, 103] {
            assert_ne!(pixel(x, 275), block);
            assert_eq!(pixel(x, 276), block);
            assert_eq!(pixel(x, 299), block);
        }
        // Flipped tail anchored at 140, head at 300. Body extends 1px past each centre.
        assert_ne!(pixel(40, 126), body);
        assert_eq!(pixel(40, 127), body);
        assert_eq!(pixel(40, 128), white);
        assert_eq!(pixel(40, 139), white);
        assert_eq!(pixel(40, 140), body);
        assert_eq!(pixel(40, 276), white);
        assert_eq!(pixel(40, 287), white);
        assert_eq!(pixel(40, 288), body);
        assert_ne!(pixel(40, 289), body);
    }

    #[test]
    fn culled_caps_match_unconditional_drawing_at_canvas_edges() {
        let kind = ElementKind::NoteTail { column: 0 };
        let mut tall = Pixmap::new(2, 4096).unwrap();
        tall.fill(Color::from_rgba8(188, 90, 63, 200));
        let tall = build_texture(&kind, "tail.png", Some(Arc::new(tall)));
        let clear = build_texture(&kind, "blank.png", Some(Arc::new(Pixmap::new(1, 1).unwrap())));
        let fallback = build_texture(&kind, "missing.png", None);
        let canvas = Pixmap::new(12, 16).unwrap();
        let cap = Cap { x: 1.0, bottom: 10.0, width: 4.0, height_width: 4.0 };
        assert!(skip_cap(&canvas, &tall, Cap { bottom: -3.0, ..cap }, false));
        assert!(skip_cap(&canvas, &clear, cap, true));
        let huge = Cap { height_width: f32::MAX, ..cap };
        assert!(skip_cap(&canvas, &tall, huge, false));
        assert!(!tall.covers_seam(cap_height_px(&tall, huge.height_width)));
        for tex in [&tall, &clear, &fallback] {
            let mut gray = tex.clone();
            tint_gray_texture(&mut gray);
            for (x, bottom, height_width) in [
                (2.5, -3.0, 4.0), (2.5, 0.75, 4.0), (-3.25, 12.0, 2.0), (-6.5, 12.0, 8.0),
                (11.25, 18.0, 4.0), (14.0, 18.0, 4.0), (2.5, 8207.25, 4.0), (2.5, 8211.0, 4.0),
                (2.5, 4111.25, 2.0), (2.5, 4115.0, 2.0), (2.5, 16399.25, 8.0), (2.5, 16403.0, 8.0),
            ] {
                let cap = Cap { x, bottom, width: 4.0, height_width };
                for flipped in [false, true] {
                    let mut got = canvas.clone();
                    let mut expected = canvas.clone();
                    draw_note_cap_maybe_gray(&mut got, tex, cap, flipped, true);
                    if flipped {
                        draw_note_cap_vflip(&mut expected, &gray, cap);
                    } else {
                        draw_note_cap(&mut expected, &gray, cap);
                    }
                    assert_eq!(got.data(), expected.data(), "x={x}, y={bottom}, flip={flipped}");
                }
            }
        }
    }

    #[test]
    fn hold_blit_matches_tiny_skia_for_every_alpha_and_destination_value() {
        let mut src = Pixmap::new(256, 256).unwrap();
        let mut dst = Pixmap::new(256, 256).unwrap();
        for (i, (s, d)) in src.data_mut().chunks_exact_mut(4).zip(dst.data_mut().chunks_exact_mut(4)).enumerate() {
            let (a, v) = (i as u8, (i >> 8) as u8);
            s.copy_from_slice(&[0, a / 2, a, a]);
            d.copy_from_slice(&[v, v, v, v]);
        }
        let mut expected = dst.clone();
        expected.draw_pixmap(0, 0, src.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        blit_hold_body(&mut dst, src.as_ref(), 0.0, 0.0);
        assert!(dst.data() == expected.data());
    }

    #[test]
    fn hold_blit_matches_tiny_skia_at_subpixel_and_clipped_edges() {
        for w in [1, 7, 8, 15, 16, 17, 150] {
            let mut src = Pixmap::new(w, 5).unwrap();
            for (i, s) in src.data_mut().chunks_exact_mut(4).enumerate() {
                let a = (i * 93) as u8;
                s.copy_from_slice(&[a / 2, a, a / 3, a]);
            }
            let mut expected = Pixmap::new(w + 4, 9).unwrap();
            let mut dst = expected.clone();
            for offset in (0..=128).map(|i| 1.0 + i as f32 / 128.0)
                .chain([-2.25, -0.1, 1.4999, 1.5001, 4.2, 5.0])
            {
                for (x, y) in [(offset, 1.25), (1.75, offset)] {
                    expected.fill(Color::from_rgba8(181, 40, 239, 173));
                    dst.data_mut().copy_from_slice(expected.data());
                    expected.draw_pixmap(0, 0, src.as_ref(), &PixmapPaint::default(), Transform::from_translate(x, y), None);
                    blit_hold_body(&mut dst, src.as_ref(), x, y);
                    assert!(dst.data() == expected.data(), "width={w}, x={x}, y={y}");
                }
            }
        }
    }

    #[test]
    fn tall_hold_tile_only_paints_the_current_rows_and_preserves_sampling() {
        let mut tile = Pixmap::new(4, 4000).unwrap();
        for (i, px) in tile.data_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[(i % 180) as u8, 60, 20, 180]);
        }
        let tex = build_texture(&ElementKind::NoteBody { column: 0 }, "body.png", Some(Arc::new(tile)));
        let mut pool = Pixmap::new(16, 80).unwrap();
        pool.fill(Color::WHITE);
        let mut pool = Some(pool);
        for (height, gray) in [(38.75f32, false), (5.25, true), (22.5, true)] {
            let mut dst = Pixmap::new(32, 48).unwrap();
            let mut expected = dst.clone();
            let mut full = Pixmap::new(16, 80).unwrap();
            let y = 1.25;
            draw_hold_body(&mut dst, &tex, 3.75, 13.5, y, y + height, -536.5, y + height, 1, &mut pool, gray);
            assert!(pool.as_ref().unwrap().data()[40 * 16 * 4..].iter().all(|&v| v == 255));
            // Original full-height raster, followed by a visible-only blit.
            draw_texture_scaled(&mut full, &tex, 0.0, -536.5 - y, 13.5, 13500.0);
            if gray {
                for px in full.data_mut().chunks_exact_mut(4) {
                    px.copy_from_slice(&gray_rgba([px[0], px[1], px[2], px[3]]));
                }
            }
            let visible = tiny_skia::PixmapRef::from_bytes(full.data(), 16, height.ceil() as u32).unwrap();
            expected.draw_pixmap(0, 0, visible, &PixmapPaint::default(), Transform::from_translate(3.75, y), None);
            assert!(dst.data() == expected.data(), "height={height}");
        }
    }

    #[test]
    fn clipped_hold_tiles_keep_phase_and_clear_reused_rows() {
        let mut tile = Pixmap::new(4, 3).unwrap();
        for (i, px) in tile.data_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[i as u8 * 10, 60, 20, 128]);
        }
        let tex = build_texture(&ElementKind::NoteBody { column: 0 }, "body.png", Some(Arc::new(tile)));
        let mut pool = Pixmap::new(5, 64).unwrap();
        pool.fill(Color::WHITE);
        let mut pool = Some(pool);
        // At width 5 a tile spans 3.75 pixels. Moving either anchor
        // exactly 100 tiles away must preserve every visible sample.
        for style in [0, 1, 2] {
            for (height, gray) in [(5.25, true), (25.5, false), (8.75, false)] {
                let mut got = Pixmap::new(9, 32).unwrap();
                let mut expected = got.clone();
                let bottom = 1.25 + height;
                // Include the partial last row after rounding height up.
                let head = bottom + 3.75;
                draw_hold_body(&mut got, &tex, 1.25, 5.0, 1.25, bottom,
                    -374.0, head + 375.0, style, &mut pool, gray);
                draw_hold_body(&mut expected, &tex, 1.25, 5.0, 1.25, bottom,
                    1.0, head, style, &mut None, gray);
                assert!(expected.data().iter().any(|&v| v != 0));
                assert_eq!(got.data(), expected.data(), "style={style}, height={height}");
            }
        }
    }

    #[test]
    fn missed_cap_tint_leaves_shared_pixels_unchanged() {
        let mut pm = Pixmap::new(1, 1).unwrap();
        pm.data_mut().copy_from_slice(&[120, 80, 40, 255]);
        let pixels = Arc::new(pm);
        let kind = ElementKind::NoteHead { column: 0 };
        let original = build_texture(&kind, "note.png", Some(Arc::clone(&pixels)));
        let mut missed = original.clone();
        assert!(Arc::ptr_eq(missed.pixmap.as_ref().unwrap(), &pixels));
        tint_gray_texture(&mut missed);
        assert_eq!(original.pixmap.unwrap().data(), &[120, 80, 40, 255]);
        assert_ne!(missed.pixmap.unwrap().data(), pixels.data());
    }

    /// 轨道 origin 三态（stage_origin_x）：居中 / 居中+平移 /
    /// 皮肤屏幕空间折回（平移在皮肤模式下被忽略——皮肤位置是权威）。
    #[test]
    fn stage_origin_x_centres_pans_and_follows_skin() {
        // 4K fixture 几何 @1280×720：scale 1.5、origin_x 160。
        // 居中：total 240 → (640−240)/2 = 200。
        assert_eq!(stage_origin_x(true, 0.0, 1280, 720, 240.0, 136.0), 200.0);
        assert_eq!(stage_origin_x(true, 64.0, 1280, 720, 240.0, 136.0), 264.0);
        assert_eq!(stage_origin_x(true, -64.0, 1280, 720, 240.0, 136.0), 136.0);
        // 皮肤模式：ColumnStart 是 stable 屏幕空间坐标（16:9 → 854 宽、
        // playfield 是其中央 640 带），折回 playfield = 减 origin_x/scale
        // = 106.667；pan 不参与。
        let skin = stage_origin_x(false, 64.0, 1280, 720, 240.0, 137.0);
        assert!(
            (skin - (137.0 - 160.0 / 1.5)).abs() < 1e-4,
            "skin fold: {skin}"
        );
        // 某 4K 皮肤实景值（stable 实机对照）：277 = 854 空间居中；
        // @1920×1080 折回 170.333 → 渲染像素 277×2.25 = 623.25（= stable
        // 同窗口像素）。
        let ftr = stage_origin_x(false, 0.0, 1920, 1080, 300.0, 277.0);
        assert!((ftr - 170.333_33).abs() < 1e-2, "fold: {ftr}");
    }

    #[test]
    fn narrow_stages_keep_skin_coordinates_and_pan_from_the_new_centre() {
        for w in [1440, 1728, 1920] {
            let x = |centre, pan| {
                let stage = stage_origin_x(centre, pan, w, 1080, 300.0, 277.0);
                (w as f32 - 1440.0) / 2.0 + stage * 2.25
            };
            assert!((x(false, -20.0) - 623.25).abs() < 0.001);
            assert_eq!(x(true, 0.0) + 337.5, w as f32 / 2.0);
            assert_eq!(x(true, 20.0) - x(true, 0.0), 45.0);
        }
    }

    /// fallback_color 映射对拍：七类特例色 + 其余全暗灰。
    #[test]
    fn fallback_color_matches_pre_refactor_mapping() {
        for k in crate::skin::all_kinds() {
            let expect = match &k {
                crate::skin::ElementKind::Note { .. } | crate::skin::ElementKind::NoteHead { .. } => {
                    [220, 90, 160, 255]
                }
                crate::skin::ElementKind::NoteBody { .. } => [120, 60, 200, 255],
                crate::skin::ElementKind::NoteTail { .. } => [90, 200, 220, 255],
                crate::skin::ElementKind::Key { .. } => [40, 40, 48, 255],
                crate::skin::ElementKind::KeyDown { .. } => [80, 160, 255, 255],
                crate::skin::ElementKind::StageHint => [255, 255, 255, 120],
                _ => [30, 30, 34, 255],
            };
            assert_eq!(fallback_color(&k), expect, "{k:?}");
        }
    }
}
