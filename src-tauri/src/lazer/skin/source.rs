//! One lazer skin as a lookup source: its own files, the
//! `osu.Game.Resources` folder behind Classic and Retro, and its decoded
//! configuration (lazer `osu.Game/Skinning/Skin.cs`, `LegacySkin.cs`,
//! `DefaultLegacySkin.cs`, `RetroSkin.cs`, `LegacyBeatmapSkin.cs`).
//!
//! A file counts as present when it exists; whether it decodes as an image
//! is decided where textures are decoded.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
};

use super::{
    config::{SkinConfig, LATEST_VERSION},
    info::SkinKind,
    layout::{self, Layout, Target, Types},
};
use crate::lazer::resources::ResourceDll;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Skin(SkinKind),
    /// `LegacyBeatmapSkin`: the beatmap set's own files.
    Beatmap,
}

/// Where a file name resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stored {
    /// One of the skin's own files (or a beatmap set file).
    Own(PathBuf),
    /// A lookup path inside `osu.Game.Resources`.
    Resource(String),
}

/// A texture a source provides: the file and lazer's `ScaleAdjust`.
#[derive(Debug, Clone, PartialEq)]
pub struct Texture {
    pub file: Stored,
    pub scale: f32,
}

pub struct SkinSource {
    pub kind: SourceKind,
    /// Standardised lower-case name → file (lazer
    /// `RealmBackedResourceStore`: `ToStandardisedPath`, then
    /// `ToLowerInvariant`).
    files: HashMap<String, PathBuf>,
    /// The fallback store: the resources and the folder inside them.
    resources: Option<(Arc<ResourceDll>, &'static str)>,
    pub(crate) prefer_sd_textures: bool,
    pub config: SkinConfig,
}

fn standardise(name: &str) -> String {
    name.replace('\\', "/").to_lowercase()
}

/// `Path.ChangeExtension(name, null)` and `Path.GetExtension(name)`.
fn split_extension(name: &str) -> (&str, &str) {
    let start = name.rfind(['/', '\\']).map_or(0, |i| i + 1);
    match name[start..].rfind('.') {
        Some(i) if start + i + 1 == name.len() => (&name[..start + i], ""),
        Some(i) => (&name[..start + i], &name[start + i..]),
        None => (name, ""),
    }
}

/// `SetDefaultConfiguration`, which runs before the file is decoded
/// (lazer `DefaultLegacySkin.cs`, `RetroSkin.cs`; the other skins only set
/// default combo colours, which nothing here reads).
fn set_default_configuration(config: &mut SkinConfig, kind: SkinKind) {
    match kind {
        SkinKind::Classic => {
            config.custom_colours.insert("SliderBall".into(), [2, 170, 255, 255]);
            config.settings.insert("AllowSliderBallTint".into(), "true".into());
            config.set_version(LATEST_VERSION, "2.7");
            config.is_latest_version = true;
        }
        SkinKind::Retro => {
            for (key, value) in [
                ("SliderBallFlip", "0"), ("SliderBallFrames", "10"), ("AllowSliderBallTint", "0"),
                ("CursorTrailRotate", "0"), ("Version", "1"), ("CursorRotate", "1"), ("CursorExpand", "1"),
                ("CursorCentre", "1"), ("HitCircleOverlayAboveNumber", "1"), ("SpinnerFrequencyModulate", "1"),
                ("LayeredHitSounds", "1"), ("SpinnerFadePlayfield", "1"), ("SpinnerNoBlink", "0"),
                ("ComboBurstRandom", "0"), ("SliderStyle", "1"), ("HitCircleOverlap", "3"), ("ScoreOverlap", "3"),
                ("ComboOverlap", "3"),
            ] {
                config.settings.insert(key.into(), value.into());
            }
            config.custom_colours.insert("SpinnerApproachCircle".into(), [77, 139, 217, 255]);
            config.set_version(1.0, "1");
        }
        _ => {}
    }
}

impl SkinSource {
    /// A skin with its own files; Classic and Retro also read their
    /// resource folder when `resources` is given.
    pub fn skin(kind: SkinKind, files: Vec<(String, PathBuf)>, resources: Option<Arc<ResourceDll>>) -> Self {
        let mut source = SkinSource {
            kind: SourceKind::Skin(kind),
            files: files.into_iter().map(|(name, path)| (standardise(&name), path)).collect(),
            resources: resources.zip(kind.resource_folder()),
            prefer_sd_textures: false,
            config: SkinConfig::without_file(),
        };
        let ini = source.read_name("skin.ini");
        source.config = if ini.is_some() { SkinConfig::template() } else { SkinConfig::without_file() };
        set_default_configuration(&mut source.config, kind);
        if let Some(bytes) = ini {
            source.config.decode_into(&String::from_utf8_lossy(&bytes));
        }
        source
    }

    /// A beatmap skin: the set's files, configured from the chart itself.
    pub fn beatmap(files: Vec<(String, PathBuf)>, chart_name: &str) -> Self {
        let mut source = SkinSource {
            kind: SourceKind::Beatmap,
            files: files.into_iter().map(|(name, path)| (standardise(&name), path)).collect(),
            resources: None,
            prefer_sd_textures: false,
            config: SkinConfig::template(),
        };
        if let Some(bytes) = source.read_name(chart_name) {
            source.config.decode_into(&String::from_utf8_lossy(&bytes));
        }
        source
    }

    /// `is LegacySkin`.
    pub fn is_legacy(&self) -> bool {
        match self.kind {
            SourceKind::Skin(kind) => kind.is_legacy(),
            SourceKind::Beatmap => true,
        }
    }

    /// `GetConfig(LegacySetting.Version)`: legacy skins always answer;
    /// beatmap skins ignore versioning.
    pub fn legacy_version(&self) -> Option<f64> {
        match self.kind {
            SourceKind::Skin(kind) if kind.is_legacy() => Some(self.config.legacy_version),
            _ => None,
        }
    }

    /// `AllowManiaConfigLookups`: false for beatmap skins.
    pub fn allows_mania_config(&self) -> bool {
        matches!(self.kind, SourceKind::Skin(kind) if kind.is_legacy())
    }

    /// One exact file name through the skin's store: own files first,
    /// then the resource folder.
    fn file(&self, name: &str) -> Option<Stored> {
        if let Some(path) = self.files.get(&standardise(name)) {
            return Some(Stored::Own(path.clone()));
        }
        let (dll, folder) = self.resources.as_ref()?;
        let path = format!("{folder}/{name}");
        dll.contains(&path).then_some(Stored::Resource(path))
    }

    pub fn read(&self, file: &Stored) -> Option<Vec<u8>> {
        match file {
            Stored::Own(path) => std::fs::read(path).ok(),
            Stored::Resource(path) => self.resources.as_ref()?.0.read(path).ok().flatten(),
        }
    }

    fn read_name(&self, name: &str) -> Option<Vec<u8>> {
        self.read(&self.file(name)?)
    }

    pub(super) fn has_layout(&self, target: Target) -> bool {
        self.file(target.file_name()).is_some()
    }

    /// The layout for one target (`{target}.json` through the skin's
    /// store); `None` when the file is missing or lazer skips it.
    pub fn layout(&self, target: Target, types: &dyn Types) -> Option<Layout> {
        let bytes = self.read_name(target.file_name())?;
        layout::parse(&String::from_utf8_lossy(&bytes), target, types)
    }

    /// osu-framework `TextureLoaderStore`: the name as given, then with
    /// `.png`, then `.jpg`, each through the whole store.
    fn texture_file(&self, name: &str) -> Option<Stored> {
        [name.to_string(), format!("{name}.png"), format!("{name}.jpg")]
            .iter()
            .find_map(|candidate| self.file(candidate))
    }

    /// `GetTexture(componentName)`. Legacy skins try the `@2x` name first
    /// (beatmap skins never do) and report the matching scale; other skins
    /// load through a plain `TextureStore` whose default scale is 2.
    pub fn texture(&self, name: &str) -> Option<Texture> {
        if !self.is_legacy() {
            return self.texture_file(name).map(|file| Texture { file, scale: 2.0 });
        }
        let name = match name {
            "Menu/fountain-star" => "star2",
            "Intro/Welcome/welcome_text" => "welcome_text",
            n => n,
        };
        if self.kind != SourceKind::Beatmap {
            let name = name.replace("@2x", "");
            if self.prefer_sd_textures {
                if let Some(file @ Stored::Own(_)) = self.texture_file(&name) {
                    return Some(Texture { file, scale: 1.0 });
                }
            }
            let (stem, ext) = split_extension(&name);
            if let Some(file) = self.texture_file(&format!("{stem}@2x{ext}")) {
                return Some(Texture { file, scale: 2.0 });
            }
            return self.texture_file(&name).map(|file| Texture { file, scale: 1.0 });
        }
        self.texture_file(name).map(|file| Texture { file, scale: 1.0 })
    }

    /// `GetSampleFromSkinFiles`: the skin's sample store tries the name,
    /// then `.wav`, `.mp3` and `.ogg` (lazer `Skin.cs`, `RecycleSamples`).
    pub fn sample_file(&self, name: &str) -> Option<Stored> {
        ["", ".wav", ".mp3", ".ogg"].iter().find_map(|ext| self.file(&format!("{name}{ext}")))
    }

    /// The frames of an animation inside this source alone
    /// (`LegacySkinExtensions.GetTextures` once the source is chosen):
    /// `name-0`, `name-1`, … while they exist, else the static texture.
    pub fn frames(&self, name: &str, animatable: bool) -> Vec<Texture> {
        if animatable {
            let frames: Vec<Texture> = (0..).map_while(|i| self.texture(&format!("{name}-{i}"))).collect();
            if !frames.is_empty() {
                return frames;
            }
        }
        self.texture(name).into_iter().collect()
    }

    /// Whether `frames` would find anything (`FindProvider`'s test).
    pub fn has_animation(&self, name: &str, animatable: bool) -> bool {
        (animatable && self.texture(&format!("{name}-0")).is_some()) || self.texture(name).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_skin(tag: &str, files: &[(&str, &[u8])]) -> (PathBuf, Vec<(String, PathBuf)>) {
        let dir = std::env::temp_dir().join(format!("lazer-skin-source-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut out = Vec::new();
        for (name, bytes) in files {
            let path = dir.join(name.replace('/', "_"));
            std::fs::write(&path, bytes).unwrap();
            out.push((name.to_string(), path));
        }
        (dir, out)
    }

    #[test]
    fn extension_split_matches_dotnet() {
        assert_eq!(split_extension("mania-key1"), ("mania-key1", ""));
        assert_eq!(split_extension("a/b.c/d.png"), ("a/b.c/d", ".png"));
        assert_eq!(split_extension("foo."), ("foo", ""));
        assert_eq!(split_extension("dir.x/name"), ("dir.x/name", ""));
    }

    #[test]
    fn legacy_textures_prefer_2x_and_ignore_case() {
        let (dir, files) = temp_skin("hd", &[("Mania-Key1.png", b"1"), ("mania-key1@2x.PNG", b"2"), ("sub/Note.jpg", b"3")]);
        let skin = SkinSource::skin(SkinKind::Legacy, files, None);
        let tex = skin.texture("mania-key1").unwrap();
        assert_eq!((tex.scale, skin.read(&tex.file).unwrap()), (2.0, b"2".to_vec()));
        assert_eq!(skin.texture("mania-key1@2x").unwrap().scale, 2.0);
        assert_eq!(skin.texture("sub\\note").unwrap().scale, 1.0);
        assert!(skin.texture("missing").is_none());
        let beatmap = SkinSource::beatmap(skin_files(&dir), "none.osu");
        assert_eq!(beatmap.texture("mania-key1").unwrap().scale, 1.0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn skin_files(dir: &std::path::Path) -> Vec<(String, PathBuf)> {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .collect()
    }

    #[test]
    fn manual_sd_selects_the_local_legacy_sprite_and_keeps_hd_only_frames() {
        let files = ["note-0@2x.png", "NOTE-0.PNG", "note-1@2x.png", "KEY.JPG", "key@2x.jpg"]
            .map(|name| (name.to_string(), PathBuf::from(name))).to_vec();
        let mut skin = SkinSource::skin(SkinKind::Legacy, files, None);
        assert_eq!(skin.frames("note", true)[0].scale, 2.0);
        skin.prefer_sd_textures = true;
        let frames = skin.frames("note", true);
        assert_eq!(frames, vec![
            Texture { file: Stored::Own("NOTE-0.PNG".into()), scale: 1.0 },
            Texture { file: Stored::Own("note-1@2x.png".into()), scale: 2.0 },
        ]);
        assert_eq!(skin.texture("key@2x.jpg").unwrap().scale, 1.0);
    }

    #[test]
    fn versions_follow_the_skin_class() {
        let (dir, files) = temp_skin("ver", &[("skin.ini", b"[General]\nName: x\n")]);
        assert_eq!(SkinSource::skin(SkinKind::Legacy, files.clone(), None).legacy_version(), Some(1.0));
        assert_eq!(SkinSource::skin(SkinKind::Classic, files, None).legacy_version(), Some(LATEST_VERSION));
        assert_eq!(SkinSource::skin(SkinKind::Legacy, Vec::new(), None).legacy_version(), Some(LATEST_VERSION));
        assert_eq!(SkinSource::skin(SkinKind::Retro, Vec::new(), None).legacy_version(), Some(1.0));
        assert_eq!(SkinSource::skin(SkinKind::Argon, Vec::new(), None).legacy_version(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn animations_come_from_one_source() {
        let (dir, files) = temp_skin("anim", &[("lightingN-0.png", b"a"), ("lightingN-1.png", b"b"), ("lightingN.png", b"s")]);
        let skin = SkinSource::skin(SkinKind::Legacy, files, None);
        assert_eq!(skin.frames("lightingN", true).len(), 2);
        assert_eq!(skin.frames("lightingN", false).len(), 1);
        assert!(skin.has_animation("lightingN", true));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
