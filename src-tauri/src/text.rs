//! Scene text (select, gameplay leaderboard, results): laid out the way
//! stable's pText does it through GDI+ (`SceneFont::stable_text`), in the
//! family the user picked (system font or an imported one such as stable's
//! Aller — never bundled) plus Microsoft YaHei for CJK.
//!
//! fontdue (MIT) rasterizes and ttf-parser (MIT/Apache) reads the GDI
//! metrics; output is premultiplied RGBA8 for the GPU dynamic-texture path.
//! Layout is plain left-to-right with no shaping (stable's own UI text is
//! unshaped too). `rasterize` / `rasterize_line` remain for the few texts
//! that stand in for stable's built-in images (no stable layout to match).

use std::sync::Arc;

/// Pixels covering `virtual_px` at the render scale, rounded up (the slack
/// keeps 4/3 of a multiple of three whole).
pub fn raster_size(virtual_px: u32, scale: f32) -> u32 {
    (virtual_px as f32 * scale - 1e-3).ceil().max(1.0) as u32
}

/// One parsed face plus the GDI metrics stable's text layout uses: OS/2
/// win ascent/descent (GDI+ cell ascent/descent) and the hhea line gap
/// (GDI+ line spacing = ascent + descent + gap), in font units.
pub struct Face {
    font: fontdue::Font,
    ascent: f32,
    descent: f32,
    line_gap: f32,
    units_per_em: f32,
}

impl Face {
    /// Parse a face, shared by every session in the preview: fontdue
    /// outlines every glyph up front, which takes seconds for Microsoft
    /// YaHei, so the preview keeps parsed faces by content and the native
    /// side may send a cache marker in place of the bytes (`content_cache`).
    fn parse(bytes: &[u8]) -> Option<Arc<Face>> {
        #[cfg(target_arch = "wasm32")]
        {
            use crate::content_cache::{self, preview};
            if let Some(key) = content_cache::marker_key(bytes) {
                return preview::face(key);
            }
            if bytes.is_empty() {
                return None;
            }
            let key = content_cache::key(bytes);
            if let Some(face) = preview::face(&key) {
                return Some(face);
            }
            let face = Arc::new(Self::parse_uncached(bytes)?);
            preview::store_face(key, Arc::clone(&face));
            Some(face)
        }
        #[cfg(not(target_arch = "wasm32"))]
        Self::parse_uncached(bytes).map(Arc::new)
    }

    fn parse_uncached(bytes: &[u8]) -> Option<Face> {
        let metrics = ttf_parser::Face::parse(bytes, 0).ok()?;
        let (ascent, descent) = match metrics.tables().os2 {
            Some(os2) if os2.windows_ascender() > 0 => (os2.windows_ascender() as f32, -(os2.windows_descender() as f32)),
            _ => (metrics.ascender() as f32, -(metrics.descender() as f32)),
        };
        let line_gap = metrics.tables().hhea.line_gap as f32;
        let units_per_em = metrics.units_per_em() as f32;
        let font = fontdue::Font::from_bytes(bytes.to_vec(), fontdue::FontSettings { scale: 40.0, ..Default::default() }).ok()?;
        Some(Face { font, ascent, descent, line_gap, units_per_em })
    }

    fn has(&self, ch: char) -> bool {
        self.font.lookup_glyph_index(ch) != 0
    }
}

/// The scene font set: the chosen family's Regular face plus its optional
/// Light and Bold faces, and the CJK face (stable's zh-CHS client: Microsoft
/// YaHei for any string containing CJK).
pub struct SceneFont {
    main: Arc<Face>,
    cjk: Option<Arc<Face>>,
    /// Bold face; bold text falls back to a synthetic smear when absent,
    /// and always for CJK.
    bold: Option<Arc<Face>>,
    /// Light face ("<family> Light", stable's default "Aller Light"); absent
    /// → the regular face.
    light: Option<Arc<Face>>,
    /// Family name: stable swaps digits for Aller's proportional ones when
    /// the font name starts with "Aller".
    family: String,
}

/// stable's text decorations, baked under the white glyphs (stable 实机
/// 行为): `Shadow` = two copies black α100 at (−1, +1) and (+1, +1);
/// `Outline` = four copies (20, 20, 20) α160 at (±1, ±1). The offset is
/// clamp(pt / 14, 0.5, 1) px, which is 1 px for every leaderboard size at
/// 1080p.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Effect {
    Shadow,
    Outline,
}

/// stable's CJK test (CJK unified ideographs, extension A/B, compatibility
/// ideographs): a zh-CHS client draws any string containing one wholly in
/// Microsoft YaHei, Latin and digits included (stable 实机行为).
fn is_cjk_ideograph(ch: char) -> bool {
    matches!(ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DFF | 0x20000..=0x2A6DF | 0xF900..=0xFAFF | 0x2F800..=0x2FA1F)
}

impl SceneFont {
    /// Parse font bytes; `None` = undecodable (texts degrade to absent,
    /// same policy as missing skin elements).
    pub fn parse(bytes: &[u8]) -> Option<SceneFont> {
        Some(SceneFont { main: Face::parse(bytes)?, cjk: None, bold: None, light: None, family: String::new() })
    }

    /// The scene font set from a session byte map (`__font_regular__`,
    /// `__font_cjk__`, `__font_bold__`, `__font_light__`, `__font_family__`).
    pub fn from_images(images: &std::collections::HashMap<String, Vec<u8>>) -> Option<SceneFont> {
        let bytes = |key: &str| images.get(key).map(Vec::as_slice).unwrap_or(&[]);
        Some(
            SceneFont::parse(images.get("__font_regular__")?)?
                .with_cjk(bytes("__font_cjk__"))
                .with_bold(bytes("__font_bold__"))
                .with_light(bytes("__font_light__"))
                .with_family(std::str::from_utf8(bytes("__font_family__")).unwrap_or("")),
        )
    }

    /// Attach the light face (parsed from `__font_light__` bytes).
    pub fn with_light(mut self, bytes: &[u8]) -> Self {
        self.light = Face::parse(bytes);
        self
    }

    /// Attach the bold face (parsed from `__font_bold__` bytes).
    pub fn with_bold(mut self, bytes: &[u8]) -> Self {
        self.bold = Face::parse(bytes);
        self
    }

    /// Attach the CJK face (parsed from `__font_cjk__` bytes).
    pub fn with_cjk(mut self, bytes: &[u8]) -> Self {
        self.cjk = Face::parse(bytes);
        self
    }

    /// The family name (`__font_family__`).
    pub fn with_family(mut self, name: &str) -> Self {
        self.family = name.to_string();
        self
    }

    /// `whole_cjk` = the string contains a CJK ideograph, so every glyph
    /// comes from the CJK face.
    fn pick(&self, ch: char, whole_cjk: bool, light: bool) -> &fontdue::Font {
        match (&self.cjk, whole_cjk || !ch.is_ascii()) {
            (Some(cjk), true) => &cjk.font,
            _ => &self.light.as_ref().filter(|_| light).unwrap_or(&self.main).font,
        }
    }

    /// Rasterize one line at `px` size (pixel height of the em box).
    /// Returns `(w, h, premultiplied white RGBA)`, or `None` for empty
    /// text. `scale` rasterises the same layout that much larger: `w`×`h`
    /// stay the unscaled size and the RGBA is [`raster_size`] of each.
    pub fn rasterize(&self, text: &str, px: f32, scale: f32) -> Option<(u32, u32, Vec<u8>)> {
        let px = px.round().max(4.0);
        let line_metrics = self.main.font.horizontal_line_metrics(px);
        let ascent = line_metrics.map_or(px * 0.8, |m| m.ascent);
        let descent = line_metrics.map_or(px * 0.2, |m| -m.descent);
        self.raster(text, px, ascent, descent, false, false, scale)
    }

    /// Baseline-anchored line for the song-select scene: the bitmap top is
    /// exactly `px` (one em) above the baseline, so a caller places it with
    /// `top = baseline − px` without knowing the font's metrics.
    pub fn rasterize_line(&self, text: &str, px: f32, bold: bool, scale: f32) -> Option<(u32, u32, Vec<u8>)> {
        let px = px.round().max(4.0);
        self.raster(text, px, px, px * 0.3, bold, false, scale)
    }

    fn raster(
        &self,
        text: &str,
        px: f32,
        ascent: f32,
        descent: f32,
        bold: bool,
        light: bool,
        scale: f32,
    ) -> Option<(u32, u32, Vec<u8>)> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let whole_cjk = self.cjk.is_some() && text.chars().any(is_cjk_ideograph);
        // Synthetic bold: each glyph is stamped again `smear` px to the right.
        let smear = |real_bold: bool| if bold && !real_bold { (px / 24.0).round().max(1.0) as i32 } else { 0 };

        // Pass 1: glyph rasters + total advance width (laid out at `px`).
        let mut glyphs: Vec<(fontdue::Metrics, fontdue::Metrics, Vec<u8>, i32)> = Vec::new();
        let mut width = 0.0f32;
        for ch in text.chars() {
            let real_bold = bold && ch.is_ascii() && !whole_cjk && self.bold.is_some();
            let font = if real_bold { &self.bold.as_ref().unwrap().font } else { self.pick(ch, whole_cjk, light) };
            let metrics = font.metrics(ch, px);
            let (drawn, bitmap) = font.rasterize(ch, px * scale);
            let extra = smear(real_bold);
            width += metrics.advance_width + extra as f32;
            glyphs.push((metrics, drawn, bitmap, extra));
        }
        let width = width.ceil().max(1.0) as u32;
        let height = (ascent + descent).ceil().max(1.0) as u32;

        // Pass 2: blit with premultiply (fontdue alpha is coverage).
        let (out_w, out_h) = (raster_size(width, scale), raster_size(height, scale));
        let mut out = vec![0u8; (out_w * out_h * 4) as usize];
        let mut pen_x = 0.0f32;
        for (layout, metrics, bitmap, extra) in glyphs {
            let x = pen_x.round() as i32 + layout.xmin;
            let y = (ascent - layout.ymin as f32) as i32 - layout.height as i32;
            let gx = scaled_origin(x as f32, layout.xmin, metrics.xmin, scale);
            let gy = scaled_origin(y as f32, top(&layout), top(&metrics), scale);
            pen_x += layout.advance_width + extra as f32;
            let extra = (extra as f32 * scale).round() as i32;
            for by in 0..metrics.height as i32 {
                for bx in 0..metrics.width as i32 {
                    let a = bitmap[(by * metrics.width as i32 + bx) as usize];
                    if a == 0 {
                        continue;
                    }
                    for dx in 0..=extra {
                        let px_x = gx + bx + dx;
                        let px_y = gy + by;
                        if px_x < 0 || px_y < 0 || px_x >= out_w as i32 || px_y >= out_h as i32 {
                            continue;
                        }
                        let di = ((px_y * out_w as i32 + px_x) * 4) as usize;
                        // The smear keeps the strongest coverage; plain
                        // text keeps the old last-glyph-wins blit.
                        if extra > 0 && out[di + 3] >= a {
                            continue;
                        }
                        // White glyphs; tint happens at draw time. Premultiply.
                        let af = a as f32 / 255.0f32;
                        let v = (255.0f32 * af).round() as u8;
                        out[di] = v;
                        out[di + 1] = v;
                        out[di + 2] = v;
                        out[di + 3] = a;
                    }
                }
            }
        }
        Some((width, height, out))
    }
}

/// A glyph bitmap's top edge above the baseline, negated (y grows down).
fn top(metrics: &fontdue::Metrics) -> i32 {
    -(metrics.ymin + metrics.height as i32)
}

/// Where a glyph rasterised `scale` times larger goes, along one axis:
/// `placed` is its bitmap edge in the unscaled layout, `bearing` and
/// `scaled_bearing` that edge's distance from the pen or baseline at both
/// sizes. The pen and baseline scale; at 1 this is `placed` rounded.
fn scaled_origin(placed: f32, bearing: i32, scaled_bearing: i32, scale: f32) -> i32 {
    (placed.round() * scale + (scaled_bearing as f32 - bearing as f32 * scale)).round() as i32
}

/// GDI+ DrawString's default layout spaces glyphs this much wider than
/// their design advance, for every font and size (measured against GDI+
/// with Aller, Aller Light, Segoe UI and Microsoft YaHei, 9–31 pt).
pub const GDI_ADVANCE: f32 = 1.0304;

/// GDI+ antialiased strokes come out heavier than fontdue's coverage;
/// coverage^0.7 matches GDI+'s total ink on the same strings (fitted).
pub const GDI_COVERAGE_GAMMA: f32 = 0.7;

/// The small triangles ▴ ▾ of the song-select info line, which neither
/// Segoe UI nor YaHei carries: stable's text falls back to another system
/// font for them. Outline (em units) and 0.5 em advance fitted to a stable
/// screenshot.
fn small_triangle(ch: char, em: f32) -> Option<(fontdue::Metrics, Vec<u8>)> {
    const SAMPLES: usize = 8;
    let up = match ch {
        '▴' => true,
        '▾' => false,
        _ => return None,
    };
    let sink = if up { 0.0 } else { 0.047 };
    let [left, bottom, right, top] = [0.0625, 0.219 - sink, 0.4415, 0.574 - sink].map(|v| v * em);
    let (xmin, ymin) = (left.floor() as i32, bottom.floor() as i32);
    let (width, height) = ((right.ceil() as i32 - xmin) as usize, (top.ceil() as i32 - ymin) as usize);
    let mut coverage = vec![0u8; width * height];
    for (i, out) in coverage.iter_mut().enumerate() {
        let hits = (0..SAMPLES * SAMPLES).filter(|s| {
            let x = xmin as f32 + (i % width) as f32 + ((s % SAMPLES) as f32 + 0.5) / SAMPLES as f32;
            let y = (ymin + height as i32) as f32 - (i / width) as f32 - ((s / SAMPLES) as f32 + 0.5) / SAMPLES as f32;
            let rise = (y - bottom) / (top - bottom);
            let half = (right - left) / 2.0 * if up { 1.0 - rise } else { rise };
            (0.0..=1.0).contains(&rise) && (x - (left + right) / 2.0).abs() <= half
        }).count();
        *out = (hits * 255 / (SAMPLES * SAMPLES)) as u8;
    }
    Some((fontdue::Metrics { xmin, ymin, width, height, advance_width: 0.5 * em, ..Default::default() }, coverage))
}

/// How stable lays out one text element (its pText settings).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    /// pText size: points on a 768-line screen (em = size × 4/3 × H/768).
    pub size: f32,
    pub bold: bool,
    /// The element names the regular face instead of stable's default
    /// "Aller Light" (which itself drops to regular below 20 pt).
    pub regular: bool,
    pub effect: Option<Effect>,
    /// A bounded box this wide (480 units), drawn one word per line — how
    /// the zh client shows bounded pTexts (leaderboard accuracy column,
    /// user panel stats; stable 实机行为).
    pub word_lines: Option<f32>,
    /// The box's fixed height (480 units) when stable gives one.
    pub box_height: Option<f32>,
    /// Lines right-aligned inside the bounded box (StringAlignment.Far).
    pub far: bool,
}

impl TextStyle {
    pub const fn new(size: f32) -> Self {
        TextStyle { size, bold: false, regular: false, effect: None, word_lines: None, box_height: None, far: false }
    }
    pub const fn shadow(mut self) -> Self {
        self.effect = Some(Effect::Shadow);
        self
    }
    pub const fn outline(mut self) -> Self {
        self.effect = Some(Effect::Outline);
        self
    }
    pub const fn bold(mut self) -> Self {
        self.bold = true;
        self
    }
    pub const fn regular(mut self) -> Self {
        self.regular = true;
        self
    }
    pub const fn word_lines(mut self, width: f32) -> Self {
        self.word_lines = Some(width);
        self
    }
    pub const fn box_height(mut self, height: f32) -> Self {
        self.box_height = Some(height);
        self
    }
    pub const fn far(mut self) -> Self {
        self.far = true;
        self
    }
}

/// A text texture laid out like stable's GDI+ DrawString: `w`×`h` is the
/// measured box stable allocates; sprites anchor to it with stable's origin.
pub struct TextImage {
    pub w: u32,
    pub h: u32,
    /// Premultiplied RGBA8, white glyphs over the baked decoration,
    /// [`raster_size`] of `w` and `h` at the scale asked for.
    pub rgba: Vec<u8>,
}

impl SceneFont {
    /// stable's text texture for `text` on a `screen_h`-line screen (stable
    /// 实机行为; the layout is checked against GDI+ itself):
    /// - em = size × 4/3 × H/768 px; the Light face only from 20 pt up; any
    ///   CJK ideograph puts the whole string in the CJK face; Aller's
    ///   proportional digits (U+F83C..) replace 0–9 when the family is Aller.
    /// - Box width = advance (trailing spaces excluded) + em/3 (em/6 each
    ///   side); height = win ascent + win descent + em/8 (+ the line gap
    ///   when Aller digits were swapped in), plus a line spacing (ascent +
    ///   descent + line gap) per extra line; the texture is the box + 1 px
    ///   rounded down. Baseline = win ascent.
    /// - GDI+'s default (non-typographic) layout spaces glyphs
    ///   [`GDI_ADVANCE`] times their design advance and snaps each pen
    ///   position to a whole pixel.
    /// - Shadow / outline copies sit at ±clamp(pt/14, 0.5, 1) px.
    ///
    /// `scale` draws that same layout (face, pen positions, box, decoration
    /// offsets) `scale` times larger, so a larger render matches the preview.
    pub fn stable_text(&self, text: &str, style: &TextStyle, screen_h: f32, scale: f32) -> Option<TextImage> {
        if text.trim().is_empty() && style.word_lines.is_none() {
            return None;
        }
        let pt = style.size * screen_h / 768.0;
        let em = pt * 4.0 / 3.0;
        let whole_cjk = self.cjk.is_some() && text.chars().any(is_cjk_ideograph);
        let (face, smear) = if whole_cjk {
            (self.cjk.as_ref().unwrap(), style.bold)
        } else if style.bold {
            self.bold.as_ref().map_or((&self.main, true), |bold| (bold, false))
        } else if !style.regular && pt >= 20.0 {
            (self.light.as_ref().unwrap_or(&self.main), false)
        } else {
            (&self.main, false)
        };
        let aller_digits = !whole_cjk && self.family.starts_with("Aller");
        let glyph = |ch: char| -> (&fontdue::Font, char) {
            if !ch.is_ascii() && !face.has(ch) {
                if let Some(cjk) = self.cjk.as_ref().filter(|c| c.has(ch)) {
                    return (&cjk.font, ch);
                }
            }
            if aller_digits && ch.is_ascii_digit() {
                let alt = char::from_u32(ch as u32 + 63500).unwrap();
                if face.has(alt) {
                    return (&face.font, alt);
                }
            }
            (&face.font, ch)
        };
        let drawn = |ch: char| {
            let missing = !face.has(ch) && !self.cjk.as_ref().is_some_and(|c| c.has(ch));
            missing.then(|| small_triangle(ch, em)).flatten()
        };
        let smear_px = if smear { (em / 24.0).round().max(1.0) } else { 0.0 };
        let advance = |line: &str| -> f32 {
            line.trim_end_matches(' ').chars()
                .map(|ch| {
                    let (font, alt) = glyph(ch);
                    let metrics = drawn(ch).map_or_else(|| font.metrics(alt, em), |(metrics, _)| metrics);
                    metrics.advance_width * GDI_ADVANCE + smear_px
                })
                .sum()
        };
        let lines: Vec<&str> = match style.word_lines {
            Some(_) => text.split(' ').collect(),
            None => vec![text],
        };
        let unit = em / face.units_per_em;
        let ascent = face.ascent * unit;
        let cell = (face.ascent + face.descent) * unit;
        let spacing = (face.ascent + face.descent + face.line_gap) * unit;
        let pad = em / 6.0;
        let box_w = match style.word_lines {
            Some(width) => (width * screen_h / 480.0).floor(),
            None => (advance(text) + 2.0 * pad + 1.0).floor(),
        };
        // GDI+ measures strings holding Aller's swapped digits with the line
        // gap included (measured), others with ascent + descent only.
        let swapped = aller_digits && text.chars().any(|ch| ch.is_ascii_digit() && glyph(ch).1 != ch);
        let first = if swapped { spacing } else { cell };
        let box_h = match style.box_height {
            Some(height) => (height * screen_h / 480.0).floor(),
            None => (first + em / 8.0 + spacing * (lines.len() - 1) as f32 + 1.0).floor(),
        };
        let (w, h) = (box_w.max(1.0) as u32, box_h.max(1.0) as u32);

        // Glyph placements: (left x, top y) in the layout, both bitmap
        // metrics (layout size and drawn size) and the drawn coverage.
        let mut placed = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let mut pen = if style.far { box_w - pad - advance(line) } else { pad };
            let baseline = ascent + spacing * i as f32;
            for ch in line.chars() {
                let (font, alt) = glyph(ch);
                let (layout, (metrics, bitmap)) = match drawn(ch) {
                    Some((layout, _)) => (layout, small_triangle(ch, em * scale).expect("a drawn triangle")),
                    None => (font.metrics(alt, em), font.rasterize(alt, em * scale)),
                };
                let x = pen.round() + layout.xmin as f32;
                let y = baseline - layout.ymin as f32 - layout.height as f32;
                pen += layout.advance_width * GDI_ADVANCE + smear_px;
                placed.push((x, y, layout, metrics, bitmap));
            }
        }
        let offset = (pt / 14.0).clamp(0.5, 1.0);
        let layers: Vec<(f32, f32, f32, f32)> = match style.effect {
            None => vec![],
            Some(Effect::Shadow) => vec![(-offset, offset, 0.0, 100.0 / 255.0), (offset, offset, 0.0, 100.0 / 255.0)],
            Some(Effect::Outline) => [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)].iter()
                .map(|&(sx, sy)| (sx * offset, sy * offset, 20.0 / 255.0, 160.0 / 255.0))
                .collect(),
        };
        let (out_w, out_h) = (raster_size(w, scale), raster_size(h, scale));
        let mut acc = vec![[0.0_f32; 2]; (out_w * out_h) as usize]; // (grey premultiplied, alpha)
        let smear_steps = (smear_px * scale).round() as i32;
        for (dx, dy, grey, alpha) in layers.into_iter().chain(std::iter::once((0.0, 0.0, 1.0, 1.0))) {
            let mut layer = vec![0.0_f32; (out_w * out_h) as usize];
            for (x, y, layout, metrics, bitmap) in &placed {
                let gx = scaled_origin(x + dx, layout.xmin, metrics.xmin, scale);
                let gy = scaled_origin(y + dy, top(layout), top(metrics), scale);
                for by in 0..metrics.height as i32 {
                    for bx in 0..metrics.width as i32 {
                        let c = bitmap[(by * metrics.width as i32 + bx) as usize] as f32 / 255.0;
                        if c == 0.0 {
                            continue;
                        }
                        let c = c.powf(GDI_COVERAGE_GAMMA);
                        for step in 0..=smear_steps {
                            let (px, py) = (gx + bx + step, gy + by);
                            if px < 0 || py < 0 || px >= out_w as i32 || py >= out_h as i32 {
                                continue;
                            }
                            let slot = &mut layer[(py * out_w as i32 + px) as usize];
                            *slot = slot.max(c);
                        }
                    }
                }
            }
            for (slot, c) in acc.iter_mut().zip(layer) {
                let a = alpha * c;
                *slot = [grey * a + slot[0] * (1.0 - a), a + slot[1] * (1.0 - a)];
            }
        }
        let rgba = acc.iter().flat_map(|&[g, a]| {
            let g = (g * 255.0).round() as u8;
            [g, g, g, (a * 255.0).round() as u8]
        }).collect();
        Some(TextImage { w, h, rgba })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_triangles_point_up_and_down() {
        let em = 20.0;
        let rows = |ch: char| -> Vec<u32> {
            let (m, bitmap) = small_triangle(ch, em).unwrap();
            assert_eq!((m.width, m.height, m.advance_width), (8, 8, 10.0));
            bitmap.chunks(m.width).map(|row| row.iter().map(|&c| u32::from(c)).sum()).collect()
        };
        let (up, down) = (rows('▴'), rows('▾'));
        assert!(up[1] < up[4] && up[4] < up[6], "widens downwards: {up:?}");
        assert!(down[1] > down[4] && down[4] > down[6], "narrows downwards: {down:?}");
        assert!(small_triangle('8', em).is_none());
    }

    #[test]
    fn stable_box_follows_gdi_layout() {
        let Ok(bytes) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") else { return };
        let font = SceneFont::parse(&bytes).unwrap().with_family("Segoe UI");
        // 12 pt on 1080 lines: em = 22.5 px; Segoe UI win ascent+descent =
        // 2724/2048 em → box = floor(29.93 + 2.81 + 1) = 33.
        let one = font.stable_text("Ab", &TextStyle::new(12.0), 1080.0, 1.0).unwrap();
        assert_eq!(one.h, 33);
        // Word-per-line box: three lines, fixed width 100 × 1080/480.
        let lines = font.stable_text(" 99.16% -", &TextStyle::new(12.0).word_lines(100.0).far(), 1080.0, 1.0).unwrap();
        assert_eq!(lines.w, 225);
        assert_eq!(lines.h, (29.927 + 2.0 * 29.927 + 2.8125 + 1.0_f32).floor() as u32);
        // Width: Σ advance × 1.0304 + em/3, floor(+1).
        let face = ttf_parser::Face::parse(&bytes, 0).unwrap();
        let adv: f32 = "Ab".chars().map(|c| face.glyph_hor_advance(face.glyph_index(c).unwrap()).unwrap() as f32).sum();
        let expect = (adv / 2048.0 * 22.5 * GDI_ADVANCE + 22.5 / 3.0 + 1.0).floor() as u32;
        assert!(one.w.abs_diff(expect) <= 1, "{} vs {expect}", one.w);
        assert!(font.stable_text("  ", &TextStyle::new(12.0), 1080.0, 1.0).is_none());
    }

    #[test]
    fn scaled_text_keeps_the_unscaled_box_and_ink() {
        let Ok(bytes) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") else { return };
        let font = SceneFont::parse(&bytes).unwrap().with_family("Segoe UI");
        // Ink bounds in unscaled px: left, top, right, bottom.
        let ink = |rgba: &[u8], width: u32, scale: f32| {
            let lit = rgba.chunks_exact(4).enumerate().filter(|(_, px)| px[3] > 64);
            let [mut l, mut t, mut r, mut b] = [u32::MAX, u32::MAX, 0, 0];
            for (i, _) in lit {
                let (x, y) = (i as u32 % width, i as u32 / width);
                (l, t, r, b) = (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1));
            }
            [l, t, r, b].map(|v| v as f32 / scale)
        };
        let check = |one: (u32, u32, Vec<u8>), big: (u32, u32, Vec<u8>), scale: f32| {
            assert_eq!((big.0, big.1), (one.0, one.1), "the virtual size stays");
            let (w, h) = (raster_size(one.0, scale), raster_size(one.1, scale));
            assert_eq!(big.2.len(), (w * h * 4) as usize);
            let (a, b) = (ink(&one.2, one.0, 1.0), ink(&big.2, w, scale));
            assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1.0), "{scale}: {a:?} vs {b:?}");
        };
        for scale in [4.0 / 3.0, 2.0] {
            for style in [TextStyle::new(16.0).shadow(), TextStyle::new(10.0).outline().word_lines(100.0).far()] {
                let text = |scale| {
                    let image = font.stable_text("Ab 99.16% ▴", &style, 1080.0, scale).unwrap();
                    (image.w, image.h, image.rgba)
                };
                check(text(1.0), text(scale), scale);
            }
            check(font.rasterize("Ready", 54.0, 1.0).unwrap(), font.rasterize("Ready", 54.0, scale).unwrap(), scale);
            check(
                font.rasterize_line("HD", 31.0, true, 1.0).unwrap(),
                font.rasterize_line("HD", 31.0, true, scale).unwrap(),
                scale,
            );
        }
        assert_eq!((raster_size(3, 4.0 / 3.0), raster_size(1920, 4.0 / 3.0), raster_size(10, 4.0 / 3.0)), (4, 2560, 14));
    }

    #[test]
    fn cjk_test_matches_stable_ranges() {
        assert!("得分：939,368".chars().any(is_cjk_ideograph));
        assert!(!"Player 99.16%".chars().any(is_cjk_ideograph));
        assert!(!"ひらがな".chars().any(is_cjk_ideograph));
    }
}
