//! Scene font catalogue (native only): the installed system fonts plus the
//! fonts the user imported into the app's data folder, grouped by family.
//!
//! Only the `name` and `OS/2` tables are read while scanning, so listing a
//! few hundred system fonts stays cheap. A chosen family resolves to its
//! Regular / Light / Bold faces as standalone font files (one face pulled
//! out of a `.ttc` collection when needed) that the scene text renderer
//! receives through the session byte map.
//!
//! Automatic selection reads Aller from the local stable installation.
//! Game fonts stay in memory and are never imported or bundled.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The scene font the user picked plus where imported fonts live.
#[derive(Debug, Clone, Default)]
pub struct Choice {
    /// Family name; None = the default.
    pub family: Option<String>,
    /// The app's imported-font folder (None for the CLIs unless given).
    pub dir: Option<PathBuf>,
}

/// Last resort when neither the game nor the local catalogue has Aller.
pub const DEFAULT_FAMILY: &str = "Segoe UI";
/// stable's zh-CHS client draws any string containing CJK in this family.
const CJK_FILE: &str = "msyh.ttc";

/// One face of an installed or imported font file.
#[derive(Debug, Clone)]
pub struct Face {
    pub path: PathBuf,
    /// Face index inside a `.ttc` collection (0 for plain files).
    pub index: u32,
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub imported: bool,
}

/// A family offered in the settings list.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Family {
    pub name: String,
    pub imported: bool,
    /// The face weights found (sorted), e.g. [300, 400, 700].
    pub weights: Vec<u16>,
}

/// Font folders, imported fonts first so they win over a system copy.
pub fn font_dirs(imported: Option<&Path>) -> Vec<(PathBuf, bool)> {
    let mut dirs = Vec::new();
    if let Some(dir) = imported {
        dirs.push((dir.to_path_buf(), true));
    }
    dirs.push((PathBuf::from("C:/Windows/Fonts"), false));
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        dirs.push((PathBuf::from(local).join("Microsoft/Windows/Fonts"), false));
    }
    dirs
}

/// Every readable face in `dirs` (unreadable files are skipped).
pub fn scan(dirs: &[(PathBuf, bool)]) -> Vec<Face> {
    let mut faces = Vec::new();
    for (dir, imported) in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| is_font_file(p)).collect();
        paths.sort();
        for path in paths {
            if let Ok(found) = read_faces(&path) {
                faces.extend(found.into_iter().map(|(index, family, weight, italic)| Face {
                    path: path.clone(), index, family, weight, italic, imported: *imported,
                }));
            }
        }
    }
    faces
}

fn is_font_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc")
    })
}

/// Families for the settings list, alphabetical, imported ones flagged.
pub fn families(faces: &[Face]) -> Vec<Family> {
    let mut out: Vec<Family> = Vec::new();
    for face in faces {
        match out.iter_mut().find(|f| f.name.eq_ignore_ascii_case(&face.family)) {
            Some(family) => {
                family.imported |= face.imported;
                if !family.weights.contains(&face.weight) {
                    family.weights.push(face.weight);
                }
            }
            None => out.push(Family { name: face.family.clone(), imported: face.imported, weights: vec![face.weight] }),
        }
    }
    for family in &mut out {
        family.weights.sort_unstable();
    }
    // "<F> Light" serves as F's light face (pick), so it is not listed.
    let names: Vec<String> = out.iter().map(|f| f.name.to_lowercase()).collect();
    out.retain(|f| {
        let name = f.name.to_lowercase();
        !name.strip_suffix(" light").is_some_and(|base| names.iter().any(|n| n == base))
    });
    out.sort_by_key(|f| f.name.to_lowercase());
    out
}

/// The faces a family resolves to: Regular is the upright face closest to
/// 400; Light is the family "<F> Light" when installed (stable's literal
/// rule: it asks for "Aller Light"), else the heaviest upright face of F in
/// 300..400; Bold is the upright face of 600+ closest to 700.
pub fn pick<'a>(faces: &'a [Face], family: &str) -> Option<(&'a Face, Option<&'a Face>, Option<&'a Face>)> {
    // Imported faces come first in `faces`; keep only the first source of a
    // (weight) slot so an imported family shadows a system one.
    let members: Vec<&Face> = faces.iter().filter(|f| f.family.eq_ignore_ascii_case(family) && !f.italic).collect();
    let regular = *members.iter().min_by_key(|f| (f.weight as i32 - 400).abs())?;
    let named_light = format!("{family} Light");
    let light = faces.iter()
        .filter(|f| f.family.eq_ignore_ascii_case(&named_light) && !f.italic)
        .min_by_key(|f| (f.weight as i32 - 400).abs())
        .or_else(|| members.iter().filter(|f| (300..400).contains(&f.weight)).max_by_key(|f| f.weight).copied());
    let bold = members.iter().filter(|f| f.weight >= 600).min_by_key(|f| (f.weight as i32 - 700).abs()).copied();
    Some((regular, light, bold))
}

pub(crate) struct Resolved {
    pub family: String,
    pub stable: bool,
    regular: Vec<u8>,
    light: Option<Vec<u8>>,
    bold: Option<Vec<u8>>,
}

fn local(faces: &[Face], family: &str) -> Option<Resolved> {
    let (regular, light, bold) = pick(faces, family)?;
    let read = |face: &Face| {
        let bytes = face_bytes(&face.path, face.index)?;
        ttf_parser::Face::parse(&bytes, 0).ok()?;
        Some(bytes)
    };
    Some(Resolved {
        family: regular.family.clone(), stable: false,
        regular: read(regular)?, light: light.and_then(read), bold: bold.and_then(read),
    })
}

/// Explicit choices always refer to installed or imported files, including
/// a manually selected Aller. Only automatic mode consults the game.
pub(crate) fn resolve(faces: &[Face], family: Option<&str>, root: Option<&Path>) -> Option<Resolved> {
    if let Some(selected) = family.and_then(|name| local(faces, name)) {
        return Some(selected);
    }
    if let Some([regular, light, bold]) = root.and_then(crate::skin::stable_aller) {
        return Some(Resolved {
            family: "Aller".into(), stable: true, regular, light: Some(light), bold: Some(bold),
        });
    }
    local(faces, "Aller").or_else(|| local(faces, DEFAULT_FAMILY))
}

/// Use the resolved family name for the proportional digit lookup.
pub fn scene_fonts(choice: &Choice, root: Option<&Path>) -> Vec<(&'static str, Vec<u8>)> {
    let faces = scan(&font_dirs(choice.dir.as_deref()));
    let mut out = Vec::new();
    if let Some(font) = resolve(&faces, choice.family.as_deref(), root) {
        out.push(("__font_regular__", font.regular));
        if let Some(bytes) = font.light {
            out.push(("__font_light__", bytes));
        }
        if let Some(bytes) = font.bold {
            out.push(("__font_bold__", bytes));
        }
        out.push(("__font_family__", font.family.into_bytes()));
    }
    if let Some(bytes) = face_bytes(&Path::new("C:/Windows/Fonts").join(CJK_FILE), 0) {
        out.push(("__font_cjk__", bytes));
    }
    out
}

/// What an import added.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Imported {
    pub file: String,
    pub families: Vec<String>,
    /// Aller from stable's release carries proportional digits at
    /// U+F83C..U+F845; a copy without them draws numbers differently.
    pub aller_digits_missing: bool,
}

/// Copy a font file into `dest_dir` after checking it parses.
pub fn import(src: &Path, dest_dir: &Path) -> Result<Imported, String> {
    let faces = read_faces(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if faces.is_empty() {
        return Err(format!("{}: no usable font face", src.display()));
    }
    let file = src.file_name().ok_or("font path has no file name")?;
    std::fs::create_dir_all(dest_dir).map_err(|e| format!("create font folder: {e}"))?;
    std::fs::copy(src, dest_dir.join(file)).map_err(|e| format!("copy font: {e}"))?;
    let mut families: Vec<String> = faces.iter().map(|(_, family, ..)| family.clone()).collect();
    families.dedup();
    let aller = families.iter().any(|f| f.starts_with("Aller"));
    let aller_digits_missing = aller && !std::fs::read(src).ok().is_some_and(|bytes| {
        ttf_parser::Face::parse(&bytes, 0).ok().is_some_and(|face| {
            ('0'..='9').all(|d| face.glyph_index(char::from_u32(d as u32 + 63500).unwrap()).is_some())
        })
    });
    Ok(Imported { file: file.to_string_lossy().into_owned(), families, aller_digits_missing })
}

/// Standalone bytes of face `index` (a `.ttc` member is rebuilt as a
/// single-face sfnt so the renderer needs no collection index).
pub fn face_bytes(path: &Path, index: u32) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.get(..4)? != b"ttcf" {
        return (index == 0).then_some(bytes);
    }
    let offset = be32(&bytes, 12 + 4 * index as usize)? as usize;
    let tables = be16(&bytes, offset + 4)? as usize;
    let header = 12 + 16 * tables;
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(bytes.get(offset..offset + 12)?);
    out.resize(header, 0);
    for t in 0..tables {
        let record = offset + 12 + 16 * t;
        let start = be32(&bytes, record + 8)? as usize;
        let len = be32(&bytes, record + 12)? as usize;
        let at = out.len() as u32;
        out[12 + 16 * t..12 + 16 * t + 8].copy_from_slice(bytes.get(record..record + 8)?);
        out[12 + 16 * t + 8..12 + 16 * t + 12].copy_from_slice(&at.to_be_bytes());
        out[12 + 16 * t + 12..12 + 16 * t + 16].copy_from_slice(&(len as u32).to_be_bytes());
        out.extend_from_slice(bytes.get(start..start + len)?);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// (face index, family, weight, italic) of every face in a font file,
/// reading only the table directory, `name` and `OS/2`.
fn read_faces(path: &Path) -> std::io::Result<Vec<(u32, String, u16, bool)>> {
    let mut file = File::open(path)?;
    let mut head = [0u8; 12];
    file.read_exact(&mut head)?;
    let offsets: Vec<u64> = if &head[..4] == b"ttcf" {
        let count = u32::from_be_bytes(head[8..12].try_into().unwrap()).min(64) as usize;
        let mut raw = vec![0u8; 4 * count];
        file.read_exact(&mut raw)?;
        raw.chunks_exact(4).map(|c| u32::from_be_bytes(c.try_into().unwrap()) as u64).collect()
    } else {
        vec![0]
    };
    let mut out = Vec::new();
    for (index, offset) in offsets.into_iter().enumerate() {
        let mut dir = [0u8; 12];
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut dir)?;
        let tables = u16::from_be_bytes([dir[4], dir[5]]) as usize;
        let mut records = vec![0u8; 16 * tables.min(256)];
        file.read_exact(&mut records)?;
        let mut table = |tag: &[u8; 4]| -> Option<Vec<u8>> {
            let r = records.chunks_exact(16).find(|r| &r[..4] == tag)?;
            let start = u32::from_be_bytes(r[8..12].try_into().ok()?) as u64;
            let len = u32::from_be_bytes(r[12..16].try_into().ok()?).min(1 << 20) as usize;
            let mut data = vec![0u8; len];
            file.seek(SeekFrom::Start(start)).ok()?;
            file.read_exact(&mut data).ok()?;
            Some(data)
        };
        let (Some(name), os2) = (table(b"name"), table(b"OS/2")) else { continue };
        let Some(family) = family_name(&name) else { continue };
        let (weight, italic) = os2.as_deref().and_then(ttf_parser::os2::Table::parse)
            .map_or((400, false), |t| (t.weight().to_number(), t.style() != ttf_parser::Style::Normal));
        out.push((index as u32, family, weight, italic));
    }
    Ok(out)
}

/// Typographic family (name ID 16) when present, else the legacy family
/// (ID 1); English (Windows, 0x409) preferred.
fn family_name(table: &[u8]) -> Option<String> {
    let names = ttf_parser::name::Table::parse(table)?.names;
    let find = |id: u16| {
        let english = names.into_iter().find(|n| n.name_id == id && n.language_id == 0x409).and_then(|n| n.to_string());
        english.or_else(|| names.into_iter().filter(|n| n.name_id == id).find_map(|n| n.to_string()))
    };
    find(ttf_parser::name_id::TYPOGRAPHIC_FAMILY).or_else(|| find(ttf_parser::name_id::FAMILY))
        .filter(|f| !f.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(family: &str, weight: u16, italic: bool) -> Face {
        Face { path: PathBuf::new(), index: 0, family: family.into(), weight, italic, imported: false }
    }

    #[test]
    fn picks_regular_light_and_bold_by_weight() {
        let faces = [
            face("Segoe UI", 400, false), face("Segoe UI", 300, false), face("Segoe UI", 350, false),
            face("Segoe UI", 700, false), face("Segoe UI", 700, true), face("Segoe UI", 900, false),
        ];
        let (regular, light, bold) = pick(&faces, "segoe ui").unwrap();
        assert_eq!((regular.weight, light.unwrap().weight, bold.unwrap().weight), (400, 350, 700));
        assert!(pick(&faces, "Aller").is_none());
        let only = [face("Aller", 400, false)];
        let (_, light, bold) = pick(&only, "Aller").unwrap();
        assert!(light.is_none() && bold.is_none());
        // stable's Aller: "Aller Light" is a family of its own at weight 400.
        let aller = [face("Aller", 400, false), face("Aller Light", 400, false), face("Aller", 700, false)];
        let (regular, light, bold) = pick(&aller, "Aller").unwrap();
        assert_eq!((regular.family.as_str(), light.unwrap().family.as_str(), bold.unwrap().weight), ("Aller", "Aller Light", 700));
        let listed: Vec<String> = families(&aller).into_iter().map(|f| f.name).collect();
        assert_eq!(listed, ["Aller"]);
    }

    #[test]
    fn automatic_selection_falls_back_without_a_client_or_with_a_missing_choice() {
        let path = Path::new("C:/Windows/Fonts/segoeui.ttf");
        if !path.is_file() {
            return;
        }
        // Stand in for catalogue entries without bundling any fonts.
        let mut fallback = face(DEFAULT_FAMILY, 400, false);
        fallback.path = path.into();
        let mut aller = face("Aller", 400, false);
        aller.path = path.into();
        let mut broken = face("Unavailable", 400, false);
        broken.path = path.join("missing.ttf");
        let faces = [fallback, aller, broken];
        assert_eq!(resolve(&faces[..1], None, None).unwrap().family, DEFAULT_FAMILY);
        for choice in [None, Some("Missing"), Some("Unavailable")] {
            let auto = resolve(&faces, choice, None).unwrap();
            assert_eq!(auto.family, "Aller");
            assert!(!auto.stable);
        }
        assert_eq!(resolve(&faces, Some("segoe ui"), None).unwrap().family, DEFAULT_FAMILY);
        assert!(resolve(&[], None, None).is_none());
    }

    #[test]
    #[ignore = "requires OSU_STABLE_DIR with local UI resources"]
    fn local_stable_fonts_preserve_weights_digits_and_manual_overrides() {
        let root = PathBuf::from(std::env::var_os("OSU_STABLE_DIR").unwrap());
        let auto = resolve(&[], None, Some(&root)).unwrap();
        assert!(auto.stable);
        let images: std::collections::HashMap<String, _> = scene_fonts(&Choice::default(), Some(&root))
            .into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        assert_eq!(images["__font_family__"], b"Aller");
        for (key, name) in [
            ("__font_regular__", "Aller"),
            ("__font_light__", "Aller Light"),
            ("__font_bold__", "Aller Bold"),
        ] {
            let bytes = &images[key];
            let face = ttf_parser::Face::parse(bytes, 0).unwrap();
            assert!(face.names().into_iter().any(|n| n.to_string().as_deref() == Some(name)));
            assert!((0xf83c..=0xf845).all(|n| face.glyph_index(char::from_u32(n).unwrap()).is_some()));
            assert!(crate::text::SceneFont::parse(bytes).is_some());
        }
        let faces = scan(&font_dirs(None));
        let manual = resolve(&faces, Some(DEFAULT_FAMILY), Some(&root)).unwrap();
        assert!(!manual.stable);
        assert_eq!(manual.family, DEFAULT_FAMILY);
        assert!(resolve(&faces, Some("Missing"), Some(&root)).unwrap().stable);
    }

    #[test]
    fn collection_face_becomes_a_standalone_font() {
        let path = Path::new("C:/Windows/Fonts/msyh.ttc");
        if !path.exists() {
            return;
        }
        let bytes = face_bytes(path, 0).unwrap();
        let face = ttf_parser::Face::parse(&bytes, 0).unwrap();
        assert!(face.glyph_index('得').is_some());
        assert_eq!(read_faces(path).unwrap()[0].1, "Microsoft YaHei");
    }
}
