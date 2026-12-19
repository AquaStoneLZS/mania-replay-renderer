//! Beatmap resource resolution — the ONE layer that maps a .osu text to
//! its sidecar files (audio, background; later: video / hitsound samples).
//! Both session entries funnel through here: the replay path (chart matched
//! via osu!.db) and the dragged-in .osu path, so a new chart element is
//! added in one place (D12 follow-up: the "公共接口" ask).
//!
//! Pure parsing — no filesystem access: names resolve through [`SetFiles`],
//! by joining against the chart directory per the osu! wiki (AudioFilename
//! and [Events] Background/Video all live relative to the .osu's folder;
//! existence checks belong to the consumer), or through a lazer beatmap
//! set's file list.

use std::path::PathBuf;

/// Where a chart's sidecar files live.
#[derive(Debug, Clone, PartialEq)]
pub enum SetFiles {
    /// The chart's folder (stable Songs, the imported library, a dragged .osu).
    Folder(PathBuf),
    /// A lazer beatmap set: (filename, stored path) pairs from its realm
    /// file list; the stored files are named by hash.
    Stored(Vec<(String, PathBuf)>),
}

impl SetFiles {
    /// The path for a filename the chart names. Stored sets match ignoring
    /// case (lazer `BeatmapSetInfoExtensions.GetFile`) and yield `None` for
    /// a name the set does not hold.
    pub fn resolve(&self, name: &str) -> Option<PathBuf> {
        match self {
            Self::Folder(dir) => Some(dir.join(name)),
            Self::Stored(files) => files
                .iter()
                .find(|(filename, _)| filename.eq_ignore_ascii_case(name))
                .map(|(_, path)| path.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BeatmapResources {
    /// [General] `AudioFilename` joined onto the chart directory; `None`
    /// when the key is missing/empty (silent preview still works).
    pub audio_path: Option<PathBuf>,
    /// [General] `AudioLeadIn` — ms of silence before the audio starts.
    pub audio_lead_in_ms: u32,
    /// [General] `PreviewTime` (ms; negative = unset).
    pub preview_time_ms: i32,
    pub countdown: i32,
    pub countdown_offset: i32,
    /// [Events] `0,0,"bg.jpg",x,y` — background image reference. Offsets
    /// kept raw (osu! pixels from screen centre) for whoever renders it
    /// (D7: v1 does not render the background).
    pub background: Option<BackgroundRef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BackgroundRef {
    pub path: PathBuf,
    pub x_offset: i32,
    pub y_offset: i32,
}

/// Parse the resource-bearing fields out of the raw .osu text. Section
/// semantics per the wiki: [General] holds `Key: Value` lines; [Events]
/// holds comma-separated event lines where type `0`/`Background` carries
/// the image. Later sections are ignored — [General] always precedes
/// [Events] in real files, and a repeated key keeps its FIRST value here
/// (same as stable's ini loader).
pub fn collect(chart_text: &str, files: &SetFiles) -> BeatmapResources {
    let mut res = BeatmapResources {
        audio_path: None,
        audio_lead_in_ms: 0,
        preview_time_ms: -1,
        countdown: 1,
        countdown_offset: 0,
        background: None,
    };

    let mut section = "";
    for raw in chart_text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') {
            section = line.trim_end_matches(']').trim_start_matches('[');
            continue;
        }
        match section {
            "General" => {
                if let Some((k, v)) = line.split_once(':') {
                    let v = v.trim().trim_matches('"');
                    match k.trim() {
                        // First value wins; `None` only when no non-empty
                        // AudioFilename appeared.
                        "AudioFilename" if res.audio_path.is_none() && !v.is_empty() => {
                            res.audio_path = files.resolve(v);
                        }
                        "AudioLeadIn" => res.audio_lead_in_ms = v.parse().unwrap_or(0),
                        "PreviewTime" => res.preview_time_ms = v.parse().unwrap_or(-1),
                        "Countdown" => res.countdown = v.parse().unwrap_or(1),
                        "CountdownOffset" => res.countdown_offset = v.parse().unwrap_or(0),
                        _ => {}
                    }
                }
            }
            "Events" => {
                if res.background.is_none() {
                    res.background = parse_background_line(line, files);
                }
            }
            _ => {}
        }
    }
    res
}

/// [Events] background line: `0,0,"file.jpg",x,y` (type may be the number
/// or the name; the filename may be quoted and then contain commas; the
/// trailing offsets are optional, defaulting to 0).
fn parse_background_line(line: &str, files: &SetFiles) -> Option<BackgroundRef> {
    let mut parts = line.split(',');
    let ty = parts.next()?.trim();
    let is_bg = ty.eq_ignore_ascii_case("Background") || ty == "0";
    if !is_bg {
        return None;
    }
    let _start = parts.next()?; // start-time field, unused
    // Quoted filename (commas allowed inside) between the first pair of `"`.
    if let Some(open) = line.find('"') {
        let close = line[open + 1..].find('"')? + open + 1;
        let name = &line[open + 1..close];
        if name.is_empty() {
            return None;
        }
        let after = line[close + 1..].trim_start_matches(',');
        let mut it = after.split(',');
        let x = it.next().unwrap_or("0").trim().parse().unwrap_or(0);
        let y = it.next().unwrap_or("0").trim().parse().unwrap_or(0);
        return Some(BackgroundRef {
            path: files.resolve(name)?,
            x_offset: x,
            y_offset: y,
        });
    }
    // Unquoted: the filename is the third comma field (no commas inside).
    let name = parts.next()?.trim();
    if name.is_empty() {
        return None;
    }
    let x = parts.next().unwrap_or("0").trim().parse().unwrap_or(0);
    let y = parts.next().unwrap_or("0").trim().parse().unwrap_or(0);
    Some(BackgroundRef {
        path: files.resolve(name)?,
        x_offset: x,
        y_offset: y,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_of(text: &str) -> BeatmapResources {
        collect(text, &SetFiles::Folder(PathBuf::from("/charts/set")))
    }

    const HEAD: &str = "osu file format v14\n\n[General]\nMode: 3\n";

    #[test]
    fn general_fields_resolve_against_chart_dir() {
        let r = collect_of(&format!(
            "{HEAD}AudioFilename: audio/track.mp3\nAudioLeadIn: 500\nPreviewTime: 12345\n\n[HitObjects]\n"
        ));
        assert_eq!(r.audio_path, Some(PathBuf::from("/charts/set/audio/track.mp3")));
        assert_eq!(r.audio_lead_in_ms, 500);
        assert_eq!(r.preview_time_ms, 12345);
        assert_eq!(r.background, None);
    }

    #[test]
    fn quoted_background_with_offsets() {
        let r = collect_of(&format!(
            "{HEAD}AudioFilename: a.mp3\n\n[Events]\n// Comments and other events are skipped\n2,1000,9000\n0,0,\"bg, big.jpg\",-40,120\nVideo,500,\"v.avi\"\n"
        ));
        let bg = r.background.expect("background parsed");
        assert_eq!(bg.path, PathBuf::from("/charts/set/bg, big.jpg"));
        assert_eq!((bg.x_offset, bg.y_offset), (-40, 120));
    }

    #[test]
    fn unquoted_background_named_type_and_default_offsets() {
        let r = collect_of(&format!(
            "{HEAD}AudioFilename: a.mp3\n\n[Events]\nBackground,0,bg.jpg\n"
        ));
        let bg = r.background.expect("background parsed");
        assert_eq!(bg.path, PathBuf::from("/charts/set/bg.jpg"));
        assert_eq!((bg.x_offset, bg.y_offset), (0, 0));
    }

    #[test]
    fn stored_sets_resolve_names_ignoring_case() {
        let files = SetFiles::Stored(vec![
            ("Audio.MP3".into(), PathBuf::from("/lazer/files/a/ab/abc")),
            ("bg.jpg".into(), PathBuf::from("/lazer/files/d/de/def")),
        ]);
        let r = collect(
            &format!("{HEAD}AudioFilename: audio.mp3

[Events]
0,0,\"BG.JPG\",0,0
"),
            &files,
        );
        assert_eq!(r.audio_path, Some(PathBuf::from("/lazer/files/a/ab/abc")));
        assert_eq!(r.background.unwrap().path, PathBuf::from("/lazer/files/d/de/def"));
        // A name the set does not hold resolves to nothing.
        let r = collect(&format!("{HEAD}AudioFilename: other.ogg
"), &files);
        assert_eq!(r.audio_path, None);
    }

    #[test]
    fn missing_audio_and_garbage_numbers_fall_back() {
        let r = collect_of(&format!("{HEAD}AudioLeadIn: NaN\nPreviewTime:\n"));
        assert_eq!(r.audio_path, None);
        assert_eq!(r.audio_lead_in_ms, 0);
        assert_eq!(r.preview_time_ms, -1);
    }
}
