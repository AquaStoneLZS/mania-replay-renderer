//! Read-only access to the resources embedded in lazer's
//! `osu.Game.Resources.dll`.
//!
//! The assembly's metadata is read by [`super::cli`]; only its
//! ManifestResource table (0x28) is used here.
//!
//! Lookup paths map to manifest names as in osu-framework
//! `osu.Framework/IO/Stores/DllResourceStore.cs` (`GetStream`): the assembly
//! name, then the path with `/` → `.`, and `-` → `_` in directory segments
//! only (`Fonts/Torus-Alternate/a.fnt` →
//! `osu.Game.Resources.Fonts.Torus_Alternate.a.fnt`).

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
    sync::Mutex,
};

use super::cli::{index_at, rva_to_offset, truncated, u32_at, Metadata, MANIFEST_RESOURCE};

/// Assembly name: every manifest resource name starts with it.
const PREFIX: &str = "osu.Game.Resources";

pub struct ResourceDll {
    file: Mutex<File>,
    /// The assembly name every manifest name starts with.
    prefix: &'static str,
    /// Manifest name → file offset of the resource's length prefix.
    entries: HashMap<String, u64>,
}

impl ResourceDll {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_assembly(path, PREFIX)
    }

    /// Another assembly's resources: `prefix` is its name
    /// (`osu.Framework`, whose fonts sit under `Resources/`).
    pub fn open_assembly(path: &Path, prefix: &'static str) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
        let entries = read_index(&mut file)?;
        Ok(Self { file: Mutex::new(file), prefix, entries })
    }

    /// Number of embedded resources.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Manifest names (`osu.Game.Resources.Textures.Menu.logo.png`).
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// The resource at a lazer lookup path such as `Textures/Menu/logo.png`;
    /// `None` when the assembly has no such resource.
    pub fn read(&self, path: &str) -> Result<Option<Vec<u8>>, String> {
        self.read_manifest(&prefixed_name(self.prefix, path))
    }

    /// Whether a resource exists at a lazer lookup path (case-sensitive,
    /// like .NET manifest lookups).
    pub fn contains(&self, path: &str) -> bool {
        self.entries.contains_key(&prefixed_name(self.prefix, path))
    }

    /// Read a resource by its fully qualified .NET manifest name.
    pub(crate) fn read_manifest(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        Ok(self.read_manifest_prefix(name, usize::MAX)?.map(|(_, bytes)| bytes))
    }

    /// A .resources store may span most of its DLL. Return the full payload
    /// range for later seeks, but read only the requested prefix for indexing.
    pub(crate) fn read_manifest_prefix(
        &self, name: &str, limit: usize,
    ) -> Result<Option<(Range<u64>, Vec<u8>)>, String> {
        let Some(&offset) = self.entries.get(name) else {
            return Ok(None);
        };
        let mut file = self.file.lock().map_err(|_| "resource file lock poisoned")?;
        let mut len = [0; 4];
        file.seek(SeekFrom::Start(offset))
            .and_then(|_| file.read_exact(&mut len))
            .map_err(|e| format!("read resource {name}: {e}"))?;
        let len = u64::from(u32::from_le_bytes(len));
        if len > file.metadata().map_err(|e| e.to_string())?.len().saturating_sub(offset + 4) {
            return Err(truncated());
        }
        let start = offset + 4;
        let mut bytes = vec![0; limit.min(len as usize)];
        file.read_exact(&mut bytes).map_err(|e| format!("read resource {name}: {e}"))?;
        Ok(Some((start..start + len, bytes)))
    }
}

/// Manifest resource name for a lookup path (see the module docs).
pub fn manifest_name(path: &str) -> String {
    prefixed_name(PREFIX, path)
}

fn prefixed_name(prefix: &str, path: &str) -> String {
    let (dirs, file) = path.rsplit_once('/').unwrap_or(("", path));
    let mut name = String::from(prefix);
    for dir in dirs.split('/').filter(|dir| !dir.is_empty()) {
        name.push('.');
        name.push_str(&dir.replace('-', "_"));
    }
    name.push('.');
    name.push_str(file);
    name
}

fn read_index(file: &mut File) -> Result<HashMap<String, u64>, String> {
    let metadata = Metadata::read(file)?;
    let widths = &metadata.widths;
    // §22.24 ManifestResource: Offset, Flags, Name, Implementation (null =
    // embedded in this file, at Resources RVA + Offset: u32 length + bytes).
    let mut entries = HashMap::with_capacity(metadata.rows(MANIFEST_RESOURCE) as usize);
    for i in 0..metadata.rows(MANIFEST_RESOURCE) {
        let row = metadata.row(MANIFEST_RESOURCE, i)?;
        let offset = u32_at(row, 0)?;
        let name_index = index_at(row, 8, widths.string)?;
        if index_at(row, 8 + widths.string, widths.implementation)? != 0 {
            continue;
        }
        let name = metadata.string(name_index)?;
        let rva = metadata.resources_rva.checked_add(offset).ok_or_else(truncated)?;
        entries.insert(name.to_string(), rva_to_offset(&metadata.sections, rva)?);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::manifest_name;

    #[test]
    fn lookup_paths_map_like_dll_resource_store() {
        assert_eq!(manifest_name("Textures/Menu/logo.png"), "osu.Game.Resources.Textures.Menu.logo.png");
        // Only directory segments swap '-' for '_'.
        assert_eq!(
            manifest_name("Fonts/Torus-Alternate/Torus-Alternate-Bold.fnt"),
            "osu.Game.Resources.Fonts.Torus_Alternate.Torus-Alternate-Bold.fnt"
        );
        assert_eq!(manifest_name("skin.ini"), "osu.Game.Resources.skin.ini");
    }
}
