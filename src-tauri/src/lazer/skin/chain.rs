//! The lookup chain of a lazer-mode skin stack.
//!
//! lazer looks every component, texture and setting up through an ordered
//! list of skins, each wrapped in a ruleset transformer:
//! - the beatmap skin first, followed by Classic when the user's skin is
//!   not a legacy skin but the beatmap brings legacy resources (lazer
//!   `osu.Game/Skinning/BeatmapSkinProvidingContainer.cs`);
//! - the user's skin, then Classic when that skin is a legacy skin other
//!   than Classic itself, then Triangles unless the skin is Triangles
//!   (lazer `osu.Game/Skinning/SkinManager.cs`, `AllSources`);
//! - each wrapped by `ManiaRuleset.CreateSkinTransformer` (lazer
//!   `osu.Game.Rulesets.Mania/ManiaRuleset.cs`). The ruleset resource
//!   skin lazer appends last is empty for mania (no embedded resources).
//!
//! A stack of several skins generalises "the user's skin" to every layer
//! in order: Classic follows the stack when any layer is a legacy skin and
//! the built-in Classic is not a layer; Triangles follows unless the
//! built-in Triangles is a layer; the beatmap's Classic insert looks at the
//! top layer.

use std::sync::Arc;

use super::{
    config::{mania_lookup, ManiaLookup, Value, LATEST_VERSION},
    info::SkinKind,
    layout::{DrawableInfo, Target, Types},
    source::{SkinSource, SourceKind, Stored, Texture},
};
use crate::{lazer::resources::ResourceDll, lazer_play::hud::HudSkin};

/// lazer `ManiaSkinComponents`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    ColumnBackground,
    HitTarget,
    KeyArea,
    Note,
    HoldNoteHead,
    HoldNoteTail,
    HoldNoteBody,
    HitExplosion,
    StageBackground,
    StageForeground,
    BarLine,
}

pub const COMPONENTS: [Component; 11] = [
    Component::ColumnBackground,
    Component::HitTarget,
    Component::KeyArea,
    Component::Note,
    Component::HoldNoteHead,
    Component::HoldNoteTail,
    Component::HoldNoteBody,
    Component::HitExplosion,
    Component::StageBackground,
    Component::StageForeground,
    Component::BarLine,
];

/// The mania hit results that have a judgement piece, worst first (lazer
/// `HitResult` order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Judgement {
    Miss,
    Meh,
    Ok,
    Good,
    Great,
    Perfect,
}

pub const JUDGEMENTS: [Judgement; 6] =
    [Judgement::Miss, Judgement::Meh, Judgement::Ok, Judgement::Good, Judgement::Great, Judgement::Perfect];

impl Judgement {
    /// `ManiaLegacySkinTransformer` `hit_result_mapping` and
    /// `default_hit_result_skin_filenames`.
    fn legacy(self) -> (ManiaLookup, &'static str) {
        match self {
            Judgement::Perfect => (ManiaLookup::Hit300g, "mania-hit300g"),
            Judgement::Great => (ManiaLookup::Hit300, "mania-hit300"),
            Judgement::Good => (ManiaLookup::Hit200, "mania-hit200"),
            Judgement::Ok => (ManiaLookup::Hit100, "mania-hit100"),
            Judgement::Meh => (ManiaLookup::Hit50, "mania-hit50"),
            Judgement::Miss => (ManiaLookup::Hit0, "mania-hit0"),
        }
    }
}

/// Who draws a component or judgement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provider {
    /// The `Legacy*` piece, reading textures and settings through the
    /// whole chain; the index is the source that provided it.
    Legacy(usize),
    /// A legacy judgement animation of one source under this file name.
    LegacyJudgement(usize, String),
    /// The `Argon*` piece of source `i`.
    Argon(usize),
    /// Provided, but draws nothing (`Drawable.Empty()`).
    Empty,
    /// No source provides it: the ruleset's default drawable.
    Default,
}

/// The transformer `ManiaRuleset.CreateSkinTransformer` picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transformer {
    Triangles,
    Argon { pro: bool },
    /// `ManiaClassicSkinTransformer` (Classic and Retro).
    Classic,
    /// `ManiaLegacySkinTransformer` (user legacy and beatmap skins).
    Legacy,
}

fn transformer(source: &SkinSource) -> Transformer {
    match source.kind {
        SourceKind::Skin(SkinKind::Triangles) => Transformer::Triangles,
        SourceKind::Skin(SkinKind::Argon) => Transformer::Argon { pro: false },
        SourceKind::Skin(SkinKind::ArgonPro) => Transformer::Argon { pro: true },
        SourceKind::Skin(SkinKind::Classic | SkinKind::Retro) => Transformer::Classic,
        SourceKind::Skin(SkinKind::Legacy) | SourceKind::Beatmap => Transformer::Legacy,
    }
}

/// One stack layer. `builtin` marks lazer's own instance of a built-in
/// skin (not a user copy of one), which the fallbacks compare against.
pub struct Layer {
    pub source: SkinSource,
    pub builtin: bool,
}

const BLACK: [u8; 4] = [0, 0, 0, 255];

// ManiaTrianglesSkinTransformer colours.
const TRIANGLES_EVEN: [u8; 4] = [6, 84, 0, 255];
const TRIANGLES_ODD: [u8; 4] = [94, 0, 57, 255];
const TRIANGLES_SPECIAL: [u8; 4] = [0, 48, 63, 255];

// ManiaArgonSkinTransformer colours.
const ARGON_SPECIAL: [u8; 4] = [169, 106, 255, 255];
const ARGON_YELLOW: [u8; 4] = [255, 197, 40, 255];
const ARGON_ORANGE: [u8; 4] = [252, 109, 1, 255];
const ARGON_PINK: [u8; 4] = [213, 35, 90, 255];
const ARGON_PURPLE: [u8; 4] = [203, 60, 236, 255];
const ARGON_CYAN: [u8; 4] = [72, 198, 255, 255];
const ARGON_GREEN: [u8; 4] = [100, 192, 92, 255];

/// `StageDefinition.IsSpecialColumn`.
fn is_special(columns: usize, column: usize) -> bool {
    columns % 2 == 1 && column == columns / 2
}

/// `ManiaArgonSkinTransformer.getColourForLayout` for a single stage.
fn argon_colour(columns: usize, column: usize) -> [u8; 4] {
    use self::{
        ARGON_CYAN as C, ARGON_GREEN as G, ARGON_ORANGE as O, ARGON_PINK as K, ARGON_PURPLE as P,
        ARGON_SPECIAL as S, ARGON_YELLOW as Y,
    };
    let column = column % columns.max(1);
    let table: &[[u8; 4]] = match columns {
        1 => &[Y],
        2 => &[G, C],
        3 => &[G, S, C],
        4 => &[Y, O, K, P],
        5 => &[K, O, Y, G, C],
        6 => &[K, O, G, C, O, K],
        7 => &[K, O, K, S, K, O, K],
        8 => &[P, K, O, G, C, O, K, P],
        9 => &[P, K, O, Y, S, Y, O, K, P],
        10 => &[P, K, O, Y, G, C, Y, O, K, P],
        _ => &[],
    };
    if let Some(colour) = table.get(column) {
        return *colour;
    }
    if is_special(columns, column) {
        return S;
    }
    [Y, O, K, P, C, G][column % 6]
}

pub struct SkinChain {
    keys: usize,
    sources: Vec<SkinSource>,
    /// How many leading sources the beatmap skin provider owns.
    beatmap_sources: usize,
    resources: Option<Arc<ResourceDll>>,
}

/// A sample lookup: a hit sample, or a plain `SampleInfo` name.
#[derive(Clone, Copy, Debug)]
pub enum SampleRequest<'a> {
    Hit(&'a crate::lazer_play::samples::SampleKey),
    Named(&'a str),
    /// A `SampleInfo` with several lookup names, tried in order per skin.
    Names(&'a [&'a str]),
}

/// What the chain answers for a sample.
#[derive(Clone, Debug, PartialEq)]
pub enum SampleFound {
    /// `SampleVirtual`: answered, but nothing plays.
    Silent,
    /// The file (a stable key) and its bytes.
    File(String, Vec<u8>),
}

/// `AudioManager.Samples`: lazer's `Samples/` resources, by name, then
/// `.wav`, then `.mp3`.
fn resource_sample(dll: &ResourceDll, lookup: &str) -> Option<(String, Vec<u8>)> {
    ["", ".wav", ".mp3"].iter().find_map(|ext| {
        let path = format!("Samples/{lookup}{ext}");
        dll.read(&path).ok().flatten().map(|bytes| (format!("res:{path}"), bytes))
    })
}

impl SkinChain {
    /// The chain for a stack (top first) at `keys` columns. Pass the
    /// beatmap skin only when beatmap skins are enabled. Without
    /// `resources` the Classic fallback has no files.
    pub fn new(keys: usize, beatmap: Option<SkinSource>, layers: Vec<Layer>, resources: Option<Arc<ResourceDll>>) -> Self {
        let classic = || SkinSource::skin(SkinKind::Classic, Vec::new(), resources.clone());
        let is_builtin = |kind: SkinKind| layers.iter().any(|l| l.builtin && l.source.kind == SourceKind::Skin(kind));
        let any_legacy = layers.iter().any(|l| l.source.is_legacy());
        let top_legacy = layers.first().is_some_and(|l| l.source.is_legacy());
        let (has_classic, has_triangles) = (is_builtin(SkinKind::Classic), is_builtin(SkinKind::Triangles));

        let mut sources = Vec::new();
        if let Some(beatmap) = beatmap {
            let insert_classic = !top_legacy && provides_legacy_resources(&beatmap, keys);
            sources.push(beatmap);
            if insert_classic {
                sources.push(classic());
            }
        }
        let beatmap_sources = sources.len();
        sources.extend(layers.into_iter().map(|l| l.source));
        if any_legacy && !has_classic {
            sources.push(classic());
        }
        if !has_triangles {
            sources.push(SkinSource::skin(SkinKind::Triangles, Vec::new(), None));
        }
        SkinChain { keys, sources, beatmap_sources, resources }
    }

    /// `ISkinSource.GetSample` through the transformed chain. The beatmap
    /// provider answers only with beatmap hitsounds on
    /// (`BeatmapSkinProvidingContainer.AllowSampleLookup`).
    /// Lazer source: osu.Game/Skinning/{LegacySkin,LegacyBeatmapSkin,
    /// LegacySkinTransformer,ArgonSkin,TrianglesSkin}.cs and
    /// osu.Game.Rulesets.Mania/Skinning/Legacy/ManiaLegacySkinTransformer.cs.
    pub fn sample(&self, request: SampleRequest<'_>, beatmap_hitsounds: bool) -> Option<SampleFound> {
        self.sources.iter().enumerate()
            .filter(|&(i, _)| i >= self.beatmap_sources || beatmap_hitsounds)
            .find_map(|(_, s)| self.source_sample(s, request))
    }

    fn source_sample(&self, source: &SkinSource, request: SampleRequest<'_>) -> Option<SampleFound> {
        let own = |name: &str| {
            let file = source.sample_file(name)?;
            let key = match &file {
                Stored::Own(path) => format!("own:{}", path.display()),
                Stored::Resource(path) => format!("res:{path}"),
            };
            Some(SampleFound::File(key, source.read(&file)?))
        };
        let lookups = match request {
            SampleRequest::Hit(key) => key.lookup_names(),
            SampleRequest::Named(name) => vec![name.to_string()],
            SampleRequest::Names(names) => names.iter().map(|n| n.to_string()).collect(),
        };
        if source.is_legacy() {
            if let SampleRequest::Hit(key) = request {
                // Layered hit sounds never play in mania-native beatmaps.
                if key.layered {
                    return Some(SampleFound::Silent);
                }
                if source.kind == SourceKind::Beatmap && !key.use_beatmap_samples() {
                    return None;
                }
            }
            // `getFallbackSampleNames`: the name, then its last segment.
            let mut names: Vec<String> = lookups.iter()
                .flat_map(|n| [n.clone(), n.rsplit('/').next().unwrap_or(n).to_string()])
                .collect();
            if let SampleRequest::Hit(key) = request {
                if let Some(suffix) = key.suffix() {
                    // Only beatmap skins use custom sample banks.
                    let custom = source.kind == SourceKind::Beatmap;
                    names.retain(|n| n.ends_with(&suffix) == custom);
                }
                names.push(key.name.clone());
            }
            return names.iter().find_map(|n| own(n));
        }
        let dll = self.resources.as_deref();
        let argon = matches!(source.kind, SourceKind::Skin(SkinKind::Argon | SkinKind::ArgonPro));
        lookups.iter().find_map(|lookup| {
            own(lookup)
                .or_else(|| {
                    let lookup = lookup.replace("Gameplay/", "Gameplay/Argon/");
                    argon.then(|| resource_sample(dll?, &lookup)).flatten().map(|(k, b)| SampleFound::File(k, b))
                })
                .or_else(|| resource_sample(dll?, lookup).map(|(k, b)| SampleFound::File(k, b)))
        })
    }

    pub fn keys(&self) -> usize {
        self.keys
    }

    pub fn sources(&self) -> &[SkinSource] {
        &self.sources
    }

    /// `ISkinSource.GetTexture`: the first source with the texture.
    pub fn texture(&self, name: &str) -> Option<(usize, Texture)> {
        self.sources.iter().enumerate().find_map(|(i, s)| s.texture(name).map(|t| (i, t)))
    }

    /// `LegacySkinExtensions.GetTextures` through the chain: the first
    /// source with either the animation or the static texture supplies
    /// every frame.
    pub fn animation(&self, name: &str, animatable: bool) -> Option<(usize, Vec<Texture>)> {
        let i = self.sources.iter().position(|s| s.has_animation(name, animatable))?;
        Some((i, self.sources[i].frames(name, animatable)))
    }

    /// A mania setting through the chain (`ManiaSkinConfigurationLookup`):
    /// the first transformer that answers.
    pub fn mania_config(&self, lookup: ManiaLookup, column: usize) -> Option<Value> {
        self.sources.iter().find_map(|s| self.transformed_config(s, lookup, column))
    }

    fn transformed_config(&self, source: &SkinSource, lookup: ManiaLookup, column: usize) -> Option<Value> {
        let keys = self.keys;
        match transformer(source) {
            Transformer::Legacy => legacy_config(source, keys, lookup, column),
            Transformer::Classic => legacy_config(source, keys, lookup, column)
                .or((lookup == ManiaLookup::ColumnBackgroundColour).then_some(Value::Colour(BLACK))),
            Transformer::Argon { .. } => match lookup {
                ManiaLookup::LeftColumnSpacing | ManiaLookup::RightColumnSpacing => Some(Value::Float(1.0)),
                ManiaLookup::StagePaddingBottom | ManiaLookup::StagePaddingTop => Some(Value::Float(30.0)),
                ManiaLookup::ColumnWidth => {
                    Some(Value::Float(if is_special(keys, column) { 120.0 } else { 60.0 }))
                }
                ManiaLookup::ColumnBackgroundColour => Some(Value::Colour(argon_colour(keys, column))),
                _ => None,
            },
            Transformer::Triangles => (lookup == ManiaLookup::ColumnBackgroundColour).then(|| {
                let column = column % keys.max(1);
                if is_special(keys, column) {
                    return Value::Colour(TRIANGLES_SPECIAL);
                }
                let edge = column.min(keys.saturating_sub(1) - column);
                Value::Colour(if edge % 2 == 0 { TRIANGLES_ODD } else { TRIANGLES_EVEN })
            }),
        }
    }

    /// The results screen is outside the player's beatmap skin provider.
    pub fn results_sources(&self) -> impl Iterator<Item = (usize, &SkinSource)> {
        self.sources.iter().enumerate().skip(self.beatmap_sources)
    }

    /// lazer source: osu.Game/Skinning/{SkinnableContainer,LegacySkin,
    /// ArgonSkin,TrianglesSkin}.cs. The global results layout is separate
    /// from gameplay HUD components. Custom layouts are not emulated.
    pub fn results_layout(&self, enabled: bool) -> crate::lazer_play::select::results::ResultsLayout {
        use crate::lazer_play::select::results::ResultsLayout;
        if !enabled {
            return ResultsLayout::Original;
        }
        if self.results_sources().any(|(_, source)| source.has_layout(Target::Results)) {
            eprintln!("warning: custom lazer Results.json is unsupported, using the original results screen");
            return ResultsLayout::Original;
        }
        if self.results_sources().next().is_some_and(|(_, source)| source.is_legacy()) {
            ResultsLayout::Legacy
        } else {
            ResultsLayout::Argon
        }
    }

    /// A user layout (`UserSkinComponentLookup`, which every transformer
    /// passes to its skin): the first source whose `{target}.json` has an
    /// entry for the ruleset (`None` = global).
    pub fn user_layout(&self, target: Target, ruleset: Option<&str>, types: &dyn Types) -> Option<(usize, Vec<DrawableInfo>)> {
        self.sources.iter().enumerate().find_map(|(i, source)| {
            let layout = source.layout(target, types)?;
            layout.get(ruleset).map(|d| (i, d.to_vec()))
        })
    }

    /// Lazer source: osu.Game/Skinning/{SkinnableContainer,LegacySkin,
    /// LegacyBeatmapSkin}.cs and osu.Game.Rulesets.Mania/Skinning/Legacy/
    /// ManiaLegacySkinTransformer.cs. The default lookup follows the
    /// same chain after the complete user-layout lookup has failed.
    pub fn hud_default(&self, mania: bool) -> HudSkin {
        self.sources.iter().find_map(|source| {
            match transformer(source) {
                Transformer::Triangles => Some(HudSkin::Triangles),
                Transformer::Argon { .. } => Some(HudSkin::Argon),
                Transformer::Legacy | Transformer::Classic if mania => {
                    provides_legacy_resources(source, self.keys).then_some(HudSkin::Legacy)
                }
                Transformer::Legacy if source.kind == SourceKind::Beatmap => {
                    has_font(source, "ScorePrefix").then_some(HudSkin::Legacy)
                }
                Transformer::Legacy | Transformer::Classic => Some(HudSkin::Legacy),
            }
        }).unwrap_or(HudSkin::Triangles)
    }

    /// Who draws a mania component (`ManiaSkinComponentLookup`).
    pub fn component(&self, component: Component) -> Provider {
        for (i, source) in self.sources.iter().enumerate() {
            match transformer(source) {
                Transformer::Legacy | Transformer::Classic => {
                    if source.legacy_version().is_some() && has_key_texture(source, self.keys) {
                        return match component {
                            // Created inside LegacyStageBackground instead.
                            Component::HitTarget => Provider::Empty,
                            _ => Provider::Legacy(i),
                        };
                    }
                }
                Transformer::Argon { .. } => match component {
                    Component::StageForeground | Component::BarLine => {}
                    _ => return Provider::Argon(i),
                },
                Transformer::Triangles => {}
            }
        }
        Provider::Default
    }

    /// Who draws a judgement (`SkinComponentLookup<HitResult>`).
    pub fn judgement(&self, result: Judgement) -> Provider {
        for (i, source) in self.sources.iter().enumerate() {
            match transformer(source) {
                Transformer::Legacy | Transformer::Classic => {
                    let (lookup, default) = result.legacy();
                    let name = match legacy_config(source, self.keys, lookup, 0) {
                        Some(Value::Image(name)) => name,
                        _ => default.to_string(),
                    };
                    if source.has_animation(&name, true) {
                        return Provider::LegacyJudgement(i, name);
                    }
                }
                Transformer::Argon { pro } => {
                    return if pro && result >= Judgement::Great { Provider::Empty } else { Provider::Argon(i) };
                }
                Transformer::Triangles => {}
            }
        }
        Provider::Default
    }
}

/// `LegacySkin.lookupForMania`, when the skin allows mania lookups.
fn legacy_config(source: &SkinSource, keys: usize, lookup: ManiaLookup, column: usize) -> Option<Value> {
    if !source.allows_mania_config() {
        return None;
    }
    let version = source.legacy_version().unwrap_or(LATEST_VERSION);
    mania_lookup(&source.config.mania_for(keys), version, lookup, column)
}

/// `ManiaLegacySkinTransformer.hasKeyTexture`: the first column's key
/// image (or `mania-key1`) in this source alone.
fn has_key_texture(source: &SkinSource, keys: usize) -> bool {
    let name = match legacy_config(source, keys, ManiaLookup::KeyImage, 0) {
        Some(Value::Image(name)) => name,
        _ => "mania-key1".to_string(),
    };
    source.has_animation(&name, true)
}

/// `ManiaLegacySkinTransformer.IsProvidingLegacyResources`: a combo font
/// (`LegacySkinTransformer`, `HasFont(LegacyFont.Combo)`) or a key texture.
fn provides_legacy_resources(source: &SkinSource, keys: usize) -> bool {
    has_font(source, "ComboPrefix") || has_key_texture(source, keys)
}

/// Lazer source: osu.Game/Skinning/LegacySkinExtensions.cs, HasFont.
fn has_font(source: &SkinSource, prefix_key: &str) -> bool {
    let prefix = source.config.settings.get(prefix_key).map_or("score", String::as_str);
    source.texture(&format!("{prefix}-0")).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn files(dir: &Dir, names: &[(&str, &str)]) -> Vec<(String, PathBuf)> {
        std::fs::create_dir_all(&dir.0).unwrap();
        names
            .iter()
            .enumerate()
            .map(|(i, (name, text))| {
                let path = dir.0.join(format!("{i}"));
                std::fs::write(&path, text).unwrap();
                (name.to_string(), path)
            })
            .collect()
    }

    fn dir(tag: &str) -> Dir {
        Dir(std::env::temp_dir().join(format!("lazer-chain-{tag}-{}", std::process::id())))
    }

    fn layer(kind: SkinKind, files: Vec<(String, PathBuf)>) -> Layer {
        Layer { source: SkinSource::skin(kind, files, None), builtin: false }
    }

    fn builtin(kind: SkinKind) -> Layer {
        Layer { source: SkinSource::skin(kind, Vec::new(), None), builtin: true }
    }

    fn kinds(chain: &SkinChain) -> Vec<SourceKind> {
        chain.sources().iter().map(|s| s.kind).collect()
    }

    #[test]
    fn samples_follow_the_legacy_rules() {
        use crate::lazer_play::samples::SampleKey;
        let skin_dir = dir("samples");
        let set_dir = dir("samples-set");
        let skin = files(&skin_dir, &[("soft-hitnormal.wav", "skin"), ("soft-hitnormal2.wav", "skin2"), ("nightcore-kick.ogg", "kick")]);
        let set = files(&set_dir, &[("soft-hitnormal2.wav", "set2"), ("a.osu", "")]);
        let key = |custom_bank, layered| SampleKey {
            name: "hitnormal".into(), bank: "soft".into(), custom_bank, layered, filename: None,
        };
        let text = |found: Option<SampleFound>| match found {
            Some(SampleFound::File(_, bytes)) => String::from_utf8(bytes).unwrap(),
            Some(SampleFound::Silent) => "silent".into(),
            None => "none".into(),
        };
        let chain = SkinChain::new(4, Some(SkinSource::beatmap(set, "a.osu")), vec![layer(SkinKind::Legacy, skin)], None);
        // A user skin never uses the custom bank's suffix.
        assert_eq!(text(chain.sample(SampleRequest::Hit(&key(2, false)), false)), "skin");
        // With beatmap hitsounds, the beatmap's suffixed sample wins.
        assert_eq!(text(chain.sample(SampleRequest::Hit(&key(2, false)), true)), "set2");
        // Custom bank 0 does not use beatmap samples.
        assert_eq!(text(chain.sample(SampleRequest::Hit(&key(0, false)), true)), "skin");
        // Layered hit sounds never play in mania-native beatmaps.
        assert_eq!(text(chain.sample(SampleRequest::Hit(&key(0, true)), false)), "silent");
        // A plain sample falls back to its last segment, any extension.
        assert_eq!(text(chain.sample(SampleRequest::Named("Gameplay/nightcore-kick"), false)), "kick");
        assert_eq!(text(chain.sample(SampleRequest::Named("Gameplay/nightcore-hat"), false)), "none");
    }

    #[test]
    fn fallbacks_follow_all_sources() {
        use SkinKind::*;
        let k = |kind| SourceKind::Skin(kind);
        let chain = SkinChain::new(4, None, vec![layer(Legacy, Vec::new())], None);
        assert_eq!(kinds(&chain), [k(Legacy), k(Classic), k(Triangles)]);
        let chain = SkinChain::new(4, None, vec![builtin(Classic)], None);
        assert_eq!(kinds(&chain), [k(Classic), k(Triangles)]);
        let chain = SkinChain::new(4, None, vec![layer(Classic, Vec::new())], None);
        assert_eq!(kinds(&chain), [k(Classic), k(Classic), k(Triangles)]);
        let chain = SkinChain::new(4, None, vec![builtin(Triangles)], None);
        assert_eq!(kinds(&chain), [k(Triangles)]);
        let chain = SkinChain::new(4, None, vec![builtin(Argon), layer(Legacy, Vec::new())], None);
        assert_eq!(kinds(&chain), [k(Argon), k(Legacy), k(Classic), k(Triangles)]);
    }

    #[test]
    fn results_follow_the_global_skin_and_fall_back_for_any_custom_results_file() {
        use crate::lazer_play::select::results::ResultsLayout;
        use SkinKind::*;
        for kind in [Classic, Retro, Legacy, Argon, ArgonPro, Triangles] {
            let skin = layer(kind, vec![("MainHUDComponents.json".into(), PathBuf::new())]);
            let chain = SkinChain::new(4, None, vec![skin], None);
            assert_eq!(chain.results_layout(false), ResultsLayout::Original);
            assert_eq!(chain.results_layout(true), if kind.is_legacy() { ResultsLayout::Legacy } else { ResultsLayout::Argon });
        }
        let custom = layer(Legacy, vec![("results.JSON".into(), PathBuf::new())]);
        let chain = SkinChain::new(4, None, vec![builtin(Argon), custom], None);
        assert_eq!(chain.results_layout(true), ResultsLayout::Original);
    }

    #[test]
    fn beatmap_resources_insert_classic_under_non_legacy_skins() {
        let d = dir("beatmap");
        let set = files(&d, &[("mania-key1.png", ""), ("a.osu", "[General]\n")]);
        let chain = SkinChain::new(4, Some(SkinSource::beatmap(set.clone(), "a.osu")), vec![builtin(SkinKind::Argon)], None);
        assert_eq!(chain.sources()[1].kind, SourceKind::Skin(SkinKind::Classic));
        assert_eq!(chain.results_layout(true), crate::lazer_play::select::results::ResultsLayout::Argon);
        let chain = SkinChain::new(4, Some(SkinSource::beatmap(set, "a.osu")), vec![layer(SkinKind::Legacy, Vec::new())], None);
        assert_eq!(chain.sources()[1].kind, SourceKind::Skin(SkinKind::Legacy));
        // Beatmap skins never provide mania components, only judgements.
        assert_eq!(chain.component(Component::Note), Provider::Default);
    }

    #[test]
    fn legacy_components_need_their_own_key_texture() {
        let d = dir("key");
        let with_key = files(&d, &[("mania-key1@2x.png", ""), ("mania-hit300.png", "")]);
        let chain = SkinChain::new(4, None, vec![layer(SkinKind::Legacy, with_key)], None);
        assert_eq!(chain.component(Component::Note), Provider::Legacy(0));
        assert_eq!(chain.component(Component::HitTarget), Provider::Empty);
        assert_eq!(chain.judgement(Judgement::Great), Provider::LegacyJudgement(0, "mania-hit300".into()));
        assert_eq!(chain.judgement(Judgement::Perfect), Provider::Default);

        let d2 = dir("custom");
        let custom = files(&d2, &[("skin.ini", "[Mania]\nKeys: 4\nKeyImage0: k/a\nHit300: j\n"), ("k/a-0.png", ""), ("j.png", "")]);
        let chain = SkinChain::new(4, None, vec![layer(SkinKind::Legacy, custom)], None);
        assert_eq!(chain.component(Component::KeyArea), Provider::Legacy(0));
        assert_eq!(chain.judgement(Judgement::Great), Provider::LegacyJudgement(0, "j".into()));
        // The custom name only exists for 4K.
        let chain7 = SkinChain::new(7, None, vec![layer(SkinKind::Legacy, files(&d2, &[("k/a-0.png", "")]))], None);
        assert_eq!(chain7.component(Component::KeyArea), Provider::Default);
    }

    #[test]
    fn argon_provides_all_but_foreground_and_barline() {
        let chain = SkinChain::new(4, None, vec![builtin(SkinKind::ArgonPro)], None);
        assert_eq!(chain.component(Component::Note), Provider::Argon(0));
        assert_eq!(chain.component(Component::BarLine), Provider::Default);
        assert_eq!(chain.judgement(Judgement::Great), Provider::Empty);
        assert_eq!(chain.judgement(Judgement::Good), Provider::Argon(0));
    }

    #[test]
    fn settings_come_from_the_first_answering_transformer() {
        let chain = SkinChain::new(7, None, vec![builtin(SkinKind::Argon), layer(SkinKind::Legacy, Vec::new())], None);
        assert_eq!(chain.mania_config(ManiaLookup::ColumnWidth, 3), Some(Value::Float(120.0)));
        assert_eq!(chain.mania_config(ManiaLookup::ColumnBackgroundColour, 3), Some(Value::Colour(ARGON_SPECIAL)));
        assert_eq!(chain.mania_config(ManiaLookup::HitPosition, 0), Some(Value::Float((480.0 - 402.0) * 1.6)));
        let triangles = SkinChain::new(4, None, vec![builtin(SkinKind::Triangles)], None);
        assert_eq!(triangles.mania_config(ManiaLookup::ColumnBackgroundColour, 0), Some(Value::Colour(TRIANGLES_ODD)));
        assert_eq!(triangles.mania_config(ManiaLookup::ColumnBackgroundColour, 1), Some(Value::Colour(TRIANGLES_EVEN)));
        assert_eq!(triangles.mania_config(ManiaLookup::HitPosition, 0), None);
        let classic = SkinChain::new(4, None, vec![builtin(SkinKind::Classic)], None);
        assert_eq!(classic.mania_config(ManiaLookup::ColumnBackgroundColour, 0), Some(Value::Colour(BLACK)));
    }

    #[test]
    fn argon_colours_cover_every_layout() {
        assert_eq!(argon_colour(4, 2), ARGON_PINK);
        assert_eq!(argon_colour(7, 3), ARGON_SPECIAL);
        assert_eq!(argon_colour(11, 5), ARGON_SPECIAL);
        assert_eq!(argon_colour(12, 7), ARGON_ORANGE);
    }
}
