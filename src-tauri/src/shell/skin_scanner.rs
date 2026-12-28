// List installed skins under osu!/Skins. For each: folder name, has skin.ini,
// absolute path. Sort using Windows natural sort (StrCmpLogicalW) to match
// osu! + Explorer.
//
// Ported from Sisurtic/osu-skin-configurator `skin_scanner.rs` (MIT);
// preset counting removed (that is that project's feature, not ours).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkinInfo {
    pub name: String,
    #[serde(rename = "hasSkinIni")]
    pub has_skin_ini: bool,
    pub path: String,
}

/// Compare two strings using Windows natural sort (StrCmpLogicalW), matching
/// osu! and Windows Explorer ordering. Falls back to byte sort on non-Windows.
#[cfg(windows)]
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::os::windows::ffi::OsStrExt;
    use std::ffi::OsStr;
    type StrCmpLogicalW = unsafe extern "system" fn(*const u16, *const u16) -> i32;
    static CMP: std::sync::OnceLock<Option<StrCmpLogicalW>> = std::sync::OnceLock::new();
    let func = *CMP.get_or_init(|| {
        // Dynamically load StrCmpLogicalW from shlwapi.dll (avoid hard dep).
        unsafe extern "system" {
            fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
            fn GetProcAddress(h: *mut std::ffi::c_void, name: *const u8) -> *mut std::ffi::c_void;
        }
        let dll: Vec<u16> = "shlwapi.dll\0".encode_utf16().collect();
        let h = unsafe { LoadLibraryW(dll.as_ptr()) };
        if h.is_null() { return None; }
        let proc = b"StrCmpLogicalW\0";
        let f = unsafe { GetProcAddress(h, proc.as_ptr()) };
        if f.is_null() { return None; }
        Some(unsafe { std::mem::transmute::<*mut std::ffi::c_void, StrCmpLogicalW>(f) })
    });
    match func {
        Some(f) => {
            let wa: Vec<u16> = OsStr::new(a).encode_wide().chain(std::iter::once(0)).collect();
            let wb: Vec<u16> = OsStr::new(b).encode_wide().chain(std::iter::once(0)).collect();
            let r = unsafe { f(wa.as_ptr(), wb.as_ptr()) };
            r.cmp(&0)
        }
        None => a.cmp(b),
    }
}

#[cfg(not(windows))]
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.cmp(b)
}

pub fn scan_skins(osu_path: &str) -> Vec<SkinInfo> {
    scan_dir(&crate::shell::osu_path::get_skins_path(osu_path))
}

pub(crate) fn scan_dir(skins_dir: &std::path::Path) -> Vec<SkinInfo> {
    let mut out: Vec<SkinInfo> = Vec::new();
    if !skins_dir.is_absolute() {
        return out;
    }
    let Ok(rd) = std::fs::read_dir(skins_dir) else { return out };
    for entry in rd.flatten() {
        let ft = match entry.file_type() { Ok(t) => t, Err(_) => continue };
        if !ft.is_dir() { continue; }
        let Ok(name) = entry.file_name().into_string() else { continue };
        let dir = entry.path();
        let has_skin_ini = dir.join("skin.ini").exists();
        let path = dir.to_string_lossy().to_string();
        out.push(SkinInfo { name, has_skin_ini, path });
    }
    out.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    out
}
