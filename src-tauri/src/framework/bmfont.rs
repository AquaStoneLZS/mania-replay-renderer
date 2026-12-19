//! Binary BMFont (version 3) parsing: the format of lazer's Torus and Inter
//! glyph stores (`osu.Game.Resources/Fonts/*/*.bin`, read from the local
//! lazer install). osu-framework loads them through SharpFNT 2.0.0 (MIT,
//! `SharpFNT/BitmapFont.cs`, `ReadBinary`) in
//! `osu.Framework/IO/Stores/GlyphStore.cs`; the layout follows AngelCode's
//! BMFont binary specification: `BMF` + version 3, then blocks of
//! `type: u8, size: u32` — 1 info, 2 common, 3 pages, 4 chars, 5 kerning.
//! As SharpFNT does, the info and pages blocks are read field by field
//! (lazer's Noto stores declare an info size one byte longer than they
//! hold), the common block must be 15 bytes, and the first of repeated
//! kerning pairs wins.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub page: u8,
    /// Source rectangle on the page, px.
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub x_offset: i16,
    pub y_offset: i16,
    pub x_advance: i16,
}

#[derive(Debug)]
pub struct BmFont {
    pub line_height: u16,
    /// Distance from the line top to the baseline, px.
    pub base: u16,
    /// Page texture size, px.
    pub page_width: u16,
    pub page_height: u16,
    /// Page image file names (`Torus-Regular_0.png`).
    pub pages: Vec<String>,
    glyphs: HashMap<char, Glyph>,
    kerning: HashMap<(char, char), i16>,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn i16_at(b: &[u8], at: usize) -> i16 {
    i16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

impl BmFont {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.get(..4) != Some(b"BMF\x03") {
            return Err("bmfont: not a version 3 binary BMFont".into());
        }
        let mut font = Self {
            line_height: 0,
            base: 0,
            page_width: 0,
            page_height: 0,
            pages: Vec::new(),
            glyphs: HashMap::new(),
            kerning: HashMap::new(),
        };
        let truncated = || "bmfont: truncated block".to_string();
        // A null-terminated string at `at`: (text, the byte after it).
        let string = |at: usize| -> Result<(String, usize), String> {
            let len = bytes.get(at..).and_then(|rest| rest.iter().position(|&b| b == 0)).ok_or_else(truncated)?;
            Ok((String::from_utf8_lossy(&bytes[at..at + len]).into_owned(), at + len + 1))
        };
        let mut page_count = 0;
        let mut at = 4;
        while at < bytes.len() {
            let kind = bytes[at];
            let size = bytes.get(at + 1..at + 5).map(|_| u32_at(bytes, at + 1) as usize)
                .ok_or("bmfont: truncated block header")?;
            at += 5;
            match kind {
                1 => {
                    // 14 bytes of fields, then the face name.
                    if size < 15 {
                        return Err("bmfont: invalid info block size".into());
                    }
                    bytes.get(at..at + 14).ok_or_else(truncated)?;
                    at = string(at + 14)?.1;
                }
                2 => {
                    if size != 15 {
                        return Err("bmfont: invalid common block size".into());
                    }
                    let block = bytes.get(at..at + 15).ok_or_else(truncated)?;
                    font.line_height = u16_at(block, 0);
                    font.base = u16_at(block, 2);
                    font.page_width = u16_at(block, 4);
                    font.page_height = u16_at(block, 6);
                    page_count = u16_at(block, 8);
                    at += 15;
                }
                3 => {
                    font.pages.clear();
                    for _ in 0..page_count {
                        let (name, next) = string(at)?;
                        font.pages.push(name);
                        at = next;
                    }
                }
                4 => {
                    if size % 20 != 0 {
                        return Err("bmfont: invalid character block size".into());
                    }
                    let block = bytes.get(at..at + size).ok_or_else(truncated)?;
                    at += size;
                    for c in block.chunks_exact(20) {
                        let Some(ch) = char::from_u32(u32_at(c, 0)) else { continue };
                        font.glyphs.insert(ch, Glyph {
                            x: u16_at(c, 4),
                            y: u16_at(c, 6),
                            width: u16_at(c, 8),
                            height: u16_at(c, 10),
                            x_offset: i16_at(c, 12),
                            y_offset: i16_at(c, 14),
                            x_advance: i16_at(c, 16),
                            page: c[18],
                        });
                    }
                }
                5 => {
                    if size % 10 != 0 {
                        return Err("bmfont: invalid kerning block size".into());
                    }
                    let block = bytes.get(at..at + size).ok_or_else(truncated)?;
                    at += size;
                    for k in block.chunks_exact(10) {
                        if let (Some(first), Some(second)) = (char::from_u32(u32_at(k, 0)), char::from_u32(u32_at(k, 4))) {
                            font.kerning.entry((first, second)).or_insert(i16_at(k, 8));
                        }
                    }
                }
                _ => return Err("bmfont: invalid block id".into()),
            }
        }
        if font.glyphs.is_empty() {
            return Err("bmfont: no glyphs".into());
        }
        Ok(font)
    }

    /// A store without glyphs (one that failed to load).
    pub fn empty() -> Self {
        BmFont {
            line_height: 0,
            base: 0,
            page_width: 0,
            page_height: 0,
            pages: Vec::new(),
            glyphs: HashMap::new(),
            kerning: HashMap::new(),
        }
    }

    pub fn glyph(&self, ch: char) -> Option<&Glyph> {
        self.glyphs.get(&ch)
    }

    /// Kerning between `left` and `right`, px (0 when the pair has none).
    pub fn kerning(&self, left: char, right: char) -> i16 {
        self.kerning.get(&(left, right)).copied().unwrap_or(0)
    }
}
