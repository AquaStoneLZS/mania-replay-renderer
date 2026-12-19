//! Which of lazer's glyph stores draws each character of a text, for the
//! fonts the scene ships (lazer 源码: osu.Game/OsuGameBase.cs,
//! `InitialiseFonts`; osu-framework `osu.Framework/Game.cs`, `load`,
//! `osu.Framework/IO/Stores/FontStore.cs`, `osu.Framework/Text/TextBuilder.cs`).

use crate::framework::{bmfont::BmFont, text::find_glyph};
use crate::lazer_play::assets::FontUsage;

use super::resources::ResourceDll;

/// The stores of lazer's `FontStore` in lookup order: the framework adds
/// FontAwesome to the main store first, lazer its fonts after, and the
/// framework's Roboto lives in a nested store searched last. Each entry is
/// (`FontName`, in osu.Framework.dll, asset path without extension).
pub const FONT_STORES: [(&str, bool, &str); 34] = [
    ("FontAwesome-Solid", true, "Resources/Fonts/FontAwesome5/FontAwesome-Solid"),
    ("FontAwesome-Regular", true, "Resources/Fonts/FontAwesome5/FontAwesome-Regular"),
    ("FontAwesome-Brands", true, "Resources/Fonts/FontAwesome5/FontAwesome-Brands"),
    ("Torus-Regular", false, "Fonts/Torus/Torus-Regular"),
    ("Torus-Light", false, "Fonts/Torus/Torus-Light"),
    ("Torus-SemiBold", false, "Fonts/Torus/Torus-SemiBold"),
    ("Torus-Bold", false, "Fonts/Torus/Torus-Bold"),
    ("Torus-Alternate-Regular", false, "Fonts/Torus-Alternate/Torus-Alternate-Regular"),
    ("Torus-Alternate-Light", false, "Fonts/Torus-Alternate/Torus-Alternate-Light"),
    ("Torus-Alternate-SemiBold", false, "Fonts/Torus-Alternate/Torus-Alternate-SemiBold"),
    ("Torus-Alternate-Bold", false, "Fonts/Torus-Alternate/Torus-Alternate-Bold"),
    ("Inter-Regular", false, "Fonts/Inter/Inter-Regular"),
    ("Inter-RegularItalic", false, "Fonts/Inter/Inter-RegularItalic"),
    ("Inter-Light", false, "Fonts/Inter/Inter-Light"),
    ("Inter-LightItalic", false, "Fonts/Inter/Inter-LightItalic"),
    ("Inter-SemiBold", false, "Fonts/Inter/Inter-SemiBold"),
    ("Inter-SemiBoldItalic", false, "Fonts/Inter/Inter-SemiBoldItalic"),
    ("Inter-Bold", false, "Fonts/Inter/Inter-Bold"),
    ("Inter-BoldItalic", false, "Fonts/Inter/Inter-BoldItalic"),
    ("Noto-Basic", false, "Fonts/Noto/Noto-Basic"),
    ("Noto-Bopomofo", false, "Fonts/Noto/Noto-Bopomofo"),
    ("Noto-CJK-Basic", false, "Fonts/Noto/Noto-CJK-Basic"),
    ("Noto-CJK-Compatibility", false, "Fonts/Noto/Noto-CJK-Compatibility"),
    ("Noto-Hangul", false, "Fonts/Noto/Noto-Hangul"),
    ("Noto-Thai", false, "Fonts/Noto/Noto-Thai"),
    ("Venera-Light", false, "Fonts/Venera/Venera-Light"),
    ("Venera-Bold", false, "Fonts/Venera/Venera-Bold"),
    ("Venera-Black", false, "Fonts/Venera/Venera-Black"),
    ("Roboto-Regular", true, "Resources/Fonts/Roboto/Roboto-Regular"),
    ("Roboto-RegularItalic", true, "Resources/Fonts/Roboto/Roboto-RegularItalic"),
    ("Roboto-Bold", true, "Resources/Fonts/Roboto/Roboto-Bold"),
    ("Roboto-BoldItalic", true, "Resources/Fonts/Roboto/Roboto-BoldItalic"),
    ("RobotoCondensed-Regular", true, "Resources/Fonts/RobotoCondensed/RobotoCondensed-Regular"),
    ("RobotoCondensed-Bold", true, "Resources/Fonts/RobotoCondensed/RobotoCondensed-Bold"),
];

/// The asset with its extension: each store is a `.bin` or a `.fnt`.
pub fn asset_path(dll: &ResourceDll, stem: &str) -> Option<String> {
    [".bin", ".fnt"].iter().map(|ext| format!("{stem}{ext}")).find(|p| dll.contains(p))
}

/// Every store's glyph table (missing ones stay empty).
pub struct Catalog {
    fonts: Vec<BmFont>,
    present: Vec<bool>,
}

impl Catalog {
    pub fn load(resources: &ResourceDll, framework: Option<&ResourceDll>) -> Self {
        let mut fonts = Vec::new();
        let mut present = Vec::new();
        for &(_, in_framework, stem) in &FONT_STORES {
            let dll = if in_framework { framework } else { Some(resources) };
            let font = dll
                .and_then(|dll| dll.read(&asset_path(dll, stem)?).ok().flatten())
                .and_then(|bytes| BmFont::parse(&bytes).ok());
            present.push(font.is_some());
            fonts.push(font.unwrap_or_else(BmFont::empty));
        }
        Catalog { fonts, present }
    }

    /// For each store, the characters of `requests` it ends up drawing
    /// (the `?` fallback included), as `TextBuilder` looks them up.
    pub fn providers(&self, requests: &[(FontUsage, &str)]) -> Vec<Vec<char>> {
        // A missing store has no glyphs, so it never matches.
        let named: Vec<_> = FONT_STORES.iter().zip(&self.fonts).map(|(&(name, _, _), font)| (name, font)).collect();
        let mut chars = vec![Vec::new(); FONT_STORES.len()];
        for &(usage, text) in requests {
            let name = format!("{}-{}", usage.family, usage.weight);
            for ch in text.chars() {
                let found = find_glyph(&named, &name, usage.family, ch)
                    .map(|(i, _)| (i, ch))
                    .or_else(|| find_glyph(&named, &name, usage.family, '?').map(|(i, _)| (i, '?')));
                if let Some((i, ch)) = found {
                    if !chars[i].contains(&ch) {
                        chars[i].push(ch);
                    }
                }
            }
        }
        chars
    }

    pub fn is_present(&self, store: usize) -> bool {
        self.present[store]
    }
}
