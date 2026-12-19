//! lazer's skins: the five built-in skins, the user's skins in
//! `client.realm`, and the skin lazer currently uses (`game.ini`).

use std::path::{Path, PathBuf};

use crate::lazer::{
    library::{store_path, stored_hash},
    realm::{Obj, Realm},
};

/// The skin class a lazer skin instantiates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkinKind {
    Argon,
    ArgonPro,
    Triangles,
    /// `DefaultLegacySkin`: a legacy skin backed by the `Skins/Legacy`
    /// resources.
    Classic,
    /// `RetroSkin`: a legacy skin backed by the `Skins/Retro` resources.
    Retro,
    /// `LegacySkin`: a legacy skin made of its own files only.
    Legacy,
}

impl SkinKind {
    /// lazer `osu.Game/Skinning/SkinInfo.cs` `CreateInstance`: an empty
    /// `InstantiationInfo` (imported before the field existed) is a legacy
    /// skin; a type that no longer resolves (the old `DefaultSkin`) is
    /// Triangles.
    pub fn from_instantiation_info(info: &str) -> SkinKind {
        if info.is_empty() {
            return SkinKind::Legacy;
        }
        match info.split(',').next().unwrap_or_default().trim() {
            "osu.Game.Skinning.ArgonSkin" => SkinKind::Argon,
            "osu.Game.Skinning.ArgonProSkin" => SkinKind::ArgonPro,
            "osu.Game.Skinning.TrianglesSkin" => SkinKind::Triangles,
            "osu.Game.Skinning.DefaultLegacySkin" => SkinKind::Classic,
            "osu.Game.Skinning.RetroSkin" => SkinKind::Retro,
            "osu.Game.Skinning.LegacySkin" => SkinKind::Legacy,
            _ => SkinKind::Triangles,
        }
    }

    /// `is LegacySkin`: such skins get Classic below them in the fallback
    /// chain (lazer `osu.Game/Skinning/SkinManager.cs`, `AllSources`).
    pub fn is_legacy(self) -> bool {
        matches!(self, SkinKind::Classic | SkinKind::Retro | SkinKind::Legacy)
    }

    /// The `osu.Game.Resources` folder backing this kind, if any.
    pub fn resource_folder(self) -> Option<&'static str> {
        match self {
            SkinKind::Classic => Some("Skins/Legacy"),
            SkinKind::Retro => Some("Skins/Retro"),
            _ => None,
        }
    }
}

pub const ARGON: &str = "cffa69de-b3e3-4dee-8563-3c4f425c05d0";
pub const ARGON_PRO: &str = "9fc9cf5d-0f16-4c71-8256-98868321ac43";
pub const TRIANGLES: &str = "2991cfd8-2140-469a-bcb9-2ec23fbce4ad";
pub const CLASSIC: &str = "81f02cd3-eec6-4865-ac23-fae26a386187";
pub const RETRO: &str = "0555c76a-cc6b-4bb4-9548-df76ba72ef25";

/// The built-in skins in dropdown order (lazer `SkinManager.cs`,
/// `GetAllUsableSkins`; ids and names from `SkinInfo.cs` and each skin's
/// `CreateInfo`).
const BUILTIN: [(&str, &str, SkinKind); 5] = [
    (ARGON, "osu! \"argon\" (2022)", SkinKind::Argon),
    (ARGON_PRO, "osu! \"argon\" pro (2022)", SkinKind::ArgonPro),
    (TRIANGLES, "osu! \"triangles\" (2017)", SkinKind::Triangles),
    (CLASSIC, "osu! \"classic\" (2013)", SkinKind::Classic),
    (RETRO, "osu! \"retro\" (2008)", SkinKind::Retro),
];

const BUILTIN_CREATOR: &str = "team osu!";

#[derive(Debug, Clone)]
pub struct LazerSkin {
    /// Lowercase hyphenated GUID, as `game.ini` stores it.
    pub id: String,
    pub name: String,
    pub creator: String,
    pub kind: SkinKind,
    pub protected: bool,
    /// The skin's own files (name → path in the file store). Built-ins
    /// start empty; their resources live in `osu.Game.Resources`.
    pub files: Vec<(String, PathBuf)>,
}

impl LazerSkin {
    /// The dropdown text (lazer `SkinInfo.ToString`).
    pub fn display(&self) -> String {
        if self.creator.is_empty() {
            return self.name.trim().to_string();
        }
        format!("{} ({})", self.name, self.creator).trim().to_string()
    }

    /// A built-in skin by id, as lazer creates it when realm lacks the row.
    pub fn builtin(id: &str) -> Option<LazerSkin> {
        BUILTIN.iter().find(|(i, ..)| *i == id).map(|&(id, name, kind)| LazerSkin {
            id: id.to_string(),
            name: name.to_string(),
            creator: BUILTIN_CREATOR.to_string(),
            kind,
            protected: true,
            files: Vec::new(),
        })
    }
}

/// The five built-ins as lazer creates them, in dropdown order.
pub fn builtins() -> Vec<LazerSkin> {
    BUILTIN.iter().filter_map(|(id, ..)| LazerSkin::builtin(id)).collect()
}

fn format_guid(b: &[u8; 16]) -> String {
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

fn read_skin(row: &Obj, data_dir: &Path) -> Result<Option<LazerSkin>, String> {
    let Some(id) = row.uuid("ID")? else { return Ok(None) };
    let mut files = Vec::new();
    for usage in row.links("Files")? {
        let (Some(name), Some(hash)) = (usage.string("Filename")?, stored_hash(&usage)?) else {
            continue;
        };
        if let Some(path) = store_path(data_dir, hash) {
            files.push((name.to_string(), path));
        }
    }
    Ok(Some(LazerSkin {
        id: format_guid(&id),
        name: row.string("Name")?.unwrap_or_default().to_string(),
        creator: row.string("Creator")?.unwrap_or_default().to_string(),
        kind: SkinKind::from_instantiation_info(row.string("InstantiationInfo")?.unwrap_or_default()),
        protected: row.bool("Protected")?,
        files,
    }))
}

/// Every skin row, deleted ones included, with its `DeletePending` flag.
fn all_skins(realm: &Realm, data_dir: &Path) -> Result<Vec<(LazerSkin, bool)>, String> {
    let mut out = Vec::new();
    for row in realm.table("Skin")?.rows() {
        if let Some(skin) = read_skin(&row, data_dir)? {
            out.push((skin, row.bool("DeletePending")?));
        }
    }
    Ok(out)
}

/// .NET `StringComparer.OrdinalIgnoreCase`: UTF-16 units after simple
/// upper-casing.
pub(crate) fn ordinal_ignore_case(s: &str) -> Vec<u16> {
    let mut out = Vec::new();
    let mut buf = [0u16; 2];
    for c in s.chars() {
        let mut upper = c.to_uppercase();
        let mapped = match (upper.next(), upper.next()) {
            (Some(u), None) => u,
            _ => c,
        };
        out.extend_from_slice(mapped.encode_utf16(&mut buf));
    }
    out
}

/// The skins lazer's skin dropdown offers, in its order: the five
/// built-ins, then the user's live skins by name (lazer `SkinManager.cs`,
/// `GetAllUsableSkins`; the random-skin entry is left out).
pub fn usable(realm: &Realm, data_dir: &Path) -> Result<Vec<LazerSkin>, String> {
    let all = all_skins(realm, data_dir)?;
    let mut out: Vec<LazerSkin> = BUILTIN
        .iter()
        .filter_map(|(id, ..)| all.iter().find(|(s, _)| s.id == *id).map(|(s, _)| s.clone()))
        .collect();
    let mut user: Vec<LazerSkin> = all
        .into_iter()
        .filter(|(s, deleted)| !deleted && !s.protected)
        .map(|(s, _)| s)
        .collect();
    user.sort_by_cached_key(|s| ordinal_ignore_case(&s.name));
    out.extend(user);
    Ok(out)
}

/// The `Skin` setting of lazer's `game.ini` (lazer
/// `osu.Game/Configuration/OsuConfigManager.cs`: default Argon).
pub fn configured_id(data_dir: &Path) -> String {
    std::fs::read_to_string(data_dir.join("game.ini"))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == "Skin").then(|| value.trim().to_lowercase())
            })
        })
        .unwrap_or_else(|| ARGON.to_string())
}

/// The skin lazer starts with (lazer `SkinManager.cs`,
/// `SetSkinFromConfiguration`): the configured id when realm has it, else
/// Classic or Retro when those were configured, else Triangles.
pub fn current(realm: &Realm, data_dir: &Path) -> Result<LazerSkin, String> {
    let id = configured_id(data_dir);
    if let Some((skin, _)) = all_skins(realm, data_dir)?.into_iter().find(|(s, _)| s.id == id) {
        return Ok(skin);
    }
    let fallback = if id == CLASSIC || id == RETRO { id.as_str() } else { TRIANGLES };
    Ok(LazerSkin::builtin(fallback).expect("built-in id"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instantiation_info_picks_the_skin_class() {
        let kind = SkinKind::from_instantiation_info;
        assert_eq!(kind(""), SkinKind::Legacy);
        assert_eq!(kind("osu.Game.Skinning.ArgonSkin, osu.Game"), SkinKind::Argon);
        assert_eq!(kind("osu.Game.Skinning.DefaultLegacySkin, osu.Game"), SkinKind::Classic);
        assert_eq!(kind("osu.Game.Skinning.LegacySkin, osu.Game"), SkinKind::Legacy);
        assert_eq!(kind("osu.Game.Skinning.DefaultSkin, osu.Game"), SkinKind::Triangles);
    }

    #[test]
    fn names_sort_like_ordinal_ignore_case() {
        let mut names = vec!["b", "A", "_x", "a2", "Ä"];
        names.sort_by_cached_key(|s| ordinal_ignore_case(s));
        assert_eq!(names, ["A", "a2", "b", "_x", "Ä"]);
    }

    #[test]
    fn display_joins_name_and_creator() {
        let skin = LazerSkin::builtin(ARGON).unwrap();
        assert_eq!(skin.display(), "osu! \"argon\" (2022) (team osu!)");
    }
}
