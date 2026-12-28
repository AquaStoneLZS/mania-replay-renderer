//! Resolve one replay to an exact chart before starting a preview session.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

use crate::{
    commands::{library, storage},
    lazer,
    osr::Replay,
    shell::{config_store, import, osu_path},
};

pub(super) fn read_replay(osr_path: &str) -> Result<(Vec<u8>, Replay), String> {
    let bytes = fs::read(osr_path).map_err(|_| "cannot read .osr file")?;
    let replay = parse_replay(&bytes)?;
    Ok((bytes, replay))
}

fn parse_replay(bytes: &[u8]) -> Result<Replay, String> {
    // A valid header alone does not mean that a replay can be played.
    let mut replay = Replay::parse(bytes).map_err(|e| format!("replay parse failed: {e}"))?;
    if replay.mode != 3 {
        return Err("the replay is not an osu!mania replay".into());
    }
    if replay.beatmap_md5.len() != 32 || !replay.beatmap_md5.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("invalid replay beatmap MD5".into());
    }
    if replay.frames.iter().all(|frame| frame.delta_ms == -12345) {
        return Err("the replay has no input frames".into());
    }
    replay.beatmap_md5.make_ascii_lowercase();
    Ok(replay)
}

fn retry(code: &str, message: &str) -> Value {
    json!({ "success": false, "code": code, "error": message })
}

fn stable(app: &AppHandle, md5: &str) -> Result<Vec<PathBuf>, String> {
    let Some(dir) = config_store::load(app)
        .osu_path
        .or_else(osu_path::auto_detect)
    else {
        return Ok(Vec::new());
    };
    let root = Path::new(&dir);
    let songs = root.join("Songs");
    Ok(library::charts(app, root)?
        .iter()
        .filter(|entry| entry.md5.eq_ignore_ascii_case(md5))
        .map(|entry| songs.join(&entry.folder_name).join(&entry.filename))
        .collect())
}

fn imported(app: &AppHandle, md5: &str) -> Result<Vec<PathBuf>, String> {
    let (root, _) = storage::roots(app)?;
    let default = app
        .path()
        .app_local_data_dir()
        .is_ok_and(|dir| dir.join("library") == root);
    Ok(storage::read_index(&root, default)?
        .into_iter()
        .filter(|entry| entry.md5.eq_ignore_ascii_case(md5))
        .map(|entry| root.join(entry.path))
        .collect())
}

fn stored(_: &AppHandle, md5: &str) -> Result<Vec<PathBuf>, String> {
    Ok(lazer::library::lookup(md5)?
        .into_iter()
        .map(|entry| entry.chart)
        .collect())
}

pub(super) fn in_libraries(app: &AppHandle, md5: &str) -> Result<PathBuf, Value> {
    // Only touch Realm and scan external folders when earlier sources miss.
    let sources = [stable, imported, stored, library::find_external];
    first_valid(sources.into_iter().map(|lookup| lookup(app, md5)), md5)
}

fn first_valid(
    sources: impl Iterator<Item = Result<Vec<PathBuf>, String>>,
    md5: &str,
) -> Result<PathBuf, Value> {
    let mut unavailable = false;
    for source in sources {
        let Ok(paths) = source else {
            unavailable = true;
            continue;
        };
        for path in paths {
            // A library index may outlive an edited or moved file.
            if fs::read(&path).is_ok_and(|bytes| import::md5_hex(&bytes) == md5) {
                return Ok(path);
            }
            unavailable = true;
        }
    }
    if unavailable {
        Err(retry(
            "unavailable",
            "one or more beatmap libraries are unavailable or out of date",
        ))
    } else {
        Err(retry("missing", "beatmap not found in the local libraries"))
    }
}

/// Explicit inputs take precedence over every library. In particular, a
/// different version of a map must not silently open a local copy.
pub(super) fn in_supplied(
    mut paths: Vec<PathBuf>,
    md5: &str,
    mut prepare_pack: impl FnMut(&Path) -> Result<Option<(PathBuf, String)>, String>,
) -> Result<(PathBuf, Option<String>), Value> {
    paths.sort();
    paths.dedup();
    let mut dirs = Vec::new();
    let mut explicit = true;
    let mut packs = Vec::new();
    let mut mismatch = false;
    let mut unreadable = false;
    // Check individual charts first. Walk supplied directories in a stable
    // order, then unpack archives only if no loose chart matched.
    loop {
        for path in paths {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                unreadable = true;
                continue;
            };
            if import::is_link(&meta) {
                unreadable |= explicit;
                continue;
            }
            if meta.is_dir() {
                dirs.push(path);
                continue;
            }
            let extension = path.extension().unwrap_or_default();
            if explicit
                && (extension.eq_ignore_ascii_case("osz") || extension.eq_ignore_ascii_case("zip"))
            {
                packs.push(path);
                continue;
            }
            if !meta.is_file() || !extension.eq_ignore_ascii_case("osu") {
                unreadable |= explicit;
                continue;
            }
            match import::checked_entry(&path, path.parent().unwrap_or(Path::new("")), "") {
                Ok(Some(entry)) if entry.md5 == md5 => return Ok((path, None)),
                Ok(Some(_)) => mismatch = true,
                Ok(None) => {}
                Err(_) => unreadable = true,
            }
        }
        let Some(dir) = dirs.pop() else { break };
        explicit = false;
        paths = Vec::new();
        let Ok(children) = fs::read_dir(dir) else {
            unreadable = true;
            continue;
        };
        for child in children {
            match child {
                Ok(child) => paths.push(child.path()),
                Err(_) => unreadable = true,
            }
        }
        paths.sort();
    }
    for path in packs {
        match prepare_pack(&path) {
            Ok(Some((chart, id))) => return Ok((chart, Some(id))),
            Ok(None) => mismatch = true,
            Err(e) if e == "no_mania" => {}
            Err(_) => unreadable = true,
        }
    }
    if unreadable {
        Err(retry(
            "package",
            "cannot read the supplied beatmap or archive",
        ))
    } else if mismatch {
        Err(retry(
            "mismatch",
            "beatmap contents do not match the replay",
        ))
    } else {
        Err(retry("no_mania", "no osu!mania charts found"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures(extension: &str) -> Vec<PathBuf> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let mut files: Vec<_> = fs::read_dir(root)
            .unwrap()
            .map(|file| file.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
            })
            .collect();
        files.sort();
        assert!(!files.is_empty());
        files
    }

    #[test]
    fn damaged_frame_blob_is_not_a_missing_chart() {
        let bytes = fs::read(&fixtures("osr")[0]).unwrap();
        let truncated = &bytes[..bytes.len() - 100];
        assert!(Replay::parse_header(truncated).is_ok());
        assert!(
            parse_replay(truncated)
                .unwrap_err()
                .starts_with("replay parse failed:")
        );
    }

    #[test]
    fn loose_files_and_folder_match_the_same_difficulty_in_either_order() {
        let mut charts = fixtures("osu");
        for path in fixtures("osr") {
            let (_, replay) = read_replay(path.to_str().unwrap()).unwrap();
            let md5 = &replay.beatmap_md5;
            let matches = |chart: &&PathBuf| import::md5_hex(&fs::read(chart).unwrap()) == *md5;
            let correct = charts.iter().find(matches).unwrap().clone();
            let wrong = charts.iter().find(|chart| !matches(chart)).unwrap().clone();
            let lookup = |paths| in_supplied(paths, md5, |_| panic!("unexpected archive"));
            assert_eq!(lookup(vec![wrong]).unwrap_err()["code"], "mismatch");
            assert_eq!(lookup(charts.clone()).unwrap(), (correct.clone(), None));
            charts.reverse();
            assert_eq!(lookup(charts.clone()).unwrap(), (correct.clone(), None));
            assert_eq!(
                lookup(vec![path.parent().unwrap().to_owned()]).unwrap(),
                (correct, None)
            );
        }
    }

    #[test]
    fn stale_files_and_offline_sources_are_skipped_until_an_exact_match() {
        let charts = fixtures("osu");
        let md5 = import::md5_hex(&fs::read(&charts[1]).unwrap());
        let offline = Err("offline".to_string());
        let stale = Ok(vec![charts[0].clone()]);
        let good = Ok(vec![charts[1].clone()]);
        let sources = [offline.clone(), stale.clone(), good]
            .into_iter()
            .chain(std::iter::from_fn(|| panic!("unnecessary lookup")));
        assert_eq!(first_valid(sources, &md5).unwrap(), charts[1]);
        for source in [offline, stale] {
            assert_eq!(
                first_valid(std::iter::once(source), &md5).unwrap_err()["code"],
                "unavailable"
            );
        }
        assert_eq!(
            first_valid(std::iter::once(Ok(vec![])), &md5).unwrap_err()["code"],
            "missing"
        );
    }

    #[test]
    fn archive_dispatch_stops_on_first_exact_match_and_skips_unrelated_archives_in_folders() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("pack-dispatch-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.osz");
        let b = dir.join("b.ZIP");
        let c = dir.join("c.osz");
        for path in [&a, &b, &c] {
            fs::write(path, []).unwrap();
        }
        let chart = fixtures("osu").remove(0);
        let md5 = import::md5_hex(&fs::read(&chart).unwrap());
        let mut calls = Vec::new();
        let result = in_supplied(vec![c, b.clone(), a.clone(), a.clone()], &md5, |path| {
            calls.push(path.to_owned());
            Ok((path == b.as_path()).then(|| (chart.clone(), "pack".into())))
        });
        assert_eq!(result.unwrap(), (chart.clone(), Some("pack".into())));
        assert_eq!(calls, [a.clone(), b.clone()]);
        assert_eq!(
            in_supplied(vec![a.clone(), chart.clone()], &md5, |_| unreachable!()).unwrap(),
            (chart, None)
        );
        assert_eq!(
            in_supplied(vec![dir.clone()], &md5, |_| unreachable!()).unwrap_err()["code"],
            "no_mania"
        );
        assert_eq!(
            in_supplied(vec![a], &md5, |_| Err("no_mania".into())).unwrap_err()["code"],
            "no_mania"
        );
        assert_eq!(
            in_supplied(vec![b], &md5, |_| Err("broken".into())).unwrap_err()["code"],
            "package"
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
