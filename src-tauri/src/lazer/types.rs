//! Type lookups in the user's lazer assemblies, so skin layout files read
//! as lazer reads them: Newtonsoft resolves every `Type` name with
//! `Type.GetType(name, throwOnError: true)` (Newtonsoft.Json 13.0.3
//! `Utilities/ConvertUtils.cs`), so one unknown name fails the whole file,
//! and lazer then keeps only types assignable to `ISerialisableDrawable`
//! (lazer `osu.Game/Skinning/Skin.cs`, `isValidDrawable`).
//!
//! Types come from the TypeDef, TypeRef, TypeSpec, InterfaceImpl,
//! AssemblyRef and ExportedType tables (ECMA-335 Partition II §22).
//! Nested types are not indexed, so a nested name counts as unknown.

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use super::cli::{compressed, index_at, Metadata, ASSEMBLY_REF, INTERFACE_IMPL, TYPE_DEF, TYPE_REF, TYPE_SPEC};

const ASSEMBLY: usize = 0x20;
const EXPORTED_TYPE: usize = 0x27;

/// `osu.Game.Skinning.ISerialisableDrawable` in `osu.Game`.
const SERIALISABLE: (&str, &str) = ("osu.Game", "osu.Game.Skinning.ISerialisableDrawable");

/// A type by assembly simple name and full name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TypeKey {
    pub assembly: String,
    pub name: String,
}

struct TypeDefInfo {
    extends: Option<TypeKey>,
    interfaces: Vec<TypeKey>,
}

struct AssemblyTypes {
    defs: HashMap<String, TypeDefInfo>,
    /// Type forwarders: names this assembly resolves elsewhere.
    exported: HashSet<String>,
}

fn full_name(namespace: &str, name: &str) -> String {
    if namespace.is_empty() { name.to_string() } else { format!("{namespace}.{name}") }
}

fn load(path: &Path) -> Result<AssemblyTypes, String> {
    let md = Metadata::read(&mut File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?)?;
    let w = &md.widths;
    let (s, b) = (w.string, w.blob);
    let type_def_or_ref = w.coded(2, &[TYPE_DEF, TYPE_REF, TYPE_SPEC]);
    let resolution_scope = w.coded(2, &[0x00, 0x1A, ASSEMBLY_REF, TYPE_REF]);

    // §22.2 Assembly: HashAlgId, four versions, Flags, PublicKey, Name.
    let own = if md.rows(ASSEMBLY) > 0 {
        md.string(index_at(md.row(ASSEMBLY, 0)?, 16 + b, s)?)?.to_string()
    } else {
        String::new()
    };
    // §22.5 AssemblyRef: four versions, Flags, PublicKeyOrToken, Name, …
    let refs = (0..md.rows(ASSEMBLY_REF))
        .map(|i| Ok(md.string(index_at(md.row(ASSEMBLY_REF, i)?, 12 + b, s)?)?.to_string()))
        .collect::<Result<Vec<String>, String>>()?;
    // §22.38 TypeRef: ResolutionScope, TypeName, TypeNamespace.
    let type_refs = (0..md.rows(TYPE_REF))
        .map(|i| {
            let row = md.row(TYPE_REF, i)?;
            let scope = index_at(row, 0, resolution_scope)?;
            let name = full_name(md.string(index_at(row, resolution_scope + s, s)?)?, md.string(index_at(row, resolution_scope, s)?)?);
            let assembly = match (scope & 3, scope >> 2) {
                (0, _) => Some(own.clone()),
                (2, r) if r >= 1 => refs.get(r as usize - 1).cloned(),
                _ => None, // module refs and nested type refs
            };
            Ok(assembly.map(|assembly| TypeKey { assembly, name }))
        })
        .collect::<Result<Vec<Option<TypeKey>>, String>>()?;
    // §22.37 TypeDef: Flags, TypeName, TypeNamespace, Extends, FieldList, MethodList.
    let mut names = Vec::new();
    let mut extends_raw = Vec::new();
    for i in 0..md.rows(TYPE_DEF) {
        let row = md.row(TYPE_DEF, i)?;
        let nested = (index_at(row, 0, 4)? & 0x7) >= 2;
        let name = full_name(md.string(index_at(row, 4 + s, s)?)?, md.string(index_at(row, 4, s)?)?);
        names.push((!nested).then_some(name));
        extends_raw.push(index_at(row, 4 + 2 * s, type_def_or_ref)?);
    }
    let resolve = |coded: u32| -> Result<Option<TypeKey>, String> {
        let def = |row: u32| names.get(row as usize - 1).cloned().flatten().map(|name| TypeKey { assembly: own.clone(), name });
        let reference = |row: u32| type_refs.get(row as usize - 1).cloned().flatten();
        Ok(match (coded & 3, coded >> 2) {
            (_, 0) => None,
            (0, row) => def(row),
            (1, row) => reference(row),
            (2, row) => {
                // §23.2.14: GENERICINST (CLASS | VALUETYPE) TypeDefOrRefEncoded …
                let sig = md.blob(index_at(md.row(TYPE_SPEC, row - 1)?, 0, b)?)?;
                match sig {
                    [0x15, 0x12 | 0x11, rest @ ..] => match compressed(rest)?.0 {
                        e if e & 3 == 0 && e >> 2 >= 1 => def(e >> 2),
                        e if e & 3 == 1 && e >> 2 >= 1 => reference(e >> 2),
                        _ => None,
                    },
                    _ => None,
                }
            }
            _ => None,
        })
    };
    let mut defs = HashMap::new();
    for (i, name) in names.iter().enumerate() {
        if let Some(name) = name {
            defs.insert(name.clone(), TypeDefInfo { extends: resolve(extends_raw[i])?, interfaces: Vec::new() });
        }
    }
    // §22.23 InterfaceImpl: Class (TypeDef), Interface (TypeDefOrRef).
    let class_width = w.index(TYPE_DEF);
    for i in 0..md.rows(INTERFACE_IMPL) {
        let row = md.row(INTERFACE_IMPL, i)?;
        let class = index_at(row, 0, class_width)?;
        let Some(Some(name)) = names.get((class as usize).wrapping_sub(1)) else { continue };
        if let (Some(def), Some(interface)) = (defs.get_mut(name), resolve(index_at(row, class_width, type_def_or_ref)?)?) {
            def.interfaces.push(interface);
        }
    }
    // §22.14 ExportedType: Flags, TypeDefId, TypeName, TypeNamespace, Implementation.
    let exported = (0..md.rows(EXPORTED_TYPE))
        .map(|i| {
            let row = md.row(EXPORTED_TYPE, i)?;
            Ok(full_name(md.string(index_at(row, 8 + s, s)?)?, md.string(index_at(row, 8, s)?)?))
        })
        .collect::<Result<HashSet<String>, String>>()?;
    Ok(AssemblyTypes { defs, exported })
}

/// The assemblies of one lazer install, loaded on first use.
pub struct TypeIndex {
    app_dir: PathBuf,
    assemblies: Mutex<HashMap<String, Option<Arc<AssemblyTypes>>>>,
}

impl TypeIndex {
    pub fn new(app_dir: &Path) -> Self {
        Self { app_dir: app_dir.to_path_buf(), assemblies: Mutex::new(HashMap::new()) }
    }

    fn assembly(&self, name: &str) -> Option<Arc<AssemblyTypes>> {
        let mut cache = self.assemblies.lock().ok()?;
        cache
            .entry(name.to_string())
            .or_insert_with(|| {
                let path = self.app_dir.join(format!("{name}.dll"));
                path.is_file().then(|| load(&path).ok().map(Arc::new)).flatten()
            })
            .clone()
    }

    /// `Type.GetType(name, throwOnError: true)` for an assembly-qualified
    /// name (`Type, Assembly, Version=…`); `None` where it throws. A name
    /// without an assembly is looked up where Newtonsoft's call would look
    /// (its own assembly and the core library), which never holds a lazer
    /// type.
    pub fn resolve(&self, qualified: &str) -> Option<TypeKey> {
        let mut parts = qualified.split(',');
        let name = parts.next()?.trim();
        let assembly = parts.next()?.trim();
        let types = self.assembly(assembly)?;
        (types.defs.contains_key(name) || types.exported.contains(name))
            .then(|| TypeKey { assembly: assembly.to_string(), name: name.to_string() })
    }

    /// `typeof(ISerialisableDrawable).IsAssignableFrom(type)`.
    pub fn is_serialisable_drawable(&self, key: &TypeKey) -> bool {
        self.assignable(key, &mut HashSet::new())
    }

    fn assignable(&self, key: &TypeKey, seen: &mut HashSet<TypeKey>) -> bool {
        if (key.assembly.as_str(), key.name.as_str()) == SERIALISABLE {
            return true;
        }
        // Only lazer's own assemblies can reference osu.Game's interface.
        if !key.assembly.starts_with("osu.Game") || !seen.insert(key.clone()) {
            return false;
        }
        let Some(types) = self.assembly(&key.assembly) else { return false };
        let Some(def) = types.defs.get(&key.name) else { return false };
        def.interfaces.iter().chain(def.extends.as_ref()).any(|k| self.assignable(k, seen))
    }
}
