//! The built-in default skin (green theme): the bottom layer of every skin
//! stack. Its images are drawn from scratch by
//! `tools/default-skin/generate.py` (which also writes `builtin_files.rs`)
//! and compiled into the binary.

include!("builtin_files.rs");

/// Bytes of one built-in file by its skin-root-relative name
/// (case-insensitive, like every skin lookup).
pub fn read(rel: &str) -> Option<&'static [u8]> {
    let rel = rel.to_lowercase();
    FILES.iter().find(|(name, _)| *name == rel).map(|(_, bytes)| *bytes)
}
