// Locate / validate the osu! install. Windows-only probes (osu! stable is
// Windows-only): %LOCALAPPDATA%\osu!, then X:\osu! on every drive the machine
// has, then a one-level scan of each drive for any directory containing
// osu!.exe (covers installs whose folder name has non-ASCII characters).
// Mirrors osu-path.js. A manually picked folder is checked by
// [`resolve_osu_dir`].

use std::path::{Path, PathBuf};

/// Drive roots present on this machine (`C:\`, `D:\`, ...): fixed and
/// removable drives only — optical, network and unmounted letters are
/// skipped so the probe never waits on them.
#[cfg(windows)]
fn logical_drive_roots() -> Vec<PathBuf> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    let mut roots = Vec::new();
    for (bit, letter) in ('A'..='Z').enumerate() {
        if mask & (1 << bit) == 0 {
            continue;
        }
        let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
        if matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, DRIVE_REMOVABLE | DRIVE_FIXED) {
            roots.push(PathBuf::from(format!("{letter}:\\")));
        }
    }
    roots
}

#[cfg(not(windows))]
fn logical_drive_roots() -> Vec<PathBuf> {
    Vec::new()
}

/// While alive, this thread's critical-error boxes are off, so an empty
/// card-reader slot fails quietly instead of raising a "no disk" box —
/// for the drive listing and every probe of those drives.
#[cfg(windows)]
struct QuietDriveErrors(Option<u32>);

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetThreadErrorMode(new_mode: u32, old_mode: *mut u32) -> i32;
}

#[cfg(windows)]
impl QuietDriveErrors {
    fn new() -> Self {
        const SEM_FAILCRITICALERRORS: u32 = 1;
        let mut previous = 0u32;
        let ok = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut previous) } != 0;
        QuietDriveErrors(ok.then_some(previous))
    }
}

#[cfg(windows)]
impl Drop for QuietDriveErrors {
    fn drop(&mut self) {
        if let Some(previous) = self.0 {
            unsafe { SetThreadErrorMode(previous, std::ptr::null_mut()) };
        }
    }
}

pub fn auto_detect() -> Option<String> {
    #[cfg(windows)]
    let _quiet = QuietDriveErrors::new();
    let local = std::env::var("LOCALAPPDATA").ok().map(PathBuf::from);
    detect_in(local.as_deref(), &logical_drive_roots())
}

fn detect_in(local_app_data: Option<&Path>, roots: &[PathBuf]) -> Option<String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(lad) = local_app_data {
        candidates.push(lad.join("osu!"));
    }
    for root in roots {
        candidates.push(root.join("osu!"));
    }
    for c in &candidates {
        if c.join("osu!.exe").exists() {
            return c.to_str().map(|s| s.to_string());
        }
    }
    // One-level drive scan: any directory mentioning osu (case/width
    // insensitive) that actually contains osu!.exe.
    for root in roots {
        let Ok(rd) = std::fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .map(|n| n.to_string_lossy().to_lowercase().contains("osu"))
                        .unwrap_or(false)
            })
            .collect();
        dirs.sort();
        for dir in dirs {
            if dir.join("osu!.exe").exists() {
                return dir.to_str().map(|s| s.to_string());
            }
        }
    }
    None
}

/// How many levels above a picked folder to look for the install root
/// (`osu!\Songs\<set>` is two below it).
const OSU_ROOT_SEARCH_LEVELS: usize = 3;

pub(crate) fn is_osu_root(dir: &Path) -> bool {
    dir.join("osu!.exe").is_file() || dir.join("osu!.db").is_file()
}

/// Check a manually picked osu! folder: it must hold osu!.exe or osu!.db.
/// A subfolder of the install (Songs, Skins, a skin or set folder) resolves
/// to the install root above it; anything else is rejected.
pub fn resolve_osu_dir(picked: &Path) -> Result<PathBuf, String> {
    picked
        .ancestors()
        .take(OSU_ROOT_SEARCH_LEVELS + 1)
        .find(|dir| is_osu_root(dir))
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("not an osu! folder: {}", picked.display()))
}

pub fn get_skins_path(osu_path: &str) -> PathBuf {
    PathBuf::from(osu_path).join("Skins")
}

pub(super) fn user_cfg(osu_path: &Path) -> Option<String> {
    let user = std::env::var("USERNAME").ok()?;
    let cfg = std::fs::read(osu_path.join(format!("osu!.{user}.cfg"))).ok()?;
    Some(String::from_utf8_lossy(&cfg).into_owned())
}

/// Read the current Windows user's universal offset (osu 官方 wiki).
pub fn global_offset_ms(osu_path: &Path) -> Option<i16> {
    parse_global_offset(&user_cfg(osu_path)?)
}

fn parse_global_offset(cfg: &str) -> Option<i16> {
    use crate::audio::GLOBAL_OFFSET_LIMIT_MS as LIMIT;
    cfg.trim_start_matches('\u{feff}').lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "Offset").then_some(())?;
        value.trim().parse::<i16>().ok().map(|ms| ms.clamp(-LIMIT, LIMIT))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_the_signed_universal_offset_setting() {
        assert_eq!(parse_global_offset("\u{feff} Offset = -130\r\nVolumeMusic = 50"), Some(-130));
        assert_eq!(parse_global_offset(" Offset=+12 \n"), Some(12));
        assert_eq!(parse_global_offset("Offset = 500"), Some(300));
        assert_eq!(parse_global_offset("LocalOffset = 43\nOffset = invalid"), None);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("osu-path-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn picked_folder_resolves_to_the_install_root_or_is_rejected() {
        let root = temp_dir("resolve");
        let install = root.join("osu!");
        let set = install.join("Songs").join("123 Artist - Title");
        std::fs::create_dir_all(&set).unwrap();
        std::fs::create_dir_all(install.join("Skins")).unwrap();
        std::fs::write(install.join("osu!.exe"), b"").unwrap();
        // The install itself, and subfolders at any depth up to the limit.
        assert_eq!(resolve_osu_dir(&install).unwrap(), install);
        assert_eq!(resolve_osu_dir(&install.join("Skins")).unwrap(), install);
        assert_eq!(resolve_osu_dir(&install.join("Songs")).unwrap(), install);
        assert_eq!(resolve_osu_dir(&set).unwrap(), install);
        // osu!.db alone also marks an install (portable copies without the exe).
        let db_only = root.join("copy");
        std::fs::create_dir_all(db_only.join("Skins")).unwrap();
        std::fs::write(db_only.join("osu!.db"), b"").unwrap();
        assert_eq!(resolve_osu_dir(&db_only.join("Skins")).unwrap(), db_only);
        // Unrelated folders, and ones too far below the root, are rejected.
        let err = resolve_osu_dir(&root).unwrap_err();
        assert!(err.starts_with("not an osu! folder: "), "{err}");
        let deep = install.join("Songs").join("a").join("b").join("c");
        std::fs::create_dir_all(&deep).unwrap();
        assert!(resolve_osu_dir(&deep).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn detection_covers_every_drive_root_given() {
        let local = temp_dir("detect-local");
        let g = temp_dir("detect-g");
        let h = temp_dir("detect-h");
        let roots = [g.clone(), h.clone()];
        assert_eq!(detect_in(Some(&local), &roots), None);
        // A second drive beyond the common C-F range, plain X:\osu! layout.
        std::fs::create_dir_all(h.join("osu!")).unwrap();
        std::fs::write(h.join("osu!").join("osu!.exe"), b"").unwrap();
        assert_eq!(detect_in(Some(&local), &roots), h.join("osu!").to_str().map(String::from));
        // Non-ASCII folder name found by the one-level scan; LOCALAPPDATA wins.
        std::fs::create_dir_all(g.join("OSU！")).unwrap();
        std::fs::write(g.join("OSU！").join("osu!.exe"), b"").unwrap();
        assert_eq!(detect_in(Some(&local), &roots), h.join("osu!").to_str().map(String::from));
        std::fs::remove_dir_all(h.join("osu!")).unwrap();
        assert_eq!(detect_in(Some(&local), &roots), g.join("OSU！").to_str().map(String::from));
        for dir in [local, g, h] {
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn drive_enumeration_lists_the_system_drive() {
        let system = std::env::var("SystemDrive").expect("SystemDrive");
        let roots = logical_drive_roots();
        let expected = PathBuf::from(format!("{system}\\"));
        assert!(roots.contains(&expected), "{roots:?} lacks {expected:?}");
        assert!(roots.iter().all(|r| r.exists()));
    }

    #[cfg(windows)]
    #[test]
    fn quiet_drive_errors_last_until_dropped() {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetThreadErrorMode() -> u32;
        }
        const SEM_FAILCRITICALERRORS: u32 = 1;
        let before = unsafe { GetThreadErrorMode() };
        {
            let _quiet = QuietDriveErrors::new();
            // Still on after the drive listing, for the probes that follow.
            let _ = logical_drive_roots();
            assert_ne!(unsafe { GetThreadErrorMode() } & SEM_FAILCRITICALERRORS, 0);
        }
        assert_eq!(unsafe { GetThreadErrorMode() }, before);
    }
}

/// Resolve a skin name to its absolute path under osu!/Skins.
pub fn get_skin_path(osu_path: &str, skin_name: &str) -> PathBuf {
    get_skins_path(osu_path).join(skin_name)
}
