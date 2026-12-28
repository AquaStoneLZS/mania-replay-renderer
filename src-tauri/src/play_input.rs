//! Shared native play inputs for preview and export. No Tauri or webview state.

use std::path::{Path, PathBuf};

use crate::{beatmap_resources::{self, SetFiles}, osu, osu_db, skin};

/// Where a chart's sidecar files are: a chart in lazer's file store resolves
/// them through its set, any other chart through its folder (decision D14).
pub(crate) fn chart_files(chart_path: &Path, chart_md5: &str) -> Result<SetFiles, String> {
    if crate::lazer::install::data_dir().is_some_and(|dir| chart_path.starts_with(dir.join("files"))) {
        return Ok(crate::lazer::library::lookup(chart_md5)?.ok_or("beatmap not found in the lazer library")?.files);
    }
    Ok(SetFiles::Folder(chart_path.parent().unwrap_or(Path::new(".")).to_path_buf()))
}

/// Hand every file the stacked skin load needs to `consume`: the manifest
/// and each layer's skin.ini (kind `None`), then the required elements.
pub(crate) fn read_skin_files(
    stack: &skin::SkinStack,
    loaded: skin::LoadedSkin,
    songselect: &crate::songselect_data::SongSelect,
    mut consume: impl FnMut(Option<skin::ElementKind>, String, Vec<u8>),
) -> Result<(), String> {
    // A converted HUD is opt-in and atomic. Never mix files across layers.
    if let Some(dir) = stack.tosu_hud.as_ref().filter(|_| loaded.layout.keys == 4) {
        use crate::gpu::tosu::{ATLAS, LAYOUT, MAX_JSON, MAX_PNG};
        use std::io::Read;
        let read = |name: &str, limit: usize| -> Result<Vec<u8>, String> {
            let mut bytes = Vec::new();
            std::fs::File::open(dir.join(name))
                .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
                .map_err(|e| format!("{name}: {e}"))?;
            Ok(bytes)
        };
        let layout = read("tosu-hud.json", MAX_JSON)?;
        let png = read("tosu-hud.png", MAX_PNG)?;
        crate::gpu::tosu::check_size(&layout, &png)?;
        consume(None, LAYOUT.to_owned(), layout);
        consume(None, ATLAS.to_owned(), png);
    }
    let mut unused = 0u8;
    for grade in 0..6 {
        if !songselect.needs_texture(&skin::ElementKind::RankingGradeSmall { grade }) {
            unused |= 1 << grade;
        }
    }
    if unused != 0 {
        consume(None, skin::UNUSED_SMALL_GRADES.into(), vec![unused]);
    }
    for layer in 0..stack.layers() {
        let key = skin::layer_key(layer, "skin.ini");
        let bytes = stack.read(&key).unwrap_or_default();
        consume(None, key, bytes);
    }
    for (kind, name) in loaded.found {
        if !songselect.needs_texture(&kind) { continue; }
        let name = name.to_string_lossy().to_string();
        let bytes = stack
            .read(&name)
            .ok_or_else(|| format!("skin file {name} unreadable"))?;
        consume(Some(kind), name, bytes);
    }
    Ok(())
}

pub(crate) fn replay_date_text(replay: &crate::osr::Replay) -> String {
    format_osr_date_unix((replay.timestamp_ticks - 621_355_968_000_000_000) / 10_000)
}

/// The date an Auto play shows: now.
pub(crate) fn auto_date_text() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    format_osr_date_unix(now.map_or(0, |d| d.as_millis() as i64))
}

/// Format the replay's UTC timestamp using the user's local date and time.
fn format_osr_date_unix(unix_ms: i64) -> String {
    #[cfg(windows)]
    if let Some(local) = windows_replay_date(unix_ms) {
        return local;
    }

    let secs = unix_ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (h, mi, sec) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y}/{m}/{d} {h}:{mi:02}:{sec:02}")
}

#[cfg(windows)]
fn windows_replay_date(unix_ms: i64) -> Option<String> {
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx},
    };

    const FILETIME_UNIX_EPOCH_MS: i64 = 11_644_473_600_000;
    let ticks = u64::try_from(unix_ms.checked_add(FILETIME_UNIX_EPOCH_MS)?.checked_mul(10_000)?).ok()?;
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // The conversion writes into initialized, independent buffers. A null
    // time zone and locale select the current user's Windows settings.
    unsafe {
        if FileTimeToSystemTime(&file_time, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTimeEx(null(), &utc, &mut local) == 0
        {
            return None;
        }
        let mut date = [0; 128];
        let mut time = [0; 128];
        let date_len = GetDateFormatEx(
            null(), DATE_SHORTDATE, &local, null(), date.as_mut_ptr(), date.len() as i32, null(),
        );
        let time_len = GetTimeFormatEx(null(), 0, &local, null(), time.as_mut_ptr(), time.len() as i32);
        if date_len <= 0 || time_len <= 0 {
            return None;
        }
        let date = String::from_utf16(&date[..date_len as usize - 1]).ok()?;
        let time = String::from_utf16(&time[..time_len as usize - 1]).ok()?;
        Some(format!("{date} {time}"))
    }
}

/// 同目录兄弟难度兜底扫描（拖 .osu 且 osu!.db 未命中时）：解析目录下每个
/// .osu 合成 `BeatmapEntry`（元数据 + 键数/OD/HP + 内容 MD5；星级与物件
/// 计数无来源 → None/0，渲染端自然降级：行星行不画）。目录可能不在 Songs 下，
/// `filename` 同 [`lazer_set_entries`] 记绝对路径。
fn scan_sibling_entries(chart_path: &Path) -> Vec<osu_db::BeatmapEntry> {
    let Ok(chart_path) = std::path::absolute(chart_path) else {
        return Vec::new();
    };
    let Some(dir) = chart_path.parent() else {
        return Vec::new();
    };
    let folder_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let charts = read.flatten().map(|entry| entry.path()).filter(|path| {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("osu"))
    });
    chart_entries(&folder_name, charts.map(|path| (path.to_string_lossy().into_owned(), path)))
}

/// 同包难度（lazer 谱面集）：取集内全部 .osu。存储库文件按哈希命名、散在
/// 不同子目录，`filename` 记绝对路径——选曲数据按目录拼接（`Path::join`）
/// 时绝对路径原样保留。
fn lazer_set_entries(files: &beatmap_resources::SetFiles) -> Vec<osu_db::BeatmapEntry> {
    let beatmap_resources::SetFiles::Stored(files) = files else {
        return Vec::new();
    };
    let charts = files
        .iter()
        .filter(|(name, _)| name.to_ascii_lowercase().ends_with(".osu"))
        .map(|(_, path)| (path.to_string_lossy().into_owned(), path.clone()));
    chart_entries(LAZER_SET_FOLDER, charts)
}

/// Only use the stable listing for the indexed file. Copies with the same
/// hash can have different siblings, backgrounds and song audio.
pub(crate) fn chart_set<'a>(
    library: &'a [osu_db::BeatmapEntry],
    chart_md5: &str,
    chart_path: &Path,
    files: &SetFiles,
    osu_root: Option<&Path>,
) -> (std::borrow::Cow<'a, [osu_db::BeatmapEntry]>, Option<String>) {
    if matches!(files, SetFiles::Stored(_)) {
        return (lazer_set_entries(files).into(), Some(LAZER_SET_FOLDER.to_string()));
    }
    if let (Some(root), Some(entry)) = (osu_root, osu_db::find(library, chart_md5)) {
        if root.join("Songs").join(&entry.folder_name).join(&entry.filename) == chart_path {
            return (library.into(), Some(entry.folder_name.clone()));
        }
    }
    let scanned = scan_sibling_entries(chart_path);
    let folder = scanned.first().map(|e| e.folder_name.clone());
    (scanned.into(), folder)
}

/// Group key of a lazer set's entries (the only set in their list).
const LAZER_SET_FOLDER: &str = "lazer";

/// `BeatmapEntry` per mania chart: (`filename` field, file to parse).
fn chart_entries(
    folder_name: &str,
    charts: impl Iterator<Item = (String, PathBuf)>,
) -> Vec<osu_db::BeatmapEntry> {
    use md5::{Digest, Md5};
    let folder_name = folder_name.to_string();
    let mut out = Vec::new();
    for (filename, path) in charts {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let Ok(chart) = osu::Beatmap::parse(text) else {
            continue;
        };
        if chart.mode != 3 {
            continue;
        }
        let md5 = {
            let mut h = Md5::new();
            h.update(&bytes);
            h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let bpm = chart
            .timing_points
            .iter()
            .find_map(|tp| match tp {
                osu::TimingPoint::Uninherited { beat_length, .. } if *beat_length > 0.0 => {
                    Some((60_000.0 / *beat_length) as f32)
                }
                _ => None,
            })
            .unwrap_or(120.0);
        out.push(osu_db::BeatmapEntry {
            md5,
            set_id: chart.set_id,
            filename,
            folder_name: folder_name.clone(),
            mode: 3,
            local_offset_ms: 0,
            artist: chart.artist.clone(),
            title: chart.title.clone(),
            artist_unicode: chart.artist_unicode.clone(),
            title_unicode: chart.title_unicode.clone(),
            creator: chart.creator.clone(),
            version: chart.version.clone(),
            cs: chart.circle_size,
            ar: chart.approach_rate,
            od: chart.overall_difficulty,
            hp: chart.hp_drain,
            hitcircles: 0,
            sliders: 0,
            spinners: 0,
            drain_time: 0,
            total_time: 0,
            bpm,
            stars: None,
            stars_dt: None,
            stars_ht: None,
            modified: 0,
            last_played: 0,
            status: 0,
            mania_grade: 9,
        });
    }
    // 目录序不稳定（写入/索引顺序）：按文件名排序保确定性。
    out.sort_by(|a, b| a.filename.cmp(&b.filename));
    out
}

#[test]
fn tosu_payload_preserves_the_small_grade_mask() {
    use crate::gpu::tosu::{ATLAS, LAYOUT};
    use std::{collections::HashMap, fs};

    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp")
        .join(format!("tosu-grades-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let layout = br#"{"version":1,"background":[0,0,1920,1080],"numbers":[]}"#;
    let png = tiny_skia::Pixmap::new(1920, 1080).unwrap().encode_png().unwrap();
    fs::write(dir.join("tosu-hud.json"), layout).unwrap();
    fs::write(dir.join("tosu-hud.png"), &png).unwrap();
    let stack = skin::SkinStack::new(std::slice::from_ref(&dir));
    let select = crate::songselect_data::SongSelect {
        payload: serde_json::json!({ "scores": [{ "grade": 2 }] }),
        ..Default::default()
    };
    for keys in [4, 7] {
        let mut files = HashMap::new();
        read_skin_files(&stack, stack.load(keys), &select, |_, name, bytes| {
            files.insert(name, bytes);
        }).unwrap();
        assert_eq!(files[skin::UNUSED_SMALL_GRADES], [0b11_1011]);
        assert_eq!(files.get(LAYOUT).map(Vec::as_slice), (keys == 4).then_some(layout.as_slice()));
        assert_eq!(files.get(ATLAS), (keys == 4).then_some(&png));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(test)]
mod chart_set_tests {
    use super::*;
    use crate::songselect_data;

    /// A chart dropped from outside every library: song select lists the
    /// charts next to it and finds their background there.
    #[test]
    fn a_chart_outside_the_library_lists_and_draws_its_own_folder() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../temp/auto-set-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 40, 255])).save(dir.join("bg.png")).unwrap();
        let text = |version: &str| format!(
            "osu file format v14\n\n[General]\nMode: 3\n\n[Metadata]\nTitle:T\nArtist:A\nCreator:C\nVersion:{version}\nBeatmapSetID:42\n\n\
             [Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\n[Events]\n0,0,\"bg.png\",0,0\n\n\
             [TimingPoints]\n0,500,4,1,0,50,1,0\n\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n"
        );
        for version in ["Easy", "Hard"] {
            std::fs::write(dir.join(format!("{version}.osu")), text(version)).unwrap();
        }
        let chart_path = dir.join("Hard.osu");
        let md5 = {
            use md5::{Digest, Md5};
            Md5::digest(text("Hard")).iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let files = chart_files(&chart_path, &md5).unwrap();
        let mut library = scan_sibling_entries(&chart_path);
        for entry in &mut library {
            entry.folder_name = "stable copy".into();
            entry.filename = Path::new(&entry.filename).file_name().unwrap().to_string_lossy().into();
        }
        let stable = dir.join("Songs/stable copy/Hard.osu");
        let (indexed, _) = chart_set(&library, &md5, &stable, &files, Some(&dir));
        assert!(matches!(indexed, std::borrow::Cow::Borrowed(_)));
        let (entries, folder) = chart_set(&library, &md5, &chart_path, &files, Some(&dir));
        assert_ne!(folder.as_deref(), Some("stable copy"));
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| Path::new(&e.filename).is_file()), "absolute paths");
        let select = songselect_data::build(
            &entries, folder.as_deref(), &md5, &osu::Beatmap::parse(&text("Hard")).unwrap(), &files,
            Path::new("."), "", &Default::default(), &[], None, 1.0,
        );
        assert!(select.images.iter().any(|(name, _)| name == "__ss_thumb0__.png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
