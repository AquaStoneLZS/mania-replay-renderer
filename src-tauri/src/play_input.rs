//! Shared native play inputs for preview and export. No Tauri or webview state.

use std::{fs, path::{Path, PathBuf}};

use crate::{
    beatmap_resources::{self, BeatmapResources, SetFiles},
    judge, osr::Replay, osu, osu_db, scores_db, shell::import::md5_hex, skin, songselect_data,
};

#[cfg(test)]
mod tests;

pub(crate) fn read_replay(osr_path: &Path) -> Result<(Vec<u8>, Replay), String> {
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

pub(crate) enum Play<'a> {
    Replay(&'a Replay),
    Auto(f32),
}

/// The matched bytes, their parsed chart and sidecars stay together. Library
/// lookup and temporary pack ownership belong to the caller.
pub(crate) struct PlayInput<'a> {
    path: &'a Path,
    text: String,
    pub md5: String,
    pub chart: osu::Beatmap,
    pub keys: usize,
    pub files: SetFiles,
    pub resources: BeatmapResources,
    pub replay: Option<&'a Replay>,
    pub rate: f32,
}

impl<'a> PlayInput<'a> {
    pub fn load(path: &'a Path, files: Option<SetFiles>, play: Play<'a>) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("cannot read chart: {e}"))?;
        Self::from_bytes(path, bytes, files, play)
    }

    pub fn from_bytes(
        path: &'a Path, bytes: Vec<u8>, files: Option<SetFiles>, play: Play<'a>,
    ) -> Result<Self, String> {
        let (replay, rate) = match play {
            Play::Replay(replay) => (Some(replay), replay.rate()),
            Play::Auto(rate) => (None, if rate > 0.0 { rate } else { 1.0 }),
        };
        // Replay identity includes the BOM and the original line endings.
        let md5 = md5_hex(&bytes);
        if replay.is_some_and(|r| !r.beatmap_md5.eq_ignore_ascii_case(&md5)) {
            return Err("beatmap contents do not match the replay".into());
        }
        let text = String::from_utf8(bytes).map_err(|e| format!("chart parse failed: {e}"))?;
        let source = text.trim_start_matches('\u{feff}');
        let chart = osu::Beatmap::parse(source).map_err(|e| format!("chart parse failed: {e}"))?;
        if chart.mode != 3 {
            return Err("the beatmap is not an osu!mania chart".into());
        }
        let keys = chart.circle_size.round() as usize;
        if keys == 0 {
            return Err("chart parse failed: circle size decodes to 0 keys".into());
        }
        match replay {
            Some(r) => {
                r.column_order(keys)?;
            }
            None => judge::check_keys(keys)?,
        }
        let files = match files {
            Some(files) => files,
            None => chart_files(path, &md5)?,
        };
        let resources = beatmap_resources::collect(source, &files);
        Ok(Self { path, text, md5, chart, keys, files, resources, replay, rate })
    }

    pub fn text(&self) -> &str {
        self.text.trim_start_matches('\u{feff}')
    }

    pub fn date_text(&self, auto_date: Option<&str>) -> String {
        match self.replay {
            Some(replay) => replay_date_text(replay),
            None => auto_date.map(str::to_owned).unwrap_or_else(auto_date_text),
        }
    }

    pub fn songselect(
        &self,
        library: &[osu_db::BeatmapEntry],
        root: Option<&Path>,
        profile: &songselect_data::Profile,
        scores: &[scores_db::ScoreEntry],
    ) -> songselect_data::SongSelect {
        let (entries, folder) = chart_set(library, &self.md5, self.path, &self.files, root);
        songselect_data::build(
            &entries, folder.as_deref(), &self.md5, &self.chart, &self.files,
            root.unwrap_or(Path::new(".")),
            // Only the profile can supply a player name for Auto.
            self.replay.map_or("", |r| r.player_name.as_str()),
            profile, scores, self.replay, self.rate,
        )
    }

    pub fn background(&self) -> Option<Vec<u8>> {
        let bg = self.resources.background.as_ref()?;
        match fs::read(&bg.path) {
            Ok(bytes) if bytes.len() <= 24 * 1024 * 1024 => Some(bytes),
            Ok(_) => {
                eprintln!("warning: background exceeds the 24 MiB limit");
                None
            }
            Err(e) => {
                eprintln!("warning: background unreadable: {e}");
                None
            }
        }
    }
}

pub(crate) fn skin_stack(
    dirs: &[PathBuf],
    root: Option<&Path>,
    texture_mode: skin::TextureMode,
    source: skin::StableSkinSource,
) -> skin::SkinStack {
    let stack = skin::SkinStack::new(dirs).with_texture_mode(texture_mode);
    match root {
        Some(root) => stack.with_stable_effects(root).with_default_source(root, source),
        None => stack,
    }
}

/// Where a chart's sidecar files are: a chart in lazer's file store resolves
/// them through its set, any other chart through its folder (decision D14).
pub(crate) fn chart_files(chart_path: &Path, chart_md5: &str) -> Result<SetFiles, String> {
    resolve_files(chart_path, || Ok(chart_md5.to_owned()))
}

// Folder-backed samples need no chart read or fresh digest on playback.
pub(crate) fn hit_files(chart_path: &Path) -> Option<SetFiles> {
    resolve_files(chart_path, || {
        fs::read(chart_path).map(|bytes| md5_hex(&bytes)).map_err(|e| e.to_string())
    }).ok()
}

fn resolve_files(chart_path: &Path, md5: impl FnOnce() -> Result<String, String>) -> Result<SetFiles, String> {
    if crate::lazer::install::data_dir().is_some_and(|dir| chart_path.starts_with(dir.join("files"))) {
        return Ok(crate::lazer::library::lookup(&md5()?)?.ok_or("beatmap not found in the lazer library")?.files);
    }
    Ok(SetFiles::Folder(chart_path.parent().unwrap_or(Path::new(".")).to_path_buf()))
}

/// Send the resolved selection (kind `None`) followed by its image bytes.
pub(crate) fn read_skin_files(
    stack: &skin::SkinStack,
    mut loaded: skin::LoadedSkin,
    songselect: &crate::songselect_data::SongSelect,
    mut consume: impl FnMut(Option<skin::ElementKind>, String, Vec<u8>),
) -> Result<(), String> {
    // Drop unused badges by kind, even if a note still needs their file.
    let needed = |kind: &skin::ElementKind| songselect.needs_texture(kind);
    loaded.found.retain(|(kind, _)| needed(kind));
    loaded.anims.retain(|(kind, _)| needed(kind));
    loaded.missing.retain(|(kind, _)| needed(kind));
    loaded.rejected_stable.retain(|(kind, _)| needed(kind));
    loaded.from_base.retain(needed);
    loaded.from_stable.retain(needed);
    let selection = serde_json::to_vec(&loaded).map_err(|e| format!("skin selection: {e}"))?;
    consume(None, skin::SELECTION.into(), selection);
    for (kind, name) in loaded.found {
        let name = name.to_string_lossy().to_string();
        let bytes = stack
            .read(&name)
            .ok_or_else(|| format!("skin file {name} unreadable"))?;
        consume(Some(kind), name, bytes);
    }
    Ok(())
}

fn replay_date_text(replay: &Replay) -> String {
    format_osr_date_unix((replay.timestamp_ticks - 621_355_968_000_000_000) / 10_000)
}

/// The date an Auto play shows: now.
fn auto_date_text() -> String {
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
fn chart_set<'a>(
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
        let md5 = md5_hex(&bytes);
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
