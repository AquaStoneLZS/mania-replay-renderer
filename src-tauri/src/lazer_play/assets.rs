//! The scene's textures and fonts once uploaded: what [`super::spec`]
//! names by file becomes GPU slots with lazer's display sizes.

use super::spec::{FontRef, SceneSpec};
use super::stage::Canvas;
use crate::framework::bmfont::BmFont;
use crate::framework::text::{layout, layout_fonts, TextLayout, TextStyle};
use crate::gpu::quad::{Affine, Quad};
use crate::gpu::SpriteBlend;

/// One uploaded texture and its display size (pixels ÷ `ScaleAdjust`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tex {
    pub slot: u32,
    pub width: f32,
    pub height: f32,
}

/// A glyph store with its uploaded pages.
pub struct Font {
    pub font: BmFont,
    pub pages: Vec<Option<Tex>>,
}

#[derive(Default)]
pub struct Assets {
    pub textures: Vec<Option<Tex>>,
    pub torus_regular: Option<Font>,
    pub torus_semibold: Option<Font>,
    pub torus_bold: Option<Font>,
    pub venera_bold: Option<Font>,
    pub awesome_solid: Option<Font>,
    /// `Fonts.text`: the stores lazer's text lookups walk, in order.
    pub text: Vec<(String, Font)>,
}

impl Assets {
    /// Uploads the spec's files through `upload` (file name and bytes →
    /// slot, pixel width, pixel height; `None` when they do not decode)
    /// and drops the bytes from the spec.
    pub fn load(spec: &mut SceneSpec, upload: &mut dyn FnMut(&str, &[u8]) -> Option<(u32, u32, u32)>) -> Assets {
        let files = std::mem::take(&mut spec.files);
        let mut uploaded = std::collections::HashMap::new();
        let mut get = |file: &str| -> Option<(u32, u32, u32)> {
            *uploaded.entry(file.to_string()).or_insert_with(|| files.get(file).and_then(|bytes| upload(file, bytes)))
        };
        let textures: Vec<Option<Tex>> = spec
            .textures
            .iter()
            .map(|t| {
                get(&t.file).map(|(slot, w, h)| Tex { slot, width: w as f32 / t.scale, height: h as f32 / t.scale })
            })
            .collect();
        let font = |f: &Option<FontRef>| -> Option<Font> {
            let f = f.as_ref()?;
            let font = BmFont::parse(files.get(&f.file)?).ok()?;
            let pages = f.pages.iter().map(|p| p.and_then(|i| textures.get(i).copied().flatten())).collect();
            Some(Font { font, pages })
        };
        Assets {
            torus_regular: font(&spec.fonts.torus_regular),
            torus_semibold: font(&spec.fonts.torus_semibold),
            torus_bold: font(&spec.fonts.torus_bold),
            venera_bold: font(&spec.fonts.venera_bold),
            awesome_solid: font(&spec.fonts.awesome_solid),
            text: spec.fonts.text.iter().filter_map(|(name, f)| Some((name.clone(), font(&Some(f.clone()))?))).collect(),
            textures,
        }
    }

    pub fn get(&self, index: usize) -> Option<Tex> {
        self.textures.get(index).copied().flatten()
    }
}

impl Canvas<'_> {
    /// A `Sprite` over the local rect `r` (x, y, w, h).
    pub fn sprite(&mut self, to_screen: Affine, r: [f32; 4], tex: Tex, colour: [f32; 4], blend: SpriteBlend) {
        let q = Quad::new(tex.slot, to_screen.compose(&Affine::rect(r[0], r[1], r[2], r[3]))).colour(colour);
        self.push(Quad { blend, ..q });
    }

    /// The same with a source uv rect (u0, v0, u1, v1).
    pub fn sprite_uv(&mut self, to_screen: Affine, r: [f32; 4], tex: Tex, uv: [f32; 4], colour: [f32; 4], blend: SpriteBlend) {
        let q = Quad::new(tex.slot, to_screen.compose(&Affine::rect(r[0], r[1], r[2], r[3]))).colour(colour);
        self.push(Quad { blend, uv, ..q });
    }
}

/// Lays `text` out and draws its glyphs; `to_screen` maps text space (the
/// line's top-left at the origin, y down) to screen px. Returns the layout
/// for callers that position by its bounds.
pub fn draw_text(
    canvas: &mut Canvas<'_>,
    font: &Font,
    to_screen: Affine,
    text: &str,
    style: TextStyle,
    colour: [f32; 4],
    blend: SpriteBlend,
) -> TextLayout {
    let placed = layout(&font.font, text, style);
    for g in &placed.glyphs {
        let Some(Some(page)) = font.pages.get(usize::from(g.page)) else { continue };
        if g.dst[2] <= 0.0 || g.dst[3] <= 0.0 {
            continue;
        }
        // Glyph rects are page pixels; pages may be smaller than the
        // font's declared page size (lazer's are trimmed PNGs).
        let (pw, ph) = (page.width, page.height);
        let [x, y, w, h] = g.src.map(f32::from);
        canvas.sprite_uv(to_screen, g.dst, *page, [x / pw, y / ph, (x + w) / pw, (y + h) / ph], colour, blend);
    }
    placed
}

/// Text bounds without drawing.
pub fn measure(font: &Font, text: &str, style: TextStyle) -> [f32; 2] {
    layout(&font.font, text, style).bounds
}

/// A lazer `FontUsage`: `OsuFont.GetFont(typeface, weight)` as
/// `Family-Weight` (`FontUsage.FontName`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontUsage {
    pub family: &'static str,
    pub weight: &'static str,
}

impl FontUsage {
    pub const fn torus(weight: &'static str) -> Self {
        FontUsage { family: "Torus", weight }
    }

    fn name(&self) -> String {
        format!("{}-{}", self.family, self.weight)
    }
}

impl Assets {
    /// Lays out `text` in `usage` over [`Assets::text`], falling back as
    /// lazer's `FontStore` does.
    pub fn layout_text(&self, usage: FontUsage, text: &str, style: TextStyle) -> TextLayout {
        let fonts: Vec<_> = self.text.iter().map(|(name, f)| (name.as_str(), &f.font)).collect();
        layout_fonts(&fonts, &usage.name(), usage.family, text, style)
    }

    /// Draws text laid out by [`Assets::layout_text`].
    pub fn draw_lazer_text(
        &self, canvas: &mut Canvas<'_>, usage: FontUsage, to_screen: Affine, text: &str, style: TextStyle,
        colour: [f32; 4], blend: SpriteBlend,
    ) -> TextLayout {
        let placed = self.layout_text(usage, text, style);
        for g in &placed.glyphs {
            let Some(Some(page)) = self.text.get(g.font).and_then(|(_, f)| f.pages.get(usize::from(g.page))) else { continue };
            if g.dst[2] <= 0.0 || g.dst[3] <= 0.0 {
                continue;
            }
            let (pw, ph) = (page.width, page.height);
            let [x, y, w, h] = g.src.map(f32::from);
            canvas.sprite_uv(to_screen, g.dst, *page, [x / pw, y / ph, (x + w) / pw, (y + h) / ph], colour, blend);
        }
        placed
    }
}

/// Lazer source: osu.Game/Graphics/Sprites/OsuSpriteText.cs and
/// osu.Framework/Graphics/Sprites/SpriteText.cs (default shadow).
pub(crate) fn draw_osu_text(
    canvas: &mut Canvas<'_>, font: &Font, to_screen: Affine,
    text: &str, style: TextStyle, colour: [f32; 4],
) {
    let offset = Affine::rect(0.0, 0.06 * style.size, 1.0, 1.0);
    draw_text(canvas, font, to_screen.compose(&offset), text, style,
        [0.0, 0.0, 0.0, 0.2 * colour[3]], SpriteBlend::Normal);
    draw_text(canvas, font, to_screen, text, style, colour, SpriteBlend::Normal);
}
