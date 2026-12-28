//! Preview allocation sizes, independent of driver residency and row staging.

fn mip_bytes(mut w: u32, mut h: u32, levels: u32, format: wgpu::TextureFormat) -> u64 {
    let bpp = u64::from(format.block_copy_size(None).expect("uploaded textures use uncompressed colour formats"));
    let mut bytes = 0;
    for _ in 0..levels {
        bytes += u64::from(w) * u64::from(h) * bpp;
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
    bytes
}

#[derive(Default)]
pub(super) struct Totals {
    live: u64,
    released: u64,
    peak: u64,
}

impl Totals {
    pub(super) fn upload(&mut self, bytes: u64) {
        self.live += bytes;
    }

    fn retire(&mut self, bytes: u64) {
        self.live -= bytes;
        self.released += bytes;
    }

    pub(super) fn frame(&mut self, other: u64) {
        self.peak = self.peak.max(self.live + other);
    }
}

#[cfg(target_arch = "wasm32")]
use super::{GpuRenderer, SurfaceRenderer, UploadedTexture};

pub(super) fn bytes(texture: &wgpu::Texture) -> u64 {
    mip_bytes(texture.width(), texture.height(), texture.mip_level_count(), texture.format())
}

#[cfg(target_arch = "wasm32")]
impl Totals {
    pub(super) fn release(&mut self, old: &super::Arc<UploadedTexture>) {
        if super::Arc::strong_count(old) == 1 && let Some(texture) = &old.texture {
            self.retire(bytes(texture));
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl GpuRenderer {
    pub(super) fn target_bytes(&self) -> u64 {
        // The blur binding in the slot table aliases one of the two views.
        let bpp = self.format.block_copy_size(None).unwrap_or(4);
        self.layer_targets.iter().map(|t| {
            u64::from(t.size.0) * u64::from(t.size.1) * 2 * u64::from(bpp)
        }).sum()
    }

    pub(super) fn buffer_bytes(&self) -> u64 {
        self.instance_buf.size() + self.quad_buf.size() + self.blur_buf.size()
    }
}

#[cfg(target_arch = "wasm32")]
impl SurfaceRenderer {
    pub(crate) fn snapshot(&self, groups: &super::HashMap<u32, &'static str>) -> serde_json::Value {
        use std::collections::BTreeMap;
        let gpu = &self.gpu;
        let mut categories = BTreeMap::<_, u64>::new();
        let mut textures = Vec::new();
        let mut unused = 0u64;
        // Charge a shared texture to its lowest current slot, deterministically.
        let mut slots: Vec<_> = gpu.textures.iter().collect();
        slots.sort_unstable_by_key(|pair| *pair.0);
        let mut counted = std::collections::HashSet::new();
        for (&slot, upload) in slots {
            let Some(tex) = &upload.texture else { continue };
            if !counted.insert(super::Arc::as_ptr(upload)) { continue; }
            let category = match slot {
                super::SLOT_STATIC | super::SLOT_WHITE => "stage",
                _ => groups.get(&slot).copied().unwrap_or("dynamic"),
            };
            let size = bytes(tex);
            *categories.entry(category).or_default() += size;
            if !upload.drawn.get() {
                unused += size;
            }
            let format = if upload.single_channel { "R8" } else { "RGBA8" };
            textures.push((size, slot, category, tex.width(), tex.height(), tex.mip_level_count(), upload.drawn.get(), format));
        }
        textures.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        categories.insert("blur", gpu.target_bytes());
        categories.insert("buffers", gpu.buffer_bytes());
        let total = categories.values().sum::<u64>();
        let count = textures.len();
        textures.truncate(8);
        serde_json::json!({
            "backend": self.backend, "width": self.config.width, "height": self.config.height,
            "limit": gpu.max_texture_size, "total": total, "groups": categories, "count": count,
            "unused": unused, "peak": gpu.usage.peak, "released": gpu.usage.released, "top": textures
        })
    }
}

#[test]
fn texture_totals_use_actual_mip_extents_and_live_slots_only() {
    use wgpu::TextureFormat::{R8Unorm, Rgba8Unorm};
    assert_eq!(mip_bytes(1920, 1080, 1, Rgba8Unorm), 8_294_400);
    assert_eq!(mip_bytes(5, 3, 3, Rgba8Unorm), (15 + 2 + 1) * 4);
    assert_eq!(mip_bytes(5, 3, 3, R8Unorm), 15 + 2 + 1);
    assert_eq!(mip_bytes(1, 8, 4, Rgba8Unorm), 60);
    let mut stats = Totals::default();
    stats.upload(80);
    stats.frame(12);
    stats.upload(40);
    stats.retire(80);
    stats.frame(20);
    assert_eq!((stats.live, stats.released, stats.peak), (40, 80, 92));
}
