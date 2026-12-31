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
pub(crate) mod stage;
mod light;
mod masks;
pub(crate) mod notes;
pub mod scroll;

pub(crate) use geometry::{HoldSpan, StageGeometry};
use light::LightBlend;
pub use masks::StageMasks;

use std::collections::HashSet;
use std::sync::Arc;

use tiny_skia::{Color, FilterQuality, Paint, Pixmap, PixmapPaint, Transform};

use crate::judge::NoteData;
use notes::{Body, Cap, Clip, Part};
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
    files: std::collections::HashMap<String, Option<DecodedImage>>,
}

struct DecodedImage {
    pixels: Arc<Pixmap>,
    stats: std::cell::OnceCell<PixelStats>,
}

#[derive(Clone, Copy)]
pub(crate) struct PixelStats {
    pub opaque_ratio: f32,
    pub paints_any: bool,
}

impl PixelStats {
    pub fn new(pm: Option<&Pixmap>) -> Self {
        let Some(pm) = pm else { return Self { opaque_ratio: 1.0, paints_any: true } };
        let (pixels, _) = pm.data().as_chunks::<4>();
        let covered = pixels.iter().filter(|px| px[3] > 10).count();
        Self {
            opaque_ratio: covered as f32 / pixels.len() as f32,
            paints_any: covered > 0 || pixels.iter().any(|px| px[3] > 0),
        }
    }

    fn for_kind(mut self, kind: &ElementKind, pm: &Pixmap) -> Self {
        // Multiplicative white is neutral. A shared key or note texture
        // using these same bytes must still paint its white pixels.
        if matches!(kind, ElementKind::StageLight) {
            self.paints_any = pm.data().as_chunks::<4>().0.iter().any(|px| *px != [px[3]; 4]);
        }
        self
    }
}

impl<'a> SkinPixels<'a> {
    pub(crate) fn new(probe: crate::skin::elements::Probe<'a>) -> Self {
        Self { probe, files: Default::default() }
    }

    fn file(&mut self, name: &str) -> Option<&DecodedImage> {
        if !self.files.contains_key(name) {
            let image = (self.probe)(name).and_then(|bytes| decode_pixmap_bytes(&bytes))
                .map(|pixels| DecodedImage { pixels, stats: Default::default() });
            self.files.insert(name.to_owned(), image);
        }
        self.files[name].as_ref()
    }

    pub(crate) fn get(&mut self, name: &str) -> Option<Arc<Pixmap>> {
        self.file(name).map(|image| Arc::clone(&image.pixels))
    }

    pub(crate) fn element(&mut self, kind: &ElementKind, name: &str) -> (Option<Arc<Pixmap>>, PixelStats) {
        let Some(image) = self.file(name) else {
            eprintln!("warning: element {kind:?} failed to decode ({name}), using fallback colour");
            return (None, PixelStats::new(None));
        };
        let stats = image.stats.get_or_init(|| PixelStats::new(Some(&image.pixels)));
        (Some(Arc::clone(&image.pixels)), stats.for_kind(kind, &image.pixels))
    }

    fn texture(&mut self, kind: &ElementKind, name: &str) -> Texture {
        let (pm, stats) = self.element(kind, name);
        Texture::new(kind, name, pm, stats)
    }
}

impl Texture {
    fn new(kind: &ElementKind, name: &str, pixmap: Option<Arc<Pixmap>>, stats: PixelStats) -> Self {
        Self {
            pixmap,
            fallback: fallback_color(kind),
            is2x: name.to_lowercase().contains("@2x"),
            opaque_ratio: stats.opaque_ratio,
            paints_any: stats.paints_any,
        }
    }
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
                    pixels.texture(kind, &name)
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
            textures.insert(kind.clone(), pixels.texture(kind, &name));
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
            let y = geometry.top(hit_y - h / 2.0, h, self.layout.upside_down);
            draw_stage_texture(&mut pm, t, [stage_px_x, y, stage_px_w, h], self.layout.upside_down);
        }
        // osu 官方 wiki (Skinning/skin.ini) and lazer 源码:
        // osu.Game.Rulesets.Mania/Skinning/Legacy/LegacyHitTarget.cs.
        // The optional box starts at the hint centre and is one 768-space unit tall.
        if self.layout.judgement_line {
            let height = canvas_h as f32 / 768.0;
            let y = geometry.top(hit_y, height, self.layout.upside_down);
            if let Some(rect) = tiny_skia::Rect::from_xywh(stage_px_x, y, stage_px_w, height) {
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
        use stage::Op;
        let mut scratch = self.scratch.take();
        let tile = [0, 0, pm.width() as usize, pm.height() as usize];
        stage::walk(
            &self.layout, &geometry, &col_x_px, p, notes, held, reheld, true,
            |kind, time| {
                let t = self.texture_anim(kind, time)?;
                let (width, height) = t.pixmap.as_ref().map_or((0, 0), |src| (src.width(), src.height()));
                Some(stage::Image {
                    texture: t, width, height, is2x: t.is2x, paints: t.paints_any, fallback: t.fallback,
                })
            },
            |op| match op {
                Op::Block(color, [x, y, w, h]) => fill_block(pm, x, y, w, h, color),
                Op::Texture(t, rect, flipped) => draw_stage_texture(pm, t, rect, flipped),
                Op::Notes => self.draw_notes(pm, &geometry, &col_x_px, p, notes,
                    hidden, held, reheld, dropped, missed, &mut scratch),
                Op::ColumnLight(t, [x, y, w, h], alpha) => {
                    if let Some(src) = &t.pixmap {
                        let mode = if self.layout.upside_down {
                            LightBlend::MultiplicativeFlipped
                        } else {
                            LightBlend::Multiplicative
                        };
                        blend_light(pm, src, x, y, w, h, mode, alpha);
                    }
                }
                Op::Glow(t, rect, alpha) => {
                    let Some(src) = &t.pixmap else { return };
                    if let Some(lights) = deferred.as_mut() {
                        if light::bounds(tile, rect, alpha).is_some() {
                            lights.push(PendingLight { src: Arc::clone(src), rect, alpha });
                        }
                    } else {
                        let [x, y, w, h] = rect;
                        blend_light(pm, src, x, y, w, h, LightBlend::Additive, alpha);
                    }
                }
                Op::Cover(mask) | Op::Hud(Some(mask)) => mask.blend(pm),
                Op::Warnings | Op::Hud(None) => {}
            },
        );
        self.scratch = scratch;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_notes(
        &self,
        pm: &mut Pixmap,
        geometry: &StageGeometry,
        col_x_px: &[f32],
        p: &FrameParams,
        notes: &NoteData,
        hidden: &HashSet<(usize, usize)>,
        held: &HashSet<(usize, usize)>,
        reheld: &HashSet<(usize, usize)>,
        dropped: &HashSet<(usize, usize)>,
        missed: &HashSet<(usize, usize)>,
        scratch: &mut Option<Pixmap>,
    ) {
        let fallback = Texture {
            pixmap: None,
            fallback: [220, 90, 160, 255],
            is2x: false,
            opaque_ratio: 1.0,
            paints_any: true,
        };
        notes::walk(
            &self.layout, geometry, col_x_px, p, notes, hidden, held, reheld, dropped, missed, true,
            |kind, time| self.texture_anim(kind, time),
            |t| t.pixmap.as_ref().map(|img| (img.height() as f32 / img.width() as f32, t.opaque_ratio)),
            |part| match part {
                Part::Cap { image, cap, clip, flipped, gray } => {
                    let t = image.unwrap_or(&fallback);
                    if clip != Clip::Full {
                        draw_clipped_tail(pm, t, cap, flipped, clip);
                    } else {
                        draw_note_cap_maybe_gray(pm, t, cap, flipped, gray);
                    }
                }
                Part::Body { image: Some(t), body, gray } => draw_hold_body(pm, t, body, scratch, gray),
                Part::Body { image: None, body, gray } => {
                    let color = [120, 60, 200, 255];
                    fill_block(pm, body.x, body.top, body.width, body.bottom - body.top,
                        if gray { gray_rgba(color) } else { color });
                }
            },
        );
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
fn draw_clipped_tail(pm: &mut Pixmap, tex: &Texture, cap: Cap, flipped: bool, clip: Clip) {
    let h = cap_height_px(tex, cap.height_width);
    if !tex.paints_anything() || !h.is_finite() || cap.width <= 0.0 {
        return;
    }
    let (top, bottom) = match clip {
        Clip::Above(y) => (0.0, y),
        Clip::Below(y) => (y, pm.height() as f32),
        Clip::Full => (0.0, pm.height() as f32),
    };
    let start = (cap.bottom - h).max(top);
    let end = cap.bottom.min(bottom);
    if end <= start {
        return;
    }
    let Some(src) = tex.pixmap.as_deref() else {
        fill_block(pm, cap.x, start, cap.width, end - start, tex.fallback);
        return;
    };
    let width = pm.width();
    let first = (top.round() as u32).min(pm.height());
    let last = (bottom.round() as u32).min(pm.height());
    if first >= last {
        return;
    }
    let stride = width as usize * 4;
    let data = &mut pm.data_mut()[first as usize * stride..last as usize * stride];
    let Some(mut region) = tiny_skia::PixmapMut::from_bytes(data, width, last - first) else {
        return;
    };
    let (y, height) = if flipped {
        (cap.bottom, -h)
    } else {
        let aspect = src.height() as f32 / src.width() as f32;
        (cap.bottom - cap.height_width * aspect, h)
    };
    draw_scaled_pixels(&mut region, src, cap.x, y - first as f32, cap.width, height);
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
fn draw_hold_body(
    pm: &mut Pixmap,
    t: &Texture,
    body: Body,
    scratch: &mut Option<Pixmap>,
    gray: bool,
) {
    let Body { x, width: w, top: clip_top, bottom: clip_bottom, .. } = body;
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
    // Select destination pixel centres in [top, bottom). Rounding the
    // origin and independently rounding the height up can paint one row
    // beyond the judgement line when a transparent cap exposes the body.
    let first = (clip_top - 0.5).ceil();
    let end = (clip_bottom - 0.5).ceil();
    let want_h = (end - first) as u32;
    if want_h == 0 {
        return;
    }
    let want_w = (w.ceil() as u32).max(1);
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
    body.tiles(tile_h, |y, h| {
        let (y, h) = if body.flipped { (y + h, -h) } else { (y, h) };
        draw_scaled_pixels(&mut region, src, 0.0, y, w, h);
    });
    if gray {
        // miss 灰化：body 全体 DarkGray 乘（premultiplied RGB×k，α 不动）。
        for px in region.data_mut().chunks_exact_mut(4) {
            px[0] = (px[0] as f32 * MISS_GRAY) as u8;
            px[1] = (px[1] as f32 * MISS_GRAY) as u8;
            px[2] = (px[2] as f32 * MISS_GRAY) as u8;
        }
    }
    blit_hold_body(pm, region.as_ref(), x, first);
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

fn draw_stage_texture(pm: &mut Pixmap, t: &Texture, [x, y, w, h]: [f32; 4], flipped: bool) {
    if flipped && let Some(src) = &t.pixmap {
        draw_scaled_pixels(&mut pm.as_mut(), src, x, y + h, w, -h);
    } else {
        draw_texture_scaled(pm, t, x, y, w, h);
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
    fn one_file_retains_separate_light_and_key_visibility() {
        let mut image = Pixmap::new(2, 1).unwrap();
        image.data_mut().copy_from_slice(&[255; 8]);
        let png = image.encode_png().unwrap();
        let reads = std::cell::Cell::new(0);
        let probe = |_: &str| {
            reads.set(reads.get() + 1);
            Some(png.clone())
        };
        let mut pixels = SkinPixels::new(&probe);
        for _ in 0..2 {
            let light = pixels.texture(&ElementKind::StageLight, "shared.png");
            let key = pixels.texture(&ElementKind::Key { column: 0 }, "shared.png");
            assert!(!light.paints_any && key.paints_any);
            assert_eq!(light.opaque_ratio, 1.0);
            assert!(Arc::ptr_eq(light.pixmap.as_ref().unwrap(), key.pixmap.as_ref().unwrap()));
        }
        assert_eq!(reads.get(), 1);
    }

    fn build_texture(kind: &ElementKind, name: &str, pixmap: Option<Arc<Pixmap>>) -> Texture {
        let stats = PixelStats::new(pixmap.as_deref());
        let stats = pixmap.as_ref().map_or(stats, |pm| stats.for_kind(kind, pm));
        Texture::new(kind, name, pixmap, stats)
    }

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
                                LightBlend::Multiplicative | LightBlend::MultiplicativeFlipped => d * (sample(c) + (255.0 - sample(3))) / 255.0,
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
        assert!(!notes::covers_seam(cap_height_px(&tall, huge.height_width), Some(tall.opaque_ratio)));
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
    fn hold_body_stops_at_the_last_covered_pixel_centre() {
        let mut tile = Pixmap::new(2, 16).unwrap();
        tile.fill(Color::WHITE);
        let tex = build_texture(&ElementKind::NoteBody { column: 0 }, "body.png", Some(Arc::new(tile)));
        let mut scratch = None;
        for (top, bottom) in [(2.75, 9.0), (2.5, 8.5), (2.6, 3.4), (2.4, 8.6), (2.7, 8.49)] {
            let mut dst = Pixmap::new(4, 12).unwrap();
            let body = Body {
                x: 0.0, width: 4.0, top, bottom, phase_tail: top, phase_head: bottom, style: 1,
                up: false, flipped: false,
            };
            draw_hold_body(&mut dst, &tex, body, &mut scratch, false);
            for (row, pixels) in dst.data().chunks_exact(16).enumerate() {
                let centre = row as f32 + 0.5;
                let value = if top <= centre && centre < bottom { 255 } else { 0 };
                assert_eq!(pixels, &[value; 16], "top={top}, bottom={bottom}, row={row}");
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
            let body = Body {
                x: 3.75, width: 13.5, top: y, bottom: y + height,
                phase_tail: -536.5, phase_head: y + height, style: 1,
                up: false, flipped: false,
            };
            draw_hold_body(&mut dst, &tex, body, &mut pool, gray);
            assert!(pool.as_ref().unwrap().data()[40 * 16 * 4..].iter().all(|&v| v == 255));
            // Original full-height raster, followed by a visible-only blit.
            draw_texture_scaled(&mut full, &tex, 0.0, -536.5 - y, 13.5, 13500.0);
            if gray {
                for px in full.data_mut().chunks_exact_mut(4) {
                    px.copy_from_slice(&gray_rgba([px[0], px[1], px[2], px[3]]));
                }
            }
            let rows = (0..48).filter(|&row| {
                let centre = row as f32 + 0.5;
                y <= centre && centre < y + height
            }).count() as u32;
            let visible = tiny_skia::PixmapRef::from_bytes(full.data(), 16, rows).unwrap();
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
                let body = Body {
                    x: 1.25, width: 5.0, top: 1.25, bottom,
                    phase_tail: 1.0, phase_head: bottom + 3.75, style,
                    up: false, flipped: false,
                };
                let shifted = Body { phase_tail: -374.0, phase_head: body.phase_head + 375.0, ..body };
                draw_hold_body(&mut got, &tex, shifted, &mut pool, gray);
                draw_hold_body(&mut expected, &tex, body, &mut None, gray);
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
