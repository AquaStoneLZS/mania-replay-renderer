//! Single-line text layout, ported from osu-framework (MIT)
//! `osu.Framework/Text/TextBuilder.cs` (`AddCharacter`) with
//! `TextBuilderGlyph.cs` and `TexturedCharacterGlyph.cs` for the metrics,
//! as `SpriteText` uses it by default (`UseFullGlyphHeight`: the line is as
//! tall as the font size). Glyphs come from a list of fonts in the
//! `FontStore` order (`osu.Framework/IO/Stores/FontStore.cs`, `Get`): the
//! requested font, then the same weight of any family, then any font
//! (`TextBuilder.getTexturedGlyph`); glyphs of different baselines are
//! aligned on the line's lowest one.

use super::bmfont::{BmFont, Glyph};

/// lazer's `FontStore` scale adjustment: glyph px are per 100 font size
/// (`osu.Framework/IO/Stores/FontStore.cs`, `scaleAdjust = 100`).
const SCALE_ADJUST: f32 = 100.0;

/// The fallback for a character the font lacks (`TextBuilder`).
const FALLBACK: char = '?';

/// Width reference of fixed-width text (`TextBuilder`).
const FIXED_WIDTH_REFERENCE: char = 'm';

#[derive(Clone, Copy, Debug, Default)]
pub struct TextStyle<'a> {
    /// Font size (the line height).
    pub size: f32,
    /// Extra horizontal space between characters.
    pub spacing: f32,
    /// Fixed-width digits and letters (`FontUsage.FixedWidth`), except the
    /// listed characters (`SpriteText.FixedWidthExcludeCharacters`).
    pub fixed_width: Option<&'a [char]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    pub ch: char,
    /// The index of the font the glyph came from.
    pub font: usize,
    pub page: u8,
    /// Source rectangle on the page, px: x, y, w, h.
    pub src: [u16; 4],
    /// Draw rectangle in text space: x, y, w, h (y down from the line top).
    pub dst: [f32; 4],
}

#[derive(Debug, Default, PartialEq)]
pub struct TextLayout {
    pub glyphs: Vec<PlacedGlyph>,
    /// Width and height of the text (`TextBuilder.Bounds`).
    pub bounds: [f32; 2],
}

pub fn layout(font: &BmFont, text: &str, style: TextStyle) -> TextLayout {
    layout_fonts(&[("", font)], "", "", text, style)
}

/// A font of a `FontStore` with its `FontName` (`Torus-SemiBold`).
pub type NamedFont<'a> = (&'a str, &'a BmFont);

/// The glyph `TextBuilder` takes for `ch`: by the requested `FontName`,
/// then `FontNameNoFamily` (`-SemiBold`), then any font, in store order.
pub fn find_glyph<'a>(fonts: &[NamedFont<'a>], name: &str, family: &str, ch: char) -> Option<(usize, &'a Glyph)> {
    let no_family = name.strip_prefix(family).unwrap_or(name);
    [name, no_family, ""].into_iter().find_map(|wanted| {
        fonts.iter().enumerate().find_map(|(i, (font_name, font))| {
            font_name.ends_with(wanted).then(|| font.glyph(ch).map(|g| (i, g))).flatten()
        })
    })
}

/// [`layout`] over several fonts: `name` and `family` make the request
/// (`FontUsage.FontName` and `Family`).
pub fn layout_fonts(fonts: &[NamedFont<'_>], name: &str, family: &str, text: &str, style: TextStyle) -> TextLayout {
    let scale = style.size / SCALE_ADJUST;
    let fixed_width = style.fixed_width.map(|_| {
        find_glyph(fonts, name, family, FIXED_WIDTH_REFERENCE).map_or(0.0, |(_, g)| f32::from(g.width) / SCALE_ADJUST)
    });
    let mut out = TextLayout::default();
    let mut x = 0.0f32;
    let mut line_height = 0.0f32;
    let mut line_base: Option<f32> = None;
    let mut previous: Option<char> = None;
    for requested in text.chars() {
        let Some((ch, (index, glyph))) = find_glyph(fonts, name, family, requested).map(|g| (requested, g))
            .or_else(|| find_glyph(fonts, name, family, FALLBACK).map(|g| (FALLBACK, g))) else { continue };
        let font = fonts[index].1;
        let fixed = fixed_width.filter(|_| !style.fixed_width.unwrap_or(&[]).contains(&ch));
        let width = f32::from(glyph.width) / SCALE_ADJUST;
        let (x_offset, x_advance) = match fixed {
            Some(w) => ((w - width) / 2.0 * style.size, w * style.size),
            None => (f32::from(glyph.x_offset) * scale, f32::from(glyph.x_advance) * scale),
        };
        // Kerning is per glyph px / 100 and, as in the framework, NOT
        // multiplied by the font size; fixed-width glyphs take none. The
        // pair is looked up in the new glyph's own font.
        if let Some(left) = previous {
            let kerning = if fixed.is_some() { 0.0 } else { f32::from(font.kerning(left, ch)) / SCALE_ADJUST };
            x += kerning + style.spacing;
        }
        let whitespace = ch.is_whitespace();
        let height = if whitespace { 0.0 } else { f32::from(glyph.height) * scale };
        let mut dst = [x + x_offset, f32::from(glyph.y_offset) * scale, width * style.size, height];
        if !whitespace {
            let baseline = f32::from(font.base) * scale;
            match line_base {
                // A lower baseline moves every earlier glyph down.
                Some(base) if baseline > base => {
                    for g in &mut out.glyphs {
                        g.dst[1] += baseline - base;
                        line_height = line_height.max(g.dst[1] + g.dst[3]);
                    }
                }
                Some(base) if baseline < base => {
                    dst[1] += base - baseline;
                    line_height = line_height.max(dst[1] + dst[3]);
                }
                _ => {}
            }
            line_height = line_height.max(style.size);
            line_base = Some(line_base.map_or(baseline, |base| base.max(baseline)));
        }
        out.glyphs.push(PlacedGlyph { ch, font: index, page: glyph.page, src: [glyph.x, glyph.y, glyph.width, glyph.height], dst });
        x += x_advance;
        previous = Some(ch);
        out.bounds = [out.bounds[0].max(x), out.bounds[1].max(line_height)];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{layout, TextStyle};
    use crate::framework::bmfont::BmFont;

    /// A two-glyph font: 'A' (w 50, h 60, xoff 2, yoff 10, adv 54), 'm'
    /// (w 70, adv 74), space (adv 20), kerning A→A = -4.
    fn font() -> BmFont {
        let mut b = b"BMF\x03".to_vec();
        let block = |b: &mut Vec<u8>, kind: u8, data: &[u8]| {
            b.push(kind);
            b.extend((data.len() as u32).to_le_bytes());
            b.extend(data);
        };
        let mut common = Vec::new();
        for v in [100u16, 80, 512, 512, 1] {
            common.extend(v.to_le_bytes());
        }
        common.extend([0, 0, 0, 0, 0]);
        block(&mut b, 2, &common);
        block(&mut b, 3, b"f_0.png\0");
        let mut chars = Vec::new();
        for (id, w, h, xoff, yoff, adv) in [('A', 50u16, 60u16, 2i16, 10i16, 54i16), ('m', 70, 50, 1, 20, 74), (' ', 0, 0, 0, 0, 20)] {
            chars.extend((id as u32).to_le_bytes());
            for v in [0u16, 0, w, h] {
                chars.extend(v.to_le_bytes());
            }
            for v in [xoff, yoff, adv] {
                chars.extend(v.to_le_bytes());
            }
            chars.extend([0, 15]);
        }
        block(&mut b, 4, &chars);
        let mut kerning = Vec::new();
        kerning.extend(('A' as u32).to_le_bytes());
        kerning.extend(('A' as u32).to_le_bytes());
        kerning.extend((-4i16).to_le_bytes());
        block(&mut b, 5, &kerning);
        BmFont::parse(&b).unwrap()
    }

    #[test]
    fn glyphs_scale_by_size_but_kerning_does_not() {
        let font = font();
        assert_eq!((font.base, font.pages.as_slice()), (80, &["f_0.png".to_string()][..]));
        let text = layout(&font, "AA", TextStyle { size: 20.0, ..Default::default() });
        // First A: x = 2 * 0.2; second: advance 54 * 0.2 plus kerning -4 / 100.
        assert_eq!(text.glyphs[0].dst, [0.4, 2.0, 10.0, 12.0]);
        assert!((text.glyphs[1].dst[0] - (10.8 - 0.04 + 0.4)).abs() < 1e-5);
        assert!((text.bounds[0] - (21.6 - 0.04)).abs() < 1e-5);
        assert_eq!(text.bounds[1], 20.0);
    }

    #[test]
    fn missing_characters_fall_back_or_vanish_and_spaces_have_no_height() {
        let font = font();
        // No '?' in this font: the unknown character is dropped.
        let text = layout(&font, "A#A", TextStyle { size: 10.0, ..Default::default() });
        assert_eq!(text.glyphs.len(), 2);
        let text = layout(&font, " ", TextStyle { size: 10.0, ..Default::default() });
        assert_eq!(text.glyphs[0].dst[3], 0.0);
        assert_eq!(text.bounds, [2.0, 0.0]);
    }

    /// A store holding one glyph (w 40, h 50, y offset 10, advance 44)
    /// with the given baseline.
    fn store(ch: char, base: u16) -> BmFont {
        let mut b = b"BMF\x03".to_vec();
        let block = |b: &mut Vec<u8>, kind: u8, data: &[u8]| {
            b.push(kind);
            b.extend((data.len() as u32).to_le_bytes());
            b.extend(data);
        };
        let mut common = Vec::new();
        for v in [100u16, base, 512, 512, 1] {
            common.extend(v.to_le_bytes());
        }
        common.extend([0, 0, 0, 0, 0]);
        block(&mut b, 2, &common);
        block(&mut b, 3, b"p_0.png\0");
        let mut chars = (ch as u32).to_le_bytes().to_vec();
        for v in [0u16, 0, 40, 50] {
            chars.extend(v.to_le_bytes());
        }
        for v in [0i16, 10, 44] {
            chars.extend(v.to_le_bytes());
        }
        chars.extend([0, 15]);
        block(&mut b, 4, &chars);
        BmFont::parse(&b).unwrap()
    }

    #[test]
    fn fallback_glyphs_align_on_the_lowest_baseline() {
        let (torus, inter, noto) = (store('A', 80), store('B', 80), store('字', 100));
        let fonts = [("Torus-Bold", &torus), ("Inter-Bold", &inter), ("Noto-CJK-Basic", &noto)];
        let text = super::layout_fonts(&fonts, "Torus-Bold", "Torus", "AB字A", TextStyle { size: 10.0, ..Default::default() });
        // 'B' comes from the same weight of another family, '字' from any store.
        assert_eq!(text.glyphs.iter().map(|g| g.font).collect::<Vec<_>>(), [0, 1, 2, 0]);
        // The CJK baseline is 2 px lower at size 10: earlier glyphs move down
        // to it, later ones are placed on it.
        assert_eq!(text.glyphs.iter().map(|g| g.dst[1]).collect::<Vec<_>>(), [3.0, 3.0, 1.0, 3.0]);
        assert_eq!(text.bounds, [17.6, 10.0]);
    }

    #[test]
    fn fixed_width_centres_glyphs_in_the_reference_width() {
        let font = font();
        let text = layout(&font, "AA", TextStyle { size: 10.0, fixed_width: Some(&[]), ..Default::default() });
        // 'm' is 0.7 wide per size unit; 'A' (0.5) sits centred, no kerning.
        assert!((text.glyphs[0].dst[0] - 1.0).abs() < 1e-5);
        assert!((text.glyphs[1].dst[0] - 8.0).abs() < 1e-5);
        assert!((text.bounds[0] - 14.0).abs() < 1e-5);
        // Excluded characters keep their own metrics.
        let text = layout(&font, "A", TextStyle { size: 10.0, fixed_width: Some(&['A']), ..Default::default() });
        assert!((text.bounds[0] - 5.4).abs() < 1e-5);
    }
}
