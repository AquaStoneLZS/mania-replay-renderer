//! The GPU pipeline's view of a loaded skin (decision D11): the resolved
//! layout plus, per element, texture metadata and the premultiplied RGBA
//! bytes for the upload. Mirrors the private `Texture` table inside
//! [`crate::render::StageRenderer`] — formulas copied verbatim (the
//! duplication is deliberate; the CPU renderer stays the reference), while
//! the decode helpers themselves are shared (`render::decode_pixmap_bytes`
//! etc.) so there is exactly one decode path.

use std::collections::HashMap;
use std::sync::Arc;
use tiny_skia::Pixmap;

use crate::render::{decode_pixmap_bytes, fallback_color, SkinPixels};
use crate::skin::{ElementKind, LoadedSkin};

/// Metadata for one skin texture as the draw-list builder needs it.
#[derive(Debug, Clone)]
pub struct GpuTextureMeta {
    /// GPU texture slot ([`crate::gpu::SLOT_WHITE`] and
    /// [`crate::gpu::SLOT_STATIC`] are reserved; skin slots start at 2).
    pub slot: u32,
    /// Decoded pixel size (0 when the element could not be decoded —
    /// those draw as their fallback colour block and never upload).
    pub w: u32,
    pub h: u32,
    /// h / w of the decoded image (1.0 for the fallback block).
    pub aspect: f32,
    /// Flat fallback colour per element kind (`render::fallback_color`).
    pub fallback: [u8; 4],
    /// `@2x` variant (absolute-size draws halve the pixel size).
    pub is2x: bool,
    /// Whether image bytes decoded at all (false = fallback block).
    pub decoded: bool,
    /// Fraction of pixels with alpha > 10 (same cutoff as the CPU table).
    pub opaque_ratio: f32,
    /// Any alpha > 0 — a fully transparent texture can skip its whole draw.
    pub paints_any: bool,
}

impl GpuTextureMeta {
    /// The texture aspect scales the shared note-height reference width.
    pub fn cap_height(&self, height_width: f32) -> f32 {
        height_width * self.aspect
    }

    /// Whether a cap drawn from this texture can cover the body's seam
    /// overlap (verbatim mirror of `Texture::covers_seam`: coverage ratio
    /// ≥ 0.25 AND a real ≥2px drawn height; the fallback colour block is
    /// opaque by construction). See docs/dev/pitfalls §4/§5 for the 投皮
    /// skins that motivated it.
    pub fn covers_seam(&self, height_width: f32) -> bool {
        let h = self.cap_height(height_width);
        h.is_finite() && (!self.decoded || (self.opaque_ratio >= 0.25 && h >= 2.0))
    }
}

/// One loaded frame sequence (mirror of the CPU renderer's `ElementAnim`):
/// per-frame metadata plus the element class's timing. The frame INDEX is
/// picked by the shared `skin::anim::frame_index` at draw-list build time.
#[derive(Debug, Clone)]
pub struct GpuAnim {
    pub frames: Vec<GpuTextureMeta>,
    pub timing: crate::skin::anim::AnimTiming,
}

struct PendingRank {
    index: usize,
    scale: f32,
    bytes: Vec<u8>,
    // Resolve cache markers before the old scene leaves the preview cache.
    cached: Option<Arc<Pixmap>>,
}

fn cached_lazer_pixels(key: &str) -> Option<Arc<Pixmap>> {
    #[cfg(any(target_arch = "wasm32", test))]
    return crate::content_cache::preview::lazer_pixmap(key);
    #[cfg(not(any(target_arch = "wasm32", test)))]
    {
        let _ = key;
        None
    }
}

/// Only the current lazer scene owns upload slots. Keep them separate from
/// the append-only stable queue, which may still receive delayed textures.
#[derive(Default)]
pub(crate) struct LazerTextures {
    pub(crate) active: HashMap<String, (u32, Arc<Pixmap>)>,
    pub(crate) revision: u64,
    ranks: [Option<PendingRank>; 8],
    spare: Vec<u32>,
}

impl LazerTextures {
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn clear_preview(&mut self) {
        self.ranks = Default::default();
        self.spare.extend(self.active.drain().map(|(_, (slot, _))| slot));
        self.revision += 1;
        crate::content_cache::preview::clear_lazer();
    }

    fn load(&mut self, spec: &mut crate::lazer_play::SceneSpec, next: &mut u32) -> crate::lazer_play::assets::Assets {
        use crate::content_cache;
        let results = spec.select.as_ref().and_then(|s| s.results.as_ref());
        self.ranks = std::array::from_fn(|rank| {
            let results = results?;
            if !results.deferred_ranks[rank] { return None; }
            let index = results.ranks[rank]?;
            let texture = spec.textures.get(index)?;
            let bytes = spec.files.remove(&texture.file)?;
            let cached = content_cache::marker_key(&bytes)
                .and_then(|key| self.active.get(key).map(|(_, pm)| pm.clone()).or_else(|| cached_lazer_pixels(key)));
            Some(PendingRank { index, scale: texture.scale, bytes, cached })
        });
        let mut previous = std::mem::take(&mut self.active);
        let assets = crate::lazer_play::assets::Assets::load(spec, &mut |_, bytes| {
            self.register(bytes, next, None, |key| previous.remove(key))
        });
        // Leave the previous slots available for sharing until the last
        // lookup. Only their numbers survive, for reuse on later switches.
        self.spare.extend(previous.values().map(|(slot, _)| *slot));
        self.publish();
        assets
    }

    fn publish(&mut self) {
        self.revision += 1;
        #[cfg(any(target_arch = "wasm32", test))]
        crate::content_cache::preview::replace_lazer(
            self.active.iter().map(|(key, (_, pm))| (key.clone(), Arc::clone(pm))).collect(),
        );
    }

    fn register(
        &mut self, bytes: &[u8], next: &mut u32, cached: Option<Arc<Pixmap>>,
        previous: impl FnOnce(&str) -> Option<(u32, Arc<Pixmap>)>,
    ) -> Option<(u32, u32, u32)> {
        use crate::content_cache;
        use std::collections::hash_map::Entry;
        let key = content_cache::marker_key(bytes).map(str::to_owned).unwrap_or_else(|| content_cache::key(bytes));
        let (slot, pm) = match self.active.entry(key) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let texture = previous(entry.key()).or_else(|| {
                    let pm = cached.or_else(|| cached_lazer_pixels(entry.key()))
                        .or_else(|| crate::render::decode_pixmap_uncached(bytes).map(Arc::new))?;
                    let slot = self.spare.pop().unwrap_or_else(|| {
                        let slot = *next;
                        *next += 1;
                        slot
                    });
                    Some((slot, pm))
                })?;
                entry.insert(texture)
            }
        };
        Some((*slot, pm.width(), pm.height()))
    }

    fn load_rank(&mut self, rank: usize, assets: &mut crate::lazer_play::assets::Assets, next: &mut u32) {
        let Some(pending) = self.ranks[rank.min(7)].take() else { return };
        let before = self.active.len();
        let Some((slot, w, h)) = self.register(&pending.bytes, next, pending.cached, |_| None) else { return };
        assets.textures[pending.index] = Some(crate::lazer_play::assets::Tex {
            slot, width: w as f32 / pending.scale, height: h as f32 / pending.scale,
        });
        if self.active.len() != before { self.publish(); }
    }

    /// Several skin changes may precede a draw. Compare against the slots
    /// actually uploaded, including their contents in case a slot was reused.
    pub(crate) fn retire(&self, uploaded: &mut HashMap<String, u32>, mut release: impl FnMut(u32)) {
        uploaded.retain(|key, slot| {
            let keep = self.active.get(key).is_some_and(|(current, _)| *current == *slot);
            if !keep {
                release(*slot);
            }
            keep
        });
    }
}

/// Layout + texture table for the GPU pipeline. Built once per loaded skin
/// (same probe the CPU renderer uses), kept alive in the preview session:
/// the metadata drives draw-list generation, the bytes feed the GPU upload
/// at attach time.
pub struct GpuSkin {
    /// The resolved `[Mania]` layout (column widths/positions, hit
    /// position, NoteBodyStyle) — draw-list geometry input.
    pub layout: crate::skin::ManiaLayout,
    pub results_wide: bool,
    pub results_score_overlap: i32,
    textures: HashMap<ElementKind, GpuTextureMeta>,
    /// Frame sequences; an entry takes draw priority over the same kind's
    /// static texture.
    anims: HashMap<ElementKind, GpuAnim>,
    /// Separate slots can share the same decoded pixels with the preview
    /// cache, the CPU renderer and the session being replaced.
    uploads: Vec<(u32, Arc<Pixmap>)>,
    pub(crate) lazer: LazerTextures,
    pub(crate) tosu: Option<super::tosu::Hud>,
    /// 会话级动态纹理（场景 BG、栅格化文本等非皮肤元素），按名取用。
    dynamic: HashMap<String, GpuTextureMeta>,
    /// Next free GPU texture slot — the ONE slot counter for skin elements
    /// (build) and session dynamics (add_dynamic) alike. Deriving the next
    /// slot from `uploads.last()+1` would collide: a
    /// trailing slot that failed to decode (placeholder bytes)
    /// has no uploads entry, so the derived number would reuse it.
    next_slot: u32,
    /// [`crate::gpu::render_scale`] when built: the size dynamic textures
    /// rasterised on the CPU are made for.
    render_scale: f32,
    /// Slots whose image covers only part of its upload (a virtual size
    /// times the scale is not whole): the covered uv fraction.
    content_uv: HashMap<u32, [f32; 2]>,
}

impl GpuSkin {
    /// Standalone construction for callers without a CPU renderer.
    pub fn build(skin: &LoadedSkin, probe: &dyn Fn(&str) -> Option<Vec<u8>>) -> GpuSkin {
        Self::with_pixels(skin, &mut SkinPixels::new(probe))
    }

    pub(crate) fn with_pixels(skin: &LoadedSkin, pixels: &mut SkinPixels<'_>) -> GpuSkin {
        let mut textures = HashMap::new();
        let mut anims = HashMap::new();
        let mut uploads = Vec::new();
        let mut next_slot = crate::gpu::SLOT_STATIC + 1;

        // Frame sequences first; their names are skipped in the static walk
        // below (an animated kind has no static entry).
        for (kind, frames) in &skin.anims {
            if frames.is_empty() {
                continue;
            }
            let timing =
                crate::skin::anim::timing_for(kind, frames.len(), &skin.layout);
            let mut metas = Vec::with_capacity(frames.len());
            for name in frames {
                let name = name.to_string_lossy().to_string();
                let pixmap = pixels.element(kind, &name);
                // 血条贴图：横美术预旋转 CCW 90°（stable mania 竖置语义），
                // 装载期转置绕开 shader 两角 uv 模型表达不了旋转的限制。
                let pixmap =
                    pixmap.map(|pm| rotate_scorebar(kind, pm));
                metas.push(self::meta_from_pixmap(
                    kind,
                    &name,
                    pixmap,
                    &mut next_slot,
                    &mut uploads,
                ));
            }
            anims.insert(kind.clone(), GpuAnim { frames: metas, timing });
        }

        for (kind, name) in &skin.found {
            let name = name.to_string_lossy().to_string();
            if anims.contains_key(kind) {
                continue;
            }
            let pixmap = pixels.element(kind, &name);
            let pixmap = pixmap.map(|pm| rotate_scorebar(kind, pm));
            let meta = self::meta_from_pixmap(kind, &name, pixmap, &mut next_slot, &mut uploads);
            textures.insert(kind.clone(), meta);
        }
        let stand_in = !textures.get(&ElementKind::WarningArrow).is_some_and(|m| m.decoded);
        let mut built = GpuSkin {
            layout: skin.layout.clone(),
            results_wide: skin.results_wide,
            results_score_overlap: skin.results_score_overlap,
            textures,
            anims,
            uploads,
            lazer: LazerTextures::default(),
            tosu: None,
            dynamic: HashMap::new(),
            next_slot,
            render_scale: crate::gpu::render_scale(),
            content_uv: HashMap::new(),
        };
        if stand_in {
            let arrow = built.add_sized(warning_arrow_pixmap(built.render_scale), WARNING_ARROW_SIZE);
            built.textures.insert(ElementKind::WarningArrow, arrow);
        }
        built
    }

    pub fn render_scale(&self) -> f32 {
        self.render_scale
    }

    pub(crate) fn load_lazer_assets(&mut self, spec: &mut crate::lazer_play::SceneSpec) -> crate::lazer_play::assets::Assets {
        self.lazer.load(spec, &mut self.next_slot)
    }

    pub(crate) fn load_lazer_rank(&mut self, rank: usize, assets: &mut crate::lazer_play::assets::Assets) {
        self.lazer.load_rank(rank, assets, &mut self.next_slot);
    }

    /// The part of `slot`'s upload its image covers; sprites and quads'
    /// 0..1 uv span it.
    pub fn content_uv(&self, slot: u32) -> [f32; 2] {
        self.content_uv.get(&slot).copied().unwrap_or([1.0; 2])
    }

    /// Register a raster made for the render scale: `pm` covers `size ×
    /// scale` pixels (rounded up) and sprites size it as `size`.
    pub fn add_dynamic_sized(&mut self, name: &str, pm: tiny_skia::Pixmap, size: (u32, u32)) {
        let meta = self.add_sized(pm, size);
        self.dynamic.insert(name.to_string(), meta);
    }

    /// [`Self::add_dynamic_sized`] from premultiplied RGBA bytes of
    /// [`crate::text::raster_size`] pixels a side.
    pub fn add_raster(&mut self, name: &str, size: (u32, u32), rgba: Vec<u8>) {
        let raster = |v| crate::text::raster_size(v, self.render_scale);
        if let Some(pm) = tiny_skia::IntSize::from_wh(raster(size.0), raster(size.1))
            .and_then(|pixels| tiny_skia::Pixmap::from_vec(rgba, pixels))
        {
            self.add_dynamic_sized(name, pm, size);
        }
    }

    fn add_sized(&mut self, pm: tiny_skia::Pixmap, (w, h): (u32, u32)) -> GpuTextureMeta {
        let covered = [
            w as f32 * self.render_scale / pm.width() as f32,
            h as f32 * self.render_scale / pm.height() as f32,
        ];
        let mut meta = meta_from_pixmap_kindless(Arc::new(pm), &mut self.next_slot, &mut self.uploads);
        (meta.w, meta.h, meta.aspect) = (w, h, h as f32 / w as f32);
        if covered != [1.0; 2] {
            self.content_uv.insert(meta.slot, covered);
        }
        meta
    }

    /// 注册会话级动态纹理（场景 BG / 栅格化文本）：分配下一槽位并入上传
    /// 表。pixmap 必须已是预乘 RGBA。同幂等覆盖同名。
    pub fn add_dynamic(&mut self, name: &str, pm: impl Into<Arc<Pixmap>>) -> GpuTextureMeta {
        let meta = meta_from_pixmap_kindless(pm.into(), &mut self.next_slot, &mut self.uploads);
        self.dynamic.insert(name.to_string(), meta.clone());
        meta
    }

    /// 动态纹理元数据（场景 draw-list 按名取用）。
    pub fn meta_dynamic(&self, name: &str) -> Option<&GpuTextureMeta> {
        self.dynamic.get(name)
    }

    /// Metadata for one element; `None` when the skin lacks it entirely
    /// (the draw-list builder then takes the fallback-block branch, same
    /// as `StageRenderer::texture` returning `None`).
    pub fn meta(&self, kind: &ElementKind) -> Option<&GpuTextureMeta> {
        self.textures.get(kind)
    }

    /// Frame-aware lookup (mirror of `StageRenderer::texture_anim`): the
    /// shared `skin::anim::frame_index` keeps CPU and GPU on one clock.
    pub fn meta_anim(&self, kind: &ElementKind, elapsed_ms: f32) -> Option<&GpuTextureMeta> {
        if let Some(anim) = self.anims.get(kind) {
            let idx =
                crate::skin::anim::frame_index(anim.frames.len(), anim.timing, elapsed_ms);
            return anim.frames.get(idx);
        }
        self.textures.get(kind)
    }

    /// Session-wide uploads. Lazer scene textures have a separate lifetime.
    pub fn uploads(&self) -> &[(u32, Arc<Pixmap>)] {
        &self.uploads
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn pending_rank_pixels(&self) -> impl Iterator<Item = &Arc<Pixmap>> {
        self.lazer.ranks.iter().flatten().filter_map(|rank| rank.cached.as_ref())
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn texture_groups(&self) -> HashMap<u32, &'static str> {
        let mut groups = HashMap::new();
        let mut add = |kind: &ElementKind, slot| {
            let name = match kind {
                ElementKind::RankingGradeSmall { .. }
                | ElementKind::SelectExtra(crate::skin::SelectExtra::SilverX | crate::skin::SelectExtra::SilverS) => "badges",
                _ => match crate::skin::family_of(kind) {
                    1 => "stableResults",
                    2 => "stableSelect",
                    _ => "stablePlay",
                },
            };
            groups.insert(slot, name);
        };
        for (kind, meta) in &self.textures {
            add(kind, meta.slot);
        }
        for (kind, anim) in &self.anims {
            for frame in &anim.frames {
                add(kind, frame.slot);
            }
        }
        if let Some(bg) = self.meta_dynamic("__bg__") {
            groups.insert(bg.slot, "background");
        }
        groups
    }

    /// Append the chosen results badge to the same incremental upload queue.
    pub(crate) fn load_grade(&mut self, kind: ElementKind, name: &str, bytes: &[u8]) {
        let pm = decode_pixmap_bytes(bytes);
        if pm.is_none() {
            eprintln!("warning: failed to decode results badge {name}");
        }
        let meta = meta_from_pixmap(&kind, name, pm, &mut self.next_slot, &mut self.uploads);
        self.textures.insert(kind, meta);
    }

    /// Replace a deferred static texture or animation frame in its original slot.
    pub fn replace_texture(
        &mut self,
        kind: &ElementKind,
        frame: Option<usize>,
        pm: impl Into<Arc<Pixmap>>,
        is2x: bool,
    ) -> Option<GpuTextureMeta> {
        let old = match frame {
            Some(index) => self.anims.get_mut(kind)?.frames.get_mut(index)?,
            None => self.textures.get_mut(kind)?,
        };
        let mut slot = old.slot;
        *old = meta_common(
            Some(rotate_scorebar(kind, pm.into())),
            &mut slot,
            &mut self.uploads,
            old.fallback,
            is2x,
        );
        Some(old.clone())
    }
}

const WARNING_ARROW_SIZE: (u32, u32) = (36, 28);

/// Neutral artwork for skins without a warning arrow.
fn warning_arrow_pixmap(scale: f32) -> tiny_skia::Pixmap {
    use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

    let [w, h] = [WARNING_ARROW_SIZE.0, WARNING_ARROW_SIZE.1].map(|v| crate::text::raster_size(v, scale));
    let mut pm = Pixmap::new(w, h).expect("warning arrow pixmap");
    let mut path = PathBuilder::new();
    path.move_to(2.0, 8.0);
    path.line_to(7.0, 2.0);
    path.line_to(18.0, 13.0);
    path.line_to(29.0, 2.0);
    path.line_to(34.0, 8.0);
    path.line_to(18.0, 25.0);
    path.close();
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 220);
    pm.fill_path(&path.finish().expect("warning arrow path"), &paint, FillRule::Winding, Transform::from_scale(scale, scale), None);
    pm
}

/// Texture metadata + upload entry for one decoded element (shared by the
/// static and animation-frame walks).
/// 血条两元素（横美术）在装载期预旋转 CCW 90°——stable mania 竖置语义；
/// 装载期转置绕开 shader 两角 uv 插值表达不了旋转的限制。
fn rotate_scorebar(kind: &ElementKind, pm: Arc<Pixmap>) -> Arc<Pixmap> {
    if !matches!(kind, ElementKind::ScorebarBg | ElementKind::ScorebarColour) {
        return pm;
    }
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let src = pm.data();
    let mut out = tiny_skia::Pixmap::new(h as u32, w as u32).expect("rotated pixmap");
    let dst = out.data_mut();
    // new(nx, ny) = old(W−1−ny, nx)：art 左边缘 → 新底边、art 顶 → 新左（CCW）。
    // di 行主序 = (ny, nx)（行 ny、列 nx，行距 = out 宽 h）；nx/ny 对调会让
    // 横美术不崩但写出"镜像美术横卧槽顶"的乱码，竖美术直接越界 panic。
    for ny in 0..w {
        for nx in 0..h {
            let ox = w - 1 - ny;
            let oy = nx;
            let si = (oy * w + ox) * 4;
            let di = (ny * h + nx) * 4;
            dst[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
    Arc::new(out)
}

fn meta_from_pixmap(
    kind: &ElementKind,
    name: &str,
    pixmap: Option<Arc<Pixmap>>,
    next_slot: &mut u32,
    uploads: &mut Vec<(u32, Arc<Pixmap>)>,
) -> GpuTextureMeta {
    meta_common(
        pixmap,
        next_slot,
        uploads,
        fallback_color(kind),
        name.to_lowercase().contains("@2x"),
    )
}

/// 动态纹理（非皮肤元素）：fallback 概念不适用（解码失败直接不注册）。
fn meta_from_pixmap_kindless(
    pm: Arc<Pixmap>,
    next_slot: &mut u32,
    uploads: &mut Vec<(u32, Arc<Pixmap>)>,
) -> GpuTextureMeta {
    meta_common(Some(pm), next_slot, uploads, [0, 0, 0, 0], false)
}

fn meta_common(
    pixmap: Option<Arc<Pixmap>>,
    next_slot: &mut u32,
    uploads: &mut Vec<(u32, Arc<Pixmap>)>,
    fallback: [u8; 4],
    is2x: bool,
) -> GpuTextureMeta {
    let opaque_ratio = pixmap.as_ref().map_or(1.0, |pm| {
        let d = pm.data();
        let n = d.len() / 4;
        if n == 0 {
            1.0
        } else {
            d.chunks_exact(4).filter(|px| px[3] > 10).count() as f32 / n as f32
        }
    });
    // Same predicate as paints_anything(): ANY alpha > 0 (not the
    // >10 cutoff of opaque_ratio) — the skip decision never flips
    // on alpha 1..=10 pixels.
    let paints_any = pixmap
        .as_ref()
        .map(|pm| pm.data().chunks_exact(4).any(|px| px[3] > 0))
        .unwrap_or(true); // fallback colour block paints
    let slot = *next_slot;
    *next_slot += 1;
    let decoded = pixmap.is_some();
    let (w, h, aspect) = if let Some(pm) = pixmap {
        let (w, h) = (pm.width(), pm.height());
        uploads.push((slot, pm));
        (w, h, h as f32 / w as f32)
    } else {
        (0, 0, 1.0)
    };
    GpuTextureMeta {
        slot,
        w,
        h,
        aspect,
        fallback,
        is2x,
        decoded,
        opaque_ratio,
        paints_any,
    }
}

#[cfg(test)]
mod lazer_texture_tests {
    use super::*;
    use crate::content_cache::{key, marker};
    use crate::lazer_play::{SceneSpec, spec::{FontRef, StageSpec, TextureRef}};

    fn png(width: u32) -> Vec<u8> {
        Pixmap::new(width, 1).unwrap().encode_png().unwrap()
    }

    fn scene(files: &[(&str, Vec<u8>)]) -> SceneSpec {
        let mut spec = SceneSpec::new(StageSpec::unskinned(4), Default::default());
        for (name, bytes) in files {
            spec.textures.push(TextureRef { file: name.to_string(), scale: 1.0 });
            spec.files.insert(name.to_string(), bytes.clone());
        }
        spec
    }

    #[test]
    fn deferred_ranks_pin_markers_and_share_content_without_reusing_stale_slots() {
        use crate::lazer_play::select::{SelectSpec, results::ResultsSpec};
        let mut textures = LazerTextures::default();
        let mut next = 2;
        let k = key(&png(11));
        textures.load(&mut scene(&[("old", png(11))]), &mut next);
        let original = textures.active[&k].1.clone();
        let mut spec = scene(&[("grade", marker(&k)), ("alias", png(12)), ("note", png(12)), ("bad", vec![0])]);
        spec.textures[0].scale = 2.0;
        let mut results = ResultsSpec::default();
        results.ranks[..3].copy_from_slice(&[Some(0), Some(1), Some(3)]);
        results.deferred_ranks[..3].fill(true);
        spec.select = Some(SelectSpec { results: Some(results), ..Default::default() });
        let mut assets = textures.load(&mut spec, &mut next);
        let revision = textures.revision;
        assert_eq!(textures.active.len(), 1);
        assert!(assets.get(0).is_none() && assets.get(1).is_none());
        crate::content_cache::preview::replace_lazer(HashMap::new());
        crate::content_cache::preview::commit_session();
        textures.load_rank(0, &mut assets, &mut next);
        assert!(Arc::ptr_eq(&original, &textures.active[&k].1));
        assert_eq!(assets.get(0).unwrap().width, 5.5);
        textures.load_rank(1, &mut assets, &mut next);
        assert_eq!(assets.get(1), assets.get(2));
        textures.load_rank(2, &mut assets, &mut next);
        assert!(assets.get(3).is_none());
        assert_eq!(textures.revision, revision + 1);
        let mut replacement = textures.load(&mut scene(&[]), &mut next);
        textures.load_rank(0, &mut replacement, &mut next);
        assert!(textures.active.is_empty());
    }

    #[test]
    fn switching_lazer_skins_reuses_shared_pages_and_retires_only_old_slots() {
        let mut textures = LazerTextures::default();
        let mut next = 10;
        let mut spec = scene(&[("note", png(1)), ("page", png(2)), ("alias", png(2))]);
        spec.textures[2].scale = 2.0;
        spec.fonts.torus_regular = Some(FontRef { file: "glyphs".into(), pages: vec![Some(1)] });
        let mut font = b"BMF\x03\x04\x14\0\0\0".to_vec();
        font.extend_from_slice(&[0; 20]);
        spec.files.insert("glyphs".into(), font);
        let a = textures.load(&mut spec, &mut next);
        let note = a.get(0).unwrap();
        let page = a.get(1).unwrap();
        assert_eq!(a.get(2).unwrap().slot, page.slot);
        assert_eq!(a.get(2).unwrap().width, 1.0);
        assert_eq!(a.torus_regular.unwrap().pages, [Some(page)]);
        assert_eq!(textures.active.len(), 2);

        // The GPU has seen A. B may be replaced again before it gets a frame.
        let mut uploaded: HashMap<_, _> = textures.active.iter().map(|(k, (slot, _))| (k.clone(), *slot)).collect();
        let b = textures.load(&mut scene(&[("note", png(3)), ("renamed", png(2))]), &mut next);
        assert_eq!(b.get(0).unwrap().width, 3.0);
        assert_eq!(b.get(1), Some(page));
        let c = textures.load(&mut scene(&[("note", png(4)), ("page", png(2))]), &mut next);
        assert_eq!(c.get(0).unwrap().slot, note.slot);
        let mut retired = Vec::new();
        textures.retire(&mut uploaded, |slot| retired.push(slot));
        assert_eq!(retired, [note.slot]);
        assert_eq!(uploaded, HashMap::from([(key(&png(2)), page.slot)]));

        // Keep one shared file while many distinct skins come and go.
        for width in 5..60 {
            textures.load(&mut scene(&[("note", png(width)), ("page", png(2))]), &mut next);
            assert_eq!(textures.active.len(), 2);
            assert_eq!(next, 13);
        }
        textures.load(&mut scene(&[]), &mut next);
        assert!(textures.active.is_empty());
        textures.retire(&mut uploaded, |_| {});
        assert!(uploaded.is_empty());
    }

    #[test]
    fn lazer_scene_markers_survive_a_hot_return_to_the_same_skin() {
        let mut textures = LazerTextures::default();
        let mut next = 2;
        let k = key(&png(7));
        textures.load(&mut scene(&[("note", png(7))]), &mut next);
        let original = Arc::clone(&textures.active[&k].1);
        textures.load(&mut scene(&[("note", png(8))]), &mut next);
        let a = textures.load(&mut scene(&[("changed", png(9)), ("note", marker(&k))]), &mut next);
        assert_eq!(a.get(1).unwrap().width, 7.0);
        assert!(Arc::ptr_eq(&original, &textures.active[&k].1));
    }
}
