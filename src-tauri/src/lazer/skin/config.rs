//! lazer's skin configuration: `skin.ini` decoded by `LegacySkinDecoder`
//! and `LegacyManiaSkinDecoder` over the shared `LegacyDecoder` line rules
//! (lazer `osu.Game/Skinning/LegacySkinDecoder.cs`,
//! `osu.Game/Skinning/LegacyManiaSkinDecoder.cs`,
//! `osu.Game/Beatmaps/Formats/LegacyDecoder.cs`), and the mania lookups of
//! `osu.Game/Skinning/LegacySkin.cs` (`lookupForMania`).
//!
//! Kept: name, author, version, the generic setting dictionary, the
//! colours and the `[Mania]` sections, in lazer's dictionary order (the
//! importer writes them back out). A line lazer fails to parse is skipped
//! exactly as lazer skips it, including a `[Mania]` line that stays pending
//! and keeps failing until the next section.

use std::borrow::Cow;

pub type Colour = [u8; 4];

/// A .NET `Dictionary<string, T>` in enumeration order: new keys append,
/// assigning an existing key keeps its place.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderedMap<V>(Vec<(String, V)>);

impl<V> Default for OrderedMap<V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<V> OrderedMap<V> {
    pub fn insert(&mut self, key: String, value: V) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn get(&self, key: &str) -> Option<&V> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &V)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }
}

/// lazer `LegacySkin.STABLE_MAGIC_SCALE_FACTOR` (x480 → x768).
pub const STABLE_MAGIC_SCALE_FACTOR: f32 = 1.6;
/// lazer `SkinConfiguration.LATEST_VERSION`.
pub const LATEST_VERSION: f64 = 2.7;
/// lazer `LegacyManiaSkinConfiguration.DEFAULT_COLUMN_SIZE`.
pub const DEFAULT_COLUMN_SIZE: f32 = 30.0 * STABLE_MAGIC_SCALE_FACTOR;
const DEFAULT_HIT_POSITION: f32 = (480.0 - 402.0) * STABLE_MAGIC_SCALE_FACTOR;
/// Not a lazer rule: a `Keys` value above this is treated as unparseable
/// so a hostile skin cannot make the decoder allocate huge arrays. No
/// beatmap has that many columns.
const MAX_KEYS: i32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Metadata,
    Colours,
    CatchTheBeat,
    Mania,
    /// Any other section name lazer's `Section` enum knows, or a number.
    Other,
}

/// `Enum.TryParse(name, out section)`: names are case-sensitive, numbers
/// select by value, and a failed parse leaves the default (`General`).
fn parse_section(name: &str) -> Section {
    const NAMES: [&str; 12] = [
        "General", "Editor", "Metadata", "Difficulty", "Events", "TimingPoints", "Colours",
        "HitObjects", "Variables", "Fonts", "CatchTheBeat", "Mania",
    ];
    let name = name.trim();
    let index = match name.parse::<i64>() {
        Ok(n) => n,
        Err(_) => match NAMES.iter().position(|n| *n == name) {
            Some(i) => i as i64,
            None => return Section::General,
        },
    };
    match index {
        0 => Section::General,
        2 => Section::Metadata,
        6 => Section::Colours,
        10 => Section::CatchTheBeat,
        11 => Section::Mania,
        _ => Section::Other,
    }
}

/// `StreamReader.ReadLine` splitting: `\r\n`, `\n` or `\r`.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let s = rest?;
        if s.is_empty() {
            rest = None;
            return None;
        }
        match s.find(['\r', '\n']) {
            Some(i) => {
                let skip = if s[i..].starts_with("\r\n") { 2 } else { 1 };
                rest = Some(&s[i + skip..]);
                Some(&s[..i])
            }
            None => {
                rest = None;
                Some(s)
            }
        }
    })
}

/// `LegacyDecoder.ParseStreamInto`: every line that survives the skip,
/// comment and section rules, with the section it belongs to; `None`
/// marks a section header (`OnBeginNewSection`).
fn for_each_line(text: &str, mut on_line: impl FnMut(Option<(Section, &str)>)) {
    let mut section = Section::General;
    for line in lines(text) {
        if line.trim().is_empty() || line.trim_start().starts_with("//") {
            continue;
        }
        let mut line = line;
        if section != Section::Metadata {
            if let Some(i) = line.find("//").filter(|&i| i > 0) {
                line = &line[..i];
            }
        }
        let line = line.trim_end();
        if line.len() >= 2 && line.starts_with('[') && line.ends_with(']') {
            section = parse_section(&line[1..line.len() - 1]);
            on_line(None);
            continue;
        }
        on_line(Some((section, line)));
    }
}

/// `LegacyDecoder.SplitKeyVal`: split at the first `:`, both sides trimmed.
fn split_key_val(line: &str) -> (&str, &str) {
    match line.split_once(':') {
        Some((k, v)) => (k.trim(), v.trim()),
        None => (line.trim(), ""),
    }
}

/// .NET `int.Parse` (`NumberStyles.Integer`).
fn parse_int(s: &str) -> Option<i32> {
    s.trim().parse().ok()
}

/// .NET `float.Parse` with the invariant culture (`NumberStyles.Float |
/// AllowThousands`): group separators may appear in the integer part.
fn parse_float(s: &str) -> Option<f32> {
    let s = s.trim();
    let int_end = s.find(['.', 'e', 'E']).unwrap_or(s.len());
    if s[int_end..].contains(',') {
        return None;
    }
    let cleaned = format!("{}{}", s[..int_end].replace(',', ""), &s[int_end..]);
    cleaned.parse().ok()
}

/// .NET `float.TryParse` with `NumberStyles.Float` (no group separators).
fn try_parse_float(s: &str) -> Option<f32> {
    s.trim().parse().ok()
}

/// .NET `byte.Parse` (`NumberStyles.Integer`).
fn parse_byte(s: &str) -> Option<u8> {
    s.trim().parse::<i64>().ok().and_then(|v| u8::try_from(v).ok())
}

/// `Enum.TryParse` for a non-flags enum: a defined name (case-sensitive)
/// or any number.
fn parse_enum(s: &str, names: &[(&str, i32)]) -> Option<i32> {
    let s = s.trim();
    s.parse().ok().or_else(|| names.iter().find(|(n, _)| *n == s).map(|&(_, v)| v))
}

/// `LegacyDecoder.HandleColours` for a custom colour: the line's key maps
/// to an `R,G,B[,A]` colour. `None` when lazer throws.
fn parse_colour(line: &str, allow_alpha: bool) -> Option<(&str, Colour)> {
    let (key, value) = split_key_val(line);
    let parts: Vec<&str> = value.split(',').collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let alpha = if allow_alpha && parts.len() == 4 { parse_byte(parts[3])? } else { 255 };
    Some((key, [parse_byte(parts[0])?, parse_byte(parts[1])?, parse_byte(parts[2])?, alpha]))
}

/// `HandleColours`: `Combo1`…`Combo8` are combo colours.
fn is_combo_key(key: &str) -> bool {
    key.strip_prefix("Combo")
        .and_then(|n| n.trim().parse::<i32>().ok())
        .is_some_and(|n| (1..=8).contains(&n))
}

/// lazer `osu.Game/Skinning/LegacyManiaSkinConfiguration.cs`.
#[derive(Debug, Clone, PartialEq)]
pub struct ManiaConfig {
    pub keys: usize,
    pub column_line_width: Vec<f32>,
    pub column_spacing: Vec<f32>,
    pub column_width: Vec<f32>,
    pub explosion_width: Vec<f32>,
    pub hold_note_light_width: Vec<f32>,
    pub width_for_note_height_scale: f32,
    pub hit_position: f32,
    pub light_position: f32,
    pub combo_position: f32,
    pub score_position: f32,
    pub barline_height: f32,
    pub show_judgement_line: bool,
    pub keys_under_notes: bool,
    pub light_frame_per_second: i32,
    pub note_body_style: Option<i32>,
    pub special_style: Option<i32>,
    pub column_start: f32,
    pub column_right: f32,
    pub upside_down: bool,
    pub separate_score: bool,
    pub split_stages: bool,
    pub stage_separation: f32,
    pub combo_burst_style: Option<i32>,
    pub custom_colours: OrderedMap<Colour>,
    pub image_lookups: OrderedMap<String>,
    pub flip_settings: OrderedMap<String>,
}

/// `LegacyNoteBodyStyle` (`Repeat = 1` is commented out in lazer).
pub const NOTE_BODY_STRETCH: i32 = 0;
pub const NOTE_BODY_REPEAT_BOTTOM: i32 = 3;
const NOTE_BODY_STYLES: [(&str, i32); 4] =
    [("Stretch", 0), ("RepeatTop", 2), ("RepeatBottom", 3), ("RepeatTopAndBottom", 4)];
const SPECIAL_STYLES: [(&str, i32); 3] = [("None", 0), ("Left", 1), ("Right", 2)];
const COMBO_BURST_STYLES: [(&str, i32); 3] = [("Left", 0), ("Right", 1), ("Both", 2)];

impl ManiaConfig {
    pub fn new(keys: usize) -> Self {
        Self {
            keys,
            column_line_width: vec![2.0; keys + 1],
            column_spacing: vec![0.0; keys.saturating_sub(1)],
            column_width: vec![DEFAULT_COLUMN_SIZE; keys],
            explosion_width: vec![0.0; keys],
            hold_note_light_width: vec![0.0; keys],
            width_for_note_height_scale: 0.0,
            hit_position: DEFAULT_HIT_POSITION,
            light_position: (480.0 - 413.0) * STABLE_MAGIC_SCALE_FACTOR,
            combo_position: 111.0 * STABLE_MAGIC_SCALE_FACTOR,
            score_position: 300.0 * STABLE_MAGIC_SCALE_FACTOR,
            barline_height: 1.2,
            show_judgement_line: true,
            keys_under_notes: false,
            light_frame_per_second: 60,
            note_body_style: None,
            special_style: None,
            column_start: 136.0,
            column_right: 19.0,
            upside_down: false,
            separate_score: true,
            split_stages: false,
            stage_separation: 40.0,
            combo_burst_style: None,
            custom_colours: OrderedMap::default(),
            image_lookups: OrderedMap::default(),
            flip_settings: OrderedMap::default(),
        }
    }

    pub fn minimum_column_width(&self) -> f32 {
        self.column_width.iter().copied().fold(f32::INFINITY, f32::min)
    }

    /// One pending line (`flushPendingLines`); `None` where lazer throws.
    fn apply(&mut self, line: &str) -> Option<()> {
        let scale = STABLE_MAGIC_SCALE_FACTOR;
        let (key, value) = split_key_val(line);
        match key {
            "ColumnLineWidth" => parse_array(value, &mut self.column_line_width, false),
            "ColumnSpacing" => parse_array(value, &mut self.column_spacing, true),
            "ColumnWidth" => parse_array(value, &mut self.column_width, true),
            "BarlineHeight" => self.barline_height = parse_float(value)?,
            "HitPosition" => self.hit_position = (480.0 - parse_float(value)?.clamp(240.0, 480.0)) * scale,
            "LightPosition" => self.light_position = (480.0 - parse_float(value)?) * scale,
            "ComboPosition" => self.combo_position = parse_float(value)? * scale,
            "ScorePosition" => self.score_position = parse_float(value)? * scale,
            "JudgementLine" => self.show_judgement_line = value == "1",
            "KeysUnderNotes" => self.keys_under_notes = value == "1",
            "LightingNWidth" => parse_array(value, &mut self.explosion_width, true),
            "LightingLWidth" => parse_array(value, &mut self.hold_note_light_width, true),
            "NoteBodyStyle" => {
                if let Some(style) = parse_enum(value, &NOTE_BODY_STYLES) {
                    self.note_body_style = Some(style);
                }
            }
            "WidthForNoteHeightScale" => self.width_for_note_height_scale = parse_float(value)? * scale,
            "LightFramePerSecond" => {
                let fps = parse_int(value)?;
                self.light_frame_per_second = if fps > 0 { fps } else { 24 };
            }
            "SpecialStyle" => {
                if let Some(style) = parse_enum(value, &SPECIAL_STYLES) {
                    self.special_style = Some(style);
                }
            }
            "ColumnStart" => self.column_start = parse_float(value)?,
            "ColumnRight" => self.column_right = parse_float(value)?,
            "UpsideDown" => self.upside_down = value == "1",
            "SeparateScore" => self.separate_score = value == "1",
            "SplitStages" => self.split_stages = value == "1",
            "StageSeparation" => self.stage_separation = parse_float(value)?,
            "ComboBurstStyle" => {
                if let Some(style) = parse_enum(value, &COMBO_BURST_STYLES) {
                    self.combo_burst_style = Some(style);
                }
            }
            // A `Colour…` key is never a `Combo<n>` key, so it is a custom colour.
            k if k.starts_with("Colour") => {
                let (key, colour) = parse_colour(line, true)?;
                self.custom_colours.insert(key.to_string(), colour);
            }
            k if ["NoteImage", "KeyImage", "Hit", "Stage", "Lighting"].iter().any(|p| k.starts_with(p))
                || k == "WarningArrow" =>
            {
                self.image_lookups.insert(k.to_string(), value.to_string());
            }
            k if k.starts_with("KeyFlipWhenUpsideDown") || k.starts_with("NoteFlipWhenUpsideDown") => {
                self.flip_settings.insert(k.to_string(), value.to_string());
            }
            _ => {}
        }
        Some(())
    }
}

/// `parseArrayValue`: unparseable entries read as zero; extra entries are
/// dropped.
fn parse_array(value: &str, out: &mut [f32], apply_scale: bool) {
    for (slot, entry) in out.iter_mut().zip(value.split(',')) {
        let v = try_parse_float(entry).unwrap_or(0.0);
        *slot = if apply_scale { v * STABLE_MAGIC_SCALE_FACTOR } else { v };
    }
}

/// lazer `osu.Game/Skinning/SkinConfiguration.cs`.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinConfig {
    pub name: String,
    pub creator: String,
    /// `LegacyVersion` (a decimal in lazer; only compared against 2.5).
    pub legacy_version: f64,
    /// The same decimal as .NET prints it (`2.50` keeps its scale).
    pub version_text: String,
    pub is_latest_version: bool,
    /// `ConfigDictionary`: every other key of every non-colour section.
    pub settings: OrderedMap<String>,
    pub custom_combo_colours: Vec<Colour>,
    pub custom_colours: OrderedMap<Colour>,
    /// `[Mania]` sections, first per key count.
    pub mania: Vec<ManiaConfig>,
}

impl SkinConfig {
    /// A skin without a configuration file (lazer `Skin` constructor).
    pub fn without_file() -> Self {
        let mut config = Self::with_version(LATEST_VERSION, "2.7");
        config.is_latest_version = true;
        config
    }

    /// `LegacySkinDecoder.CreateTemplateObject`: the state before a file
    /// is decoded.
    pub fn template() -> Self {
        Self::with_version(1.0, "1.0")
    }

    pub(crate) fn with_version(legacy_version: f64, text: &str) -> Self {
        Self {
            name: String::new(),
            creator: String::new(),
            legacy_version,
            version_text: text.to_string(),
            is_latest_version: false,
            settings: OrderedMap::default(),
            custom_combo_colours: Vec::new(),
            custom_colours: OrderedMap::default(),
            mania: Vec::new(),
        }
    }

    pub(crate) fn set_version(&mut self, legacy_version: f64, text: &str) {
        self.legacy_version = legacy_version;
        self.version_text = text.to_string();
    }

    /// Decode a configuration file into this one, as `LegacySkin`'s
    /// `ParseConfigurationStream` does: the general decoder, then the
    /// mania decoder over the same text.
    pub fn decode_into(&mut self, text: &str) {
        for_each_line(text, |line| {
            if let Some((section, line)) = line {
                self.general_line(section, line);
            }
        });
        self.decode_mania(text);
    }

    fn general_line(&mut self, section: Section, line: &str) {
        match section {
            Section::Colours => return self.colour_line(line, false),
            // The osu!catch section only holds colours.
            Section::CatchTheBeat => return self.colour_line(line, true),
            _ => {}
        }
        let (key, value) = split_key_val(line);
        if section == Section::General {
            match key {
                "Name" => return self.name = value.to_string(),
                "Author" => return self.creator = value.to_string(),
                "Version" => {
                    if value == "latest" {
                        self.set_version(LATEST_VERSION, "2.7");
                        self.is_latest_version = true;
                    } else if let Some((v, text)) = parse_version(value) {
                        self.set_version(v, &text);
                        self.is_latest_version = false;
                    }
                    return;
                }
                _ => {}
            }
        }
        if !key.is_empty() {
            self.settings.insert(key.to_string(), value.to_string());
        }
    }

    /// `HandleColours` into the skin: combo colours append, others are
    /// custom colours. A malformed line is skipped.
    fn colour_line(&mut self, line: &str, allow_alpha: bool) {
        if let Some((key, colour)) = parse_colour(line, allow_alpha) {
            if is_combo_key(key) {
                self.custom_combo_colours.push(colour);
            } else {
                self.custom_colours.insert(key.to_string(), colour);
            }
        }
    }

    /// `LegacyManiaSkinDecoder`: lines are held until a `Keys` line names
    /// the section's key count; a duplicate key count decodes into a
    /// discarded configuration.
    fn decode_mania(&mut self, text: &str) {
        enum Target {
            Kept(usize),
            Discarded(ManiaConfig),
        }
        let mania = &mut self.mania;
        let mut pending: Vec<String> = Vec::new();
        let mut target: Option<Target> = None;
        for_each_line(text, |line| {
            let Some((section, line)) = line else {
                pending.clear();
                target = None;
                return;
            };
            if section != Section::Mania {
                return;
            }
            let (key, value) = split_key_val(line);
            if key == "Keys" {
                let Some(keys) = parse_int(value).filter(|k| (1..=MAX_KEYS).contains(k)) else {
                    return;
                };
                let keys = keys as usize;
                target = Some(if mania.iter().any(|c| c.keys == keys) {
                    Target::Discarded(ManiaConfig::new(keys))
                } else {
                    mania.push(ManiaConfig::new(keys));
                    Target::Kept(mania.len() - 1)
                });
            } else {
                pending.push(line.to_string());
            }
            let Some(target) = target.as_mut() else { return };
            let config = match target {
                Target::Kept(i) => &mut mania[*i],
                Target::Discarded(c) => c,
            };
            // A line lazer fails on aborts the flush and stays pending.
            if pending.iter().all(|line| config.apply(line).is_some()) {
                pending.clear();
            }
        });
    }

    /// The `[Mania]` configuration for a key count; a fresh default when
    /// the skin has none (`lookupForMania` creates one the same way).
    pub fn mania_for(&self, keys: usize) -> Cow<'_, ManiaConfig> {
        match self.mania.iter().find(|c| c.keys == keys) {
            Some(c) => Cow::Borrowed(c),
            None => Cow::Owned(ManiaConfig::new(keys)),
        }
    }
}

/// `decimal.TryParse(value, NumberStyles.AllowDecimalPoint, invariant)`,
/// with the decimal as .NET prints it back: no leading zeros, trailing
/// fraction digits kept.
fn parse_version(s: &str) -> Option<(f64, String)> {
    let digits = s.chars().filter(char::is_ascii_digit).count();
    let dots = s.chars().filter(|&c| c == '.').count();
    if digits == 0 || dots > 1 || digits + dots != s.len() {
        return None;
    }
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let text = if frac.is_empty() { int.to_string() } else { format!("{int}.{frac}") };
    Some((s.parse().ok()?, text))
}

/// lazer `LegacyManiaSkinConfigurationLookups`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManiaLookup {
    ColumnWidth,
    LightImage,
    HitPosition,
    ComboPosition,
    ScorePosition,
    LightPosition,
    StagePaddingTop,
    StagePaddingBottom,
    HitTargetImage,
    ShowJudgementLine,
    KeyImage,
    KeyImageDown,
    NoteImage,
    HoldNoteHeadImage,
    HoldNoteTailImage,
    HoldNoteBodyImage,
    HoldNoteLightImage,
    WidthForNoteHeightScale,
    ExplosionImage,
    ColumnLineColour,
    JudgementLineColour,
    ColumnBackgroundColour,
    ColumnLightColour,
    ComboBreakColour,
    MinimumColumnWidth,
    LeftStageImage,
    RightStageImage,
    BottomStageImage,
    BarLineHeight,
    BarLineColour,
    Hit300g,
    Hit300,
    Hit200,
    Hit100,
    Hit50,
    Hit0,
    KeysUnderNotes,
    NoteBodyStyle,
    LightFramePerSecond,
    LeftColumnSpacing,
    RightColumnSpacing,
    LeftLineWidth,
    RightLineWidth,
    ExplosionScale,
    HoldNoteLightScale,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Float(f32),
    Bool(bool),
    Int(i32),
    Image(String),
    Colour(Colour),
    NoteBodyStyle(i32),
}

/// `LegacySkin.lookupForMania` for one column; `version` is the skin's
/// `LegacyVersion`. `None` = not provided (the lookup moves on to the next
/// skin), including column indices lazer would crash on.
pub fn mania_lookup(config: &ManiaConfig, version: f64, lookup: ManiaLookup, column: usize) -> Option<Value> {
    use ManiaLookup as L;
    let image = |name: String| config.image_lookups.get(&name).cloned().map(Value::Image);
    let colour = |name: String| config.custom_colours.get(&name).copied().map(Value::Colour);
    let float = |v: Option<&f32>| v.copied().map(Value::Float);
    let scale_of = |width: &[f32]| {
        if version < 2.5 {
            return Some(Value::Float(1.0));
        }
        let own = *width.get(column)?;
        let w = if own != 0.0 { own } else { *config.column_width.get(column)? };
        Some(Value::Float(w / DEFAULT_COLUMN_SIZE))
    };
    match lookup {
        L::ColumnWidth => float(config.column_width.get(column)),
        L::WidthForNoteHeightScale => {
            let w = config.width_for_note_height_scale;
            Some(Value::Float(if w <= 0.0 { config.minimum_column_width() } else { w }))
        }
        L::HitPosition => Some(Value::Float(config.hit_position)),
        L::ComboPosition => Some(Value::Float(config.combo_position)),
        L::ScorePosition => Some(Value::Float(config.score_position)),
        L::LightPosition => Some(Value::Float(config.light_position)),
        L::ShowJudgementLine => Some(Value::Bool(config.show_judgement_line)),
        L::ExplosionImage => image("LightingN".into()),
        L::ColumnLineColour => colour("ColourColumnLine".into()),
        L::JudgementLineColour => colour("ColourJudgementLine".into()),
        L::ColumnBackgroundColour => colour(format!("Colour{}", column + 1)),
        L::ColumnLightColour => colour(format!("ColourLight{}", column + 1)),
        L::ComboBreakColour => colour("ColourBreak".into()),
        L::BarLineColour => colour("ColourBarline".into()),
        L::MinimumColumnWidth => Some(Value::Float(config.minimum_column_width())),
        L::BarLineHeight => Some(Value::Float(config.barline_height)),
        L::NoteBodyStyle => Some(Value::NoteBodyStyle(match config.note_body_style {
            Some(style) => style,
            None if version < 2.5 => NOTE_BODY_STRETCH,
            None => NOTE_BODY_REPEAT_BOTTOM,
        })),
        L::NoteImage => image(format!("NoteImage{column}")),
        L::HoldNoteHeadImage => image(format!("NoteImage{column}H")),
        L::HoldNoteTailImage => image(format!("NoteImage{column}T")),
        L::HoldNoteBodyImage => image(format!("NoteImage{column}L")),
        L::HoldNoteLightImage => image("LightingL".into()),
        L::KeyImage => image(format!("KeyImage{column}")),
        L::KeyImageDown => image(format!("KeyImage{column}D")),
        L::LeftStageImage => image("StageLeft".into()),
        L::RightStageImage => image("StageRight".into()),
        L::BottomStageImage => image("StageBottom".into()),
        L::LightImage => image("StageLight".into()),
        L::HitTargetImage => image("StageHint".into()),
        L::Hit0 => image("Hit0".into()),
        L::Hit50 => image("Hit50".into()),
        L::Hit100 => image("Hit100".into()),
        L::Hit200 => image("Hit200".into()),
        L::Hit300 => image("Hit300".into()),
        L::Hit300g => image("Hit300g".into()),
        L::KeysUnderNotes => Some(Value::Bool(config.keys_under_notes)),
        L::LightFramePerSecond => Some(Value::Int(config.light_frame_per_second)),
        L::LeftColumnSpacing => match column {
            0 => Some(Value::Float(0.0)),
            c => config.column_spacing.get(c - 1).map(|s| Value::Float(s / 2.0)),
        },
        L::RightColumnSpacing => match column {
            c if c == config.column_spacing.len() => Some(Value::Float(0.0)),
            c => config.column_spacing.get(c).map(|s| Value::Float(s / 2.0)),
        },
        L::LeftLineWidth => float(config.column_line_width.get(column)),
        L::RightLineWidth => float(config.column_line_width.get(column + 1)),
        L::ExplosionScale => scale_of(&config.explosion_width),
        L::HoldNoteLightScale => scale_of(&config.hold_note_light_width),
        L::StagePaddingTop | L::StagePaddingBottom => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(text: &str) -> SkinConfig {
        let mut config = SkinConfig::template();
        config.decode_into(text);
        config
    }

    #[test]
    fn general_section_reads_metadata_and_version() {
        let c = decode("\u{feff}[General]\r\nName: Foo // note\r\nAuthor:Bar\r\nVersion: 2.5\r\nComboPrefix: fonts\\c\r\n");
        assert_eq!((c.name.as_str(), c.creator.as_str(), c.legacy_version), ("Foo", "Bar", 2.5));
        assert_eq!(c.settings.get("ComboPrefix").map(String::as_str), Some("fonts\\c"));
        assert_eq!(decode("Version: latest").legacy_version, LATEST_VERSION);
        assert_eq!(decode("Version: 2,5").legacy_version, 1.0);
        assert_eq!(decode("Version: -1").legacy_version, 1.0);
    }

    #[test]
    fn unknown_sections_fall_back_to_general() {
        let c = decode("[Mania]\nKeys: 4\n[Nonsense]\nName: X\n");
        assert_eq!(c.name, "X");
    }

    #[test]
    fn mania_lines_wait_for_keys_and_scale() {
        let c = decode("[Mania]\nHitPosition: 402\nColumnWidth: 40,x,50\nKeys: 2\nColumnLineWidth: 3\n");
        let m = c.mania_for(2);
        assert_eq!(m.hit_position, (480.0 - 402.0) * 1.6);
        assert_eq!(m.column_width, vec![40.0 * 1.6, 0.0]);
        assert_eq!(m.column_line_width, vec![3.0, 2.0, 2.0]);
    }

    #[test]
    fn duplicate_key_counts_keep_the_first_section() {
        let c = decode("[Mania]\nKeys: 4\nHitPosition: 400\n[Mania]\nKeys: 4\nHitPosition: 300\n");
        assert_eq!(c.mania.len(), 1);
        assert_eq!(c.mania[0].hit_position, 80.0 * 1.6);
    }

    #[test]
    fn a_bad_line_blocks_the_rest_of_its_section() {
        let c = decode("[Mania]\nKeys: 4\nComboPosition: 10\nScorePosition: abc\nComboPosition: 20\n[Mania]\nKeys: 7\nComboPosition: 30\n");
        assert_eq!(c.mania_for(4).combo_position, 10.0 * 1.6);
        assert_eq!(c.mania_for(4).score_position, 300.0 * 1.6);
        assert_eq!(c.mania_for(7).combo_position, 30.0 * 1.6);
    }

    #[test]
    fn mania_images_colours_and_enums() {
        let c = decode("[Mania]\nKeys: 4\nNoteImage0: n\\a\nHit300g: g\nStageSeparation: 5\nColour1: 1,2,3,4\nNoteBodyStyle: RepeatTop\nColourLight1: 9,9\nKeysUnderNotes: 1\n");
        let m = c.mania_for(4);
        assert_eq!(m.image_lookups.get("NoteImage0").map(String::as_str), Some("n\\a"));
        assert_eq!(m.image_lookups.get("Hit300g").map(String::as_str), Some("g"));
        assert!(!m.image_lookups.contains_key("StageSeparation"));
        assert_eq!(m.custom_colours.get("Colour1"), Some(&[1, 2, 3, 4]));
        assert_eq!(m.note_body_style, Some(2));
        // A two-component colour throws in lazer and blocks what follows.
        assert!(!m.custom_colours.contains_key("ColourLight1"));
        assert!(!m.keys_under_notes);
    }

    #[test]
    fn lookups_follow_lazer_defaults() {
        let m = ManiaConfig::new(4);
        assert_eq!(mania_lookup(&m, 2.7, ManiaLookup::NoteBodyStyle, 0), Some(Value::NoteBodyStyle(3)));
        assert_eq!(mania_lookup(&m, 2.4, ManiaLookup::NoteBodyStyle, 0), Some(Value::NoteBodyStyle(0)));
        assert_eq!(mania_lookup(&m, 2.4, ManiaLookup::ExplosionScale, 0), Some(Value::Float(1.0)));
        assert_eq!(mania_lookup(&m, 2.7, ManiaLookup::ExplosionScale, 0), Some(Value::Float(1.0)));
        assert_eq!(mania_lookup(&m, 2.7, ManiaLookup::LeftColumnSpacing, 0), Some(Value::Float(0.0)));
        assert_eq!(mania_lookup(&m, 2.7, ManiaLookup::RightColumnSpacing, 3), Some(Value::Float(0.0)));
        assert_eq!(mania_lookup(&m, 2.7, ManiaLookup::KeyImage, 0), None);
        assert_eq!(mania_lookup(&m, 2.7, ManiaLookup::StagePaddingTop, 0), None);
    }
}
