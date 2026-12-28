//! Traditional skin IDs are relative to exactly one library. Bare names
//! keep existing stable stack preferences valid across upgrades.

use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use serde_json::{Value, json};
use tauri::AppHandle;

use crate::shell::{import::is_link, osu_path, skin_scanner};

const LOCAL: &str = "local:";
const INVALID: &str = "invalid skin folder";

pub(in crate::commands) struct Folders {
    stable: Option<PathBuf>,
    local: Option<PathBuf>,
}

pub(in crate::commands) fn stable_root(path: &str) -> Option<&Path> {
    let root = Path::new(path);
    (root.is_absolute() && !root.components().any(|c| c == Component::ParentDir) && osu_path::is_osu_root(root))
        .then_some(root)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':', '\0']) && !name.ends_with(['.', ' '])
}

impl Folders {
    pub(in crate::commands) fn new(app: &AppHandle, stable_root: Option<&Path>) -> Self {
        Self {
            stable: stable_root.map(|root| root.join("Skins")),
            local: super::owned_skin_root(app).ok(),
        }
    }

    pub(super) fn list(&self, lazer: bool) -> Vec<Value> {
        let mut skins = Vec::new();
        for (root, local) in [(&self.local, true), (&self.stable, false)] {
            let Some(root) = root else { continue };
            for skin in skin_scanner::scan_dir(root) {
                if !valid_name(&skin.name) || (local && !ordinary_dir(Path::new(&skin.path))) {
                    continue;
                }
                let id = if local {
                    format!("{LOCAL}{}", skin.name)
                } else {
                    skin.name.clone()
                };
                let group = match (lazer, local) {
                    (true, true) => "localFolder",
                    (true, false) => "stable",
                    (false, true) => "local",
                    (false, false) => "stableClient",
                };
                skins.push(json!({
                    "id": if lazer { format!("stable:{id}") } else { id },
                    "name": skin.name,
                    "group": group,
                    "hasSkinIni": skin.has_skin_ini,
                    "path": skin.path,
                }));
            }
        }
        skins
    }

    pub(super) fn resolve(&self, id: &str) -> Result<PathBuf, String> {
        let local = id.strip_prefix(LOCAL);
        let name = local.unwrap_or(id);
        if !valid_name(name) {
            return Err(INVALID.into());
        }
        let root = if local.is_some() { &self.local } else { &self.stable };
        let dir = root.as_ref().ok_or(INVALID)?.join(name);
        if local.is_some() {
            check_tree(&dir)?;
        } else if !dir.is_dir() {
            return Err(INVALID.into());
        }
        Ok(dir)
    }

    pub(in crate::commands) fn stack(&self, ids: &[String]) -> Result<Vec<PathBuf>, String> {
        // A saved stack can outlive the client. Skip its layers without
        // substituting a same-named folder from the renderer's library.
        ids.iter()
            .filter(|id| !id.is_empty() && (self.stable.is_some() || id.starts_with(LOCAL)))
            .map(|id| self.resolve(id))
            .collect()
    }
}

fn ordinary_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !is_link(&m))
}

/// Both the texture index and the lazer importer walk subfolders. Check
/// only selected local skins, leaving linked client installations alone.
fn check_tree(dir: &Path) -> Result<(), String> {
    if !ordinary_dir(dir) {
        return Err(INVALID.into());
    }
    let mut pending = vec![dir.to_owned()];
    while let Some(path) = pending.pop() {
        for entry in fs::read_dir(path).map_err(|_| INVALID)? {
            let entry = entry.map_err(|_| INVALID)?;
            let meta = entry.metadata().map_err(|_| INVALID)?;
            if is_link(&meta) || !(meta.is_file() || meta.is_dir()) {
                return Err(INVALID.into());
            }
            if meta.is_dir() {
                pending.push(entry.path());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skin::{SkinStack, TextureMode};

    #[test]
    fn clients_are_optional_and_same_named_layers_keep_their_own_files() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("temp")
            .join(format!("skin-libraries-{}", std::process::id()));
        let client = root.join("client");
        let stable = client.join("Skins");
        let local = root.join("skins");
        for (library, label) in [(&stable, "client"), (&local, "renderer")] {
            let layer = library.join("Same");
            fs::create_dir_all(&layer).unwrap();
            fs::write(layer.join("skin.ini"), format!("[General]\nName: {label}\n")).unwrap();
            fs::write(layer.join("applause.wav"), label).unwrap();
        }
        fs::write(client.join("osu!.db"), []).unwrap();
        fs::write(stable.join("Same/lower.png"), b"lower").unwrap();
        fs::write(local.join("Same/custom.png"), b"sd").unwrap();
        fs::write(local.join("Same/custom@2x.png"), b"hd").unwrap();

        assert_eq!(stable_root(client.to_str().unwrap()), Some(client.as_path()));
        let mut folders = Folders {
            stable: Some(stable.clone()),
            local: Some(local.clone()),
        };
        let list = folders.list(false);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["id"], "local:Same");
        assert_eq!(list[0]["group"], "local");
        assert_eq!(list[1]["id"], "Same");
        assert_eq!(list[1]["group"], "stableClient");
        let lazer = folders.list(true);
        assert_eq!(lazer[0]["id"], "stable:local:Same");
        assert_eq!(lazer[0]["group"], "localFolder");
        assert_eq!(lazer[1]["id"], "stable:Same");
        assert_eq!(lazer[1]["group"], "stable");

        let dirs = folders.stack(&["local:Same".into(), "Same".into()]).unwrap();
        assert_eq!(dirs, [local.join("Same"), stable.join("Same")]);
        let stack = SkinStack::new(&dirs);
        assert_eq!(stack.layers(), 3);
        assert_eq!(
            stack.find_file(&["applause.wav"]).unwrap().1,
            local.join("Same/applause.wav")
        );
        assert_eq!(stack.read("skin1/lower.png").unwrap(), b"lower");
        assert_ne!(stack.read("skin0/skin.ini"), stack.read("skin1/skin.ini"));

        folders.stable = None;
        assert_eq!(folders.list(false).len(), 1);
        assert!(folders.resolve("Same").is_err());
        assert!(folders.stack(&["Same".into()]).unwrap().is_empty());
        let dirs = folders.stack(&["Same".into(), "local:Same".into()]).unwrap();
        assert_eq!(dirs, [local.join("Same")]);
        for mode in [TextureMode::Hd, TextureMode::Sd, TextureMode::SdStrict] {
            let stack = SkinStack::new(&dirs).with_texture_mode(mode);
            assert_eq!(stack.layers(), 2);
            assert_eq!(stack.read("skin0/custom.png").unwrap(), b"sd");
            assert_eq!(stack.read("skin0/custom@2x.png").is_some(), mode == TextureMode::Hd);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn names_are_single_components_and_relative_client_paths_are_ignored() {
        assert_eq!(stable_root(""), None);
        assert_eq!(stable_root("relative"), None);
        for s in [
            "", ".", "..", ".. ", "a/b", "a\\b", "C:", "C:folder", "local:a", "a.", "a\0b",
        ] {
            assert!(!valid_name(s), "{s:?}");
        }
        assert!(valid_name("社区皮肤 1.0"));
    }

    #[cfg(unix)]
    #[test]
    fn local_skin_cannot_link_to_a_file_outside_its_directory() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("temp")
            .join(format!("skin-link-{}", std::process::id()));
        let layer = root.join("local");
        fs::create_dir_all(&layer).unwrap();
        fs::write(root.join("sample.wav"), []).unwrap();
        std::os::unix::fs::symlink(root.join("sample.wav"), layer.join("applause.wav")).unwrap();
        assert!(check_tree(&layer).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
