//! lazer skin layout files (`{target}.json`), read as lazer reads them
//! (lazer `osu.Game/Skinning/Skin.cs`: `parseLayoutInfo`, `applyMigration`,
//! `isValidDrawable`; `SkinLayoutInfo.cs`; `SerialisedDrawableInfo.cs`).
//!
//! The file is taken as a `SkinLayoutInfo` object, else as the bare
//! list of drawables lazer's version-0 format holds (all global). Any conversion lazer fails on
//! (an unresolvable type name, a wrong value type, a null entry) drops the
//! whole file. JSON is read strictly; lazer writes it strictly.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::lazer::types::TypeKey;

/// lazer `GlobalSkinnableContainers`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    MainHUDComponents,
    SongSelect,
    Playfield,
    Results,
}

impl Target {
    pub const ALL: [Target; 4] = [Target::MainHUDComponents, Target::SongSelect, Target::Playfield, Target::Results];

    pub fn file_name(self) -> &'static str {
        match self {
            Target::MainHUDComponents => "MainHUDComponents.json",
            Target::SongSelect => "SongSelect.json",
            Target::Playfield => "Playfield.json",
            Target::Results => "Results.json",
        }
    }
}

/// `SkinLayoutInfo.LATEST_VERSION`.
pub const LATEST_VERSION: i64 = 1;
const GLOBAL: &str = "global";
/// The rulesets lazer ships, as the version 1 migration walks them.
pub const RULESETS: [&str; 4] = ["osu", "taiko", "fruits", "mania"];

/// osu-framework `Anchor.TopLeft`.
pub const TOP_LEFT: u32 = 9;

/// lazer `SerialisedDrawableInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawableInfo {
    /// The resolved type; `None` when the file had no type.
    pub kind: Option<TypeKey>,
    pub position: [f32; 2],
    pub rotation: f32,
    pub scale: [f32; 2],
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// osu-framework `Anchor` flags.
    pub anchor: u32,
    pub origin: u32,
    pub uses_fixed_anchor: bool,
    /// `None` when the file sets `null`.
    pub settings: Option<Map<String, Value>>,
    pub children: Vec<DrawableInfo>,
    /// The type is an `ISerialisableDrawable`.
    serialisable: bool,
}

impl DrawableInfo {
    /// `Type.Name`: the class name without its namespace.
    fn class_name(&self) -> Option<&str> {
        self.kind.as_ref().map(|k| k.name.rsplit('.').next().unwrap_or(&k.name))
    }
}

/// lazer `SkinLayoutInfo`: drawables per ruleset short name or `global`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    pub version: i64,
    pub drawables: BTreeMap<String, Vec<DrawableInfo>>,
}

impl Layout {
    /// `TryGetDrawableInfo`: `None` = the ruleset-less (`global`) entry.
    pub fn get(&self, ruleset: Option<&str>) -> Option<&[DrawableInfo]> {
        self.drawables.get(ruleset.unwrap_or(GLOBAL)).map(Vec::as_slice)
    }
}

/// How lazer would resolve a type name: `None` where `Type.GetType`
/// throws, else the type and whether it is an `ISerialisableDrawable`.
pub trait Types {
    fn resolve(&self, name: &str) -> Option<(TypeKey, bool)>;
}

impl Types for crate::lazer::types::TypeIndex {
    fn resolve(&self, name: &str) -> Option<(TypeKey, bool)> {
        let key = crate::lazer::types::TypeIndex::resolve(self, name)?;
        let serialisable = self.is_serialisable_drawable(&key);
        Some((key, serialisable))
    }
}

/// Older local assemblies lack these custom HUD types. Lazer source
/// (2026.1223.1-lazer): osu.Game/Screens/Play/HUD/FlowKeyCounterDisplay.cs,
/// osu.Game/Screens/Play/HUD/JudgementCounter/JudgementCounterDisplay.cs
/// and osu.Game/Skinning/Components/ArgonJudgementCounterDisplay.cs.
struct HudTypes<'a>(&'a dyn Types);

impl Types for HudTypes<'_> {
    fn resolve(&self, qualified: &str) -> Option<(TypeKey, bool)> {
        use crate::lazer_play::hud::defaults::{
            ARGON_JUDGEMENT_COUNTER, FLOW_KEYS, JUDGEMENT_COUNTER,
        };
        if let Some(resolved) = self.0.resolve(qualified) {
            return Some(resolved);
        }
        let mut parts = qualified.split(',').map(str::trim);
        let (name, assembly) = (parts.next()?, parts.next()?);
        if assembly != "osu.Game"
            || !matches!(
                name,
                FLOW_KEYS | JUDGEMENT_COUNTER | ARGON_JUDGEMENT_COUNTER
            )
        {
            return None;
        }
        Some((
            TypeKey {
                name: name.into(),
                assembly: assembly.into(),
            },
            true,
        ))
    }
}

/// Newtonsoft matches member names exactly first, then ignoring case.
fn field<'a>(obj: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    obj.get(name).or_else(|| obj.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v))
}

fn float(v: &Value) -> Option<f32> {
    match v {
        Value::Number(n) => n.as_f64().map(|f| f as f32),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn vector(v: &Value) -> Option<[f32; 2]> {
    let obj = v.as_object()?;
    let axis = |name| field(obj, name).map_or(Some(0.0), float);
    Some([axis("x")?, axis("y")?])
}

/// osu-framework `Anchor` from a number or flag names.
fn anchor(v: &Value) -> Option<u32> {
    const NAMES: [(&str, u32); 16] = [
        ("y0", 1), ("y1", 2), ("y2", 4), ("x0", 8), ("x1", 16), ("x2", 32), ("Custom", 64),
        ("TopLeft", 9), ("TopCentre", 17), ("TopRight", 33), ("CentreLeft", 10), ("Centre", 18),
        ("CentreRight", 34), ("BottomLeft", 12), ("BottomCentre", 20), ("BottomRight", 36),
    ];
    match v {
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Value::String(s) => s.split(',').try_fold(0, |acc, part| {
            let part = part.trim();
            NAMES.iter().find(|(n, _)| n.eq_ignore_ascii_case(part)).map(|&(_, v)| acc | v)
        }),
        _ => None,
    }
}

fn boolean(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|f| f != 0.0),
        Value::String(s) => s.trim().to_lowercase().parse().ok(),
        _ => None,
    }
}

/// One `SerialisedDrawableInfo`; `None` where lazer's read fails.
fn drawable(v: &Value, types: &dyn Types) -> Option<DrawableInfo> {
    let obj = v.as_object()?;
    let (kind, serialisable) = match field(obj, "Type") {
        None | Some(Value::Null) => (None, false),
        Some(Value::String(name)) => {
            let (key, serialisable) = types.resolve(name)?;
            (Some(key), serialisable)
        }
        Some(_) => return None,
    };
    let optional_float = |name| match field(obj, name) {
        None | Some(Value::Null) => Some(None),
        Some(v) => float(v).map(Some),
    };
    let children = match field(obj, "Children") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.iter().map(|c| drawable(c, types)).collect::<Option<_>>()?,
        Some(_) => return None,
    };
    Some(DrawableInfo {
        kind,
        position: field(obj, "Position").map_or(Some([0.0, 0.0]), vector)?,
        rotation: field(obj, "Rotation").map_or(Some(0.0), float)?,
        scale: field(obj, "Scale").map_or(Some([1.0, 1.0]), vector)?,
        width: optional_float("Width")?,
        height: optional_float("Height")?,
        anchor: field(obj, "Anchor").map_or(Some(TOP_LEFT), anchor)?,
        origin: field(obj, "Origin").map_or(Some(TOP_LEFT), anchor)?,
        uses_fixed_anchor: field(obj, "UsesFixedAnchor").map_or(Some(false), boolean)?,
        settings: match field(obj, "Settings") {
            None => Some(Map::new()),
            Some(Value::Null) => None,
            Some(Value::Object(m)) => Some(m.clone()),
            Some(_) => return None,
        },
        children,
        serialisable,
    })
}

fn drawable_list(v: &Value, types: &dyn Types) -> Option<Vec<DrawableInfo>> {
    v.as_array()?.iter().map(|d| drawable(d, types)).collect()
}

/// The `SkinLayoutInfo` form; `Err` where lazer's read throws.
fn layout_object(v: &Value, types: &dyn Types) -> Result<Option<Layout>, ()> {
    let obj = match v {
        Value::Null => return Ok(None),
        Value::Object(obj) => obj,
        _ => return Err(()),
    };
    // `DefaultValueHandling.Populate`: a missing version reads as 0.
    let version = match field(obj, "Version") {
        None => 0,
        Some(v) => v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)).ok_or(())?,
    };
    let mut drawables = BTreeMap::new();
    match field(obj, "DrawableInfo") {
        None => {}
        Some(Value::Object(map)) => {
            for (key, list) in map {
                drawables.insert(key.clone(), drawable_list(list, types).ok_or(())?);
            }
        }
        Some(_) => return Err(()),
    }
    Ok(Some(Layout { version, drawables }))
}

/// `parseLayoutInfo` for one target's file. `None` when lazer skips it.
pub fn parse(json: &str, target: Target, types: &dyn Types) -> Option<Layout> {
    let hud_types = HudTypes(types);
    let types: &dyn Types = if target == Target::MainHUDComponents {
        &hud_types
    } else {
        types
    };
    let json = json.strip_prefix('\u{feff}').unwrap_or(json)
        .replace("osu.Game.Screens.Play.SongProgress", "osu.Game.Screens.Play.HUD.DefaultSongProgress")
        .replace("osu.Game.Screens.Play.HUD.LegacyComboCounter", "osu.Game.Skinning.LegacyComboCounter")
        .replace("osu.Game.Skinning.LegacyComboCounter", "osu.Game.Skinning.LegacyDefaultComboCounter")
        .replace("osu.Game.Screens.Play.HUD.PerformancePointsCounter", "osu.Game.Skinning.Triangles.TrianglesPerformancePointsCounter")
        .replace("osu.Game.Screens.Play.HUD.UnstableRateCounter", "osu.Game.Skinning.Triangles.TrianglesUnstableRateCounter");
    let root: Value = serde_json::from_str(&json).ok()?;
    let mut layout = match layout_object(&root, types) {
        Ok(Some(layout)) => layout,
        // Not a `SkinLayoutInfo` (or null): the version-0 bare list, as global.
        _ => match &root {
            Value::Null => return None,
            v => Layout { version: 0, drawables: BTreeMap::from([(GLOBAL.to_string(), drawable_list(v, types)?)]) },
        },
    };
    for version in layout.version + 1..=LATEST_VERSION {
        migrate(&mut layout, target, version)?;
    }
    layout.version = LATEST_VERSION;

    // Each invalid drawable reassigns its key from the original list minus
    // that drawable's type, so only the last invalid type is removed.
    for list in layout.drawables.values_mut() {
        let last_invalid = list.iter().rev().find(|d| !is_valid(d)).map(|d| d.kind.clone());
        if let Some(kind) = last_invalid {
            list.retain(|d| d.kind != kind);
        }
    }
    Some(layout)
}

/// `isValidDrawable`: the type and every child's type are serialisable.
fn is_valid(d: &DrawableInfo) -> bool {
    d.serialisable && d.children.iter().all(is_valid)
}

/// `applyMigration`; `None` where lazer throws (a typeless drawable).
fn migrate(layout: &mut Layout, target: Target, version: i64) -> Option<()> {
    if version != 1 || target != Target::MainHUDComponents {
        return Some(());
    }
    // Combo counters moved from the global HUD into each ruleset.
    let Some(global) = layout.drawables.get(GLOBAL) else { return Some(()) };
    const COMBO: [&str; 3] = ["LegacyDefaultComboCounter", "DefaultComboCounter", "ArgonComboCounter"];
    let mut combos = Vec::new();
    let mut rest = Vec::new();
    for d in global {
        if COMBO.contains(&d.class_name()?) { combos.push(d.clone()) } else { rest.push(d.clone()) }
    }
    layout.drawables.insert(GLOBAL.to_string(), rest);
    for ruleset in RULESETS {
        layout.drawables.entry(ruleset.to_string()).or_default().extend(combos.iter().cloned());
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Resolves `osu.Game` names; `…Box` types are not serialisable.
    struct Fake;

    impl Types for Fake {
        fn resolve(&self, name: &str) -> Option<(TypeKey, bool)> {
            let (name, assembly) = name.split_once(',')?;
            let assembly = assembly.split(',').next()?.trim();
            (assembly == "osu.Game" && !name.contains("Missing")).then(|| {
                (TypeKey { assembly: assembly.into(), name: name.trim().into() }, !name.ends_with("Box"))
            })
        }
    }

    fn names(layout: &Layout, key: Option<&str>) -> Vec<String> {
        layout.get(key).unwrap().iter().map(|d| d.class_name().unwrap().to_string()).collect()
    }

    #[test]
    fn reads_a_lazer_written_file() {
        let json = r#"{"Version":1,"DrawableInfo":{"global":[{"Type":"osu.Game.Skinning.LegacyScoreCounter, osu.Game, Version=2026.1005.0.0, Culture=neutral, PublicKeyToken=null","Position":{"x":1.5,"y":-2.0},"Rotation":0.0,"Scale":{"x":0.96,"y":0.96},"Width":null,"Height":null,"Anchor":33,"Origin":34,"UsesFixedAnchor":true,"Settings":{"accuracy_display":0},"Children":[]}],"mania":[]}}"#;
        let layout = parse(json, Target::MainHUDComponents, &Fake).unwrap();
        let d = &layout.get(None).unwrap()[0];
        assert_eq!(d.kind.as_ref().unwrap().name, "osu.Game.Skinning.LegacyScoreCounter");
        assert_eq!((d.position, d.scale, d.anchor, d.origin, d.uses_fixed_anchor), ([1.5, -2.0], [0.96, 0.96], 33, 34, true));
        assert_eq!(d.settings.as_ref().unwrap()["accuracy_display"], 0);
        assert!(layout.get(Some("mania")).unwrap().is_empty());
    }

    #[test]
    fn old_lists_migrate_combo_counters_into_rulesets() {
        let json = r#"[{"Type":"osu.Game.Screens.Play.HUD.LegacyComboCounter, osu.Game"},{"Type":"osu.Game.Screens.Play.HUD.DefaultScoreCounter, osu.Game","Anchor":"TopCentre"}]"#;
        let layout = parse(json, Target::MainHUDComponents, &Fake).unwrap();
        assert_eq!(layout.version, LATEST_VERSION);
        assert_eq!(names(&layout, None), ["DefaultScoreCounter"]);
        assert_eq!(names(&layout, Some("mania")), ["LegacyDefaultComboCounter"]);
        assert_eq!(layout.get(None).unwrap()[0].anchor, 17);
        // Other targets keep the list as it is.
        let playfield = parse(json, Target::Playfield, &Fake).unwrap();
        assert_eq!(names(&playfield, None), ["LegacyDefaultComboCounter", "DefaultScoreCounter"]);
    }

    #[test]
    fn newer_hud_components_work_with_older_assemblies_only_for_their_exact_types() {
        struct Older;
        impl Types for Older {
            fn resolve(&self, name: &str) -> Option<(TypeKey, bool)> {
                if name.starts_with("osu.Game.Skinning.LegacyScoreCounter,") {
                    Fake.resolve(name)
                } else {
                    None
                }
            }
        }
        let json = r#"{"Version":1,"DrawableInfo":{"global":[
            {"Type":"osu.Game.Skinning.LegacyScoreCounter, osu.Game"},
            {"Type":"osu.Game.Screens.Play.HUD.FlowKeyCounterDisplay, osu.Game, Version=2026.1223.1.0, Culture=neutral, PublicKeyToken=null","Settings":{"flow_duration":800}},
            {"Type":"osu.Game.Screens.Play.HUD.JudgementCounter.JudgementCounterDisplay, osu.Game"}],
            "mania":[{"Type":"osu.Game.Skinning.Components.ArgonJudgementCounterDisplay, osu.Game"}]}}"#;
        let layout = parse(json, Target::MainHUDComponents, &Older).unwrap();
        assert_eq!(
            names(&layout, None),
            [
                "LegacyScoreCounter",
                "FlowKeyCounterDisplay",
                "JudgementCounterDisplay"
            ]
        );
        assert_eq!(
            names(&layout, Some("mania")),
            ["ArgonJudgementCounterDisplay"]
        );
        assert_eq!(
            layout.get(None).unwrap()[1].settings.as_ref().unwrap()["flow_duration"],
            800
        );
        assert!(parse(json, Target::Playfield, &Older).is_none());
        for replacement in [
            "FlowKeyCounterDisplay",
            "FlowKeyCounterDisplay, Other",
            "FlowKeyCounterDisplayX, osu.Game",
        ] {
            let invalid = json.replace("FlowKeyCounterDisplay, osu.Game", replacement);
            assert!(parse(&invalid, Target::MainHUDComponents, &Older).is_none());
        }
    }

    #[test]
    fn an_unresolvable_type_drops_the_whole_file() {
        let json = r#"{"Version":1,"DrawableInfo":{"osu":[{"Type":"osu.Game.Missing, osu.Game"}],"mania":[{"Type":"osu.Game.A, osu.Game"}]}}"#;
        assert!(parse(json, Target::Playfield, &Fake).is_none());
        assert!(parse(r#"{"DrawableInfo":{"mania":[{"Type":"osu.Game.A"}]}}"#, Target::Playfield, &Fake).is_none());
        assert!(parse(r#"{"DrawableInfo":{"mania":[null]}}"#, Target::Playfield, &Fake).is_none());
        assert!(parse("null", Target::Playfield, &Fake).is_none());
    }

    #[test]
    fn only_the_last_invalid_type_is_filtered() {
        let json = r#"{"Version":1,"DrawableInfo":{"mania":[
            {"Type":"osu.Game.ABox, osu.Game"},{"Type":"osu.Game.Keep, osu.Game"},
            {"Type":"osu.Game.BBox, osu.Game"},{"Type":"osu.Game.Parent, osu.Game","Children":[{"Type":"osu.Game.CBox, osu.Game"}]}]}}"#;
        let layout = parse(json, Target::Playfield, &Fake).unwrap();
        assert_eq!(names(&layout, Some("mania")), ["ABox", "Keep", "BBox"]);
    }

    #[test]
    fn missing_version_migrates_from_zero() {
        let json = r#"{"DrawableInfo":{"global":[{"Type":"osu.Game.Screens.Play.HUD.ArgonComboCounter, osu.Game"}]}}"#;
        let layout = parse(json, Target::MainHUDComponents, &Fake).unwrap();
        assert_eq!(names(&layout, Some("mania")), ["ArgonComboCounter"]);
        assert!(layout.get(None).unwrap().is_empty());
    }
}
