fn main() {
    // The WASM preview target compiles the host-agnostic core only —
    // tauri-build's context generation is native-only.
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        stamp_git_hash();
        return;
    }
    stamp_git_hash();
    stamp_profile();
    tauri_build::build();
}

/// Cargo's `PROFILE` only says debug or release; the profile's own name (e.g.
/// `fast`) is the folder that holds `build/` on the way to `OUT_DIR` (the
/// depth below `build/` differs between Cargo versions).
fn stamp_profile() {
    let out_dir = std::env::var("OUT_DIR").unwrap_or_default();
    let profile = std::path::Path::new(&out_dir)
        .ancestors()
        .find(|dir| dir.ends_with("build"))
        .and_then(|dir| dir.parent()?.file_name())
        .map_or_else(|| "unknown".into(), |name| name.to_string_lossy());
    println!("cargo:rustc-env=OSR_PROFILE={profile}");
}

/// Bake the short commit hash into the binary (`env!("OSR_BUILD_HASH")`) so
/// the preview HUD can answer "which build am I actually running" — stale
/// EXEs have bitten twice already (docs/dev/pitfalls §7). `.git/HEAD` as the
/// rerun trigger covers commits and branch switches (cargo's default
/// "any file changed" misses a pure git-state change); `--dirty` flags an
/// uncommitted tree so a stamp can never pretend to be a clean commit.
fn stamp_git_hash() {
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/refs");
    let describe = std::process::Command::new("git")
        .args(["describe", "--always", "--dirty"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(read_hash_from_git_files) // git CLI is flaky under some
        // build environments (npm/cmd spawns) — fall back to reading
        // .git directly so the stamp never silently degrades to "unknown"
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=OSR_BUILD_HASH={describe}");
}

/// `.git/HEAD` → `ref: refs/heads/<branch>` → the branch file holds the
/// 40-char commit hash. File-fallback: no dirty flag (the CLI path keeps
/// providing it).
fn read_hash_from_git_files() -> Option<String> {
    let head = std::fs::read_to_string("../.git/HEAD").ok()?;
    let ref_path = head.trim().strip_prefix("ref: ")?.trim().to_string();
    let loose = std::fs::read_to_string(format!("../.git/{ref_path}")).ok();
    let hash = match loose {
        Some(h) => h,
        None => {
            // loose ref missing → packed-refs lookup
            let packed = std::fs::read_to_string("../.git/packed-refs").ok()?;
            packed
                .lines()
                .find(|l| l.ends_with(&ref_path))
                .and_then(|l| l.split_whitespace().next().map(String::from))?
        }
    };
    let hash = hash.trim();
    if hash.len() >= 7 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(hash[..7].to_string())
    } else {
        None
    }
}
