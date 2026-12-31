//! Shared lookup for stable hits and timed storyboard samples in both modes.
//! osu 官方 wiki, Client/File_formats/osu_(file_format)#hitsounds.
//! A custom index belongs to the beatmap only, never to the skin.

use std::{collections::HashMap, fs, path::{Path, PathBuf}};

use crate::{beatmap_resources::SetFiles, lazer_play::samples::SampleKey};
use super::SkinStack;

const EXTENSIONS: [&str; 3] = ["wav", "mp3", "ogg"];

#[derive(Default)]
pub(crate) struct Samples {
    // Descriptors that fall through to the same file share one decode.
    pub slots: Vec<Option<usize>>,
    pub files: Vec<Vec<u8>>,
}

#[derive(PartialEq, Eq, Hash)]
enum Source {
    File(PathBuf),
    Default(String),
}

fn map_path(files: &SetFiles, name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    if name.contains([':', '\0']) || name.split('/').any(|p| p.is_empty() || p.ends_with(['.', ' '])) {
        return None;
    }
    let path = files.resolve(&name)?;
    if let SetFiles::Folder(root) = files {
        // A map may name a subdirectory, including one reached through a link.
        let root = if root.as_os_str().is_empty() { Path::new(".") } else { root.as_path() };
        if !path.canonicalize().ok()?.starts_with(root.canonicalize().ok()?) {
            return None;
        }
    }
    path.is_file().then_some(path)
}

fn named_sample(files: &SetFiles, file: &str) -> Option<PathBuf> {
    let name = file.trim().trim_matches('"');
    if let Some(ext) = Path::new(name).extension().and_then(|s| s.to_str()) {
        if !EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
            return None;
        }
        return map_path(files, name);
    }
    EXTENSIONS.iter().find_map(|ext| map_path(files, &format!("{name}.{ext}")))
}

fn map_sample(files: &SetFiles, key: &SampleKey, stem: &str) -> Option<PathBuf> {
    if let Some(file) = &key.filename {
        return named_sample(files, file);
    }
    if !key.use_beatmap_samples() {
        return None;
    }
    let suffix = key.suffix().unwrap_or_default();
    EXTENSIONS.iter().find_map(|ext| map_path(files, &format!("{stem}{suffix}.{ext}")))
}

fn sound_bytes(path: &Path) -> Option<Vec<u8>> {
    if path.metadata().ok()?.len() > 16 * 1024 * 1024 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    // Do not feed an arbitrary text file or playlist to an audio decoder.
    let valid = (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"))
        || bytes.starts_with(b"OggS") || bytes.starts_with(b"ID3")
        || matches!(bytes.as_slice(), [0xff, b, ..] if b & 0xe0 == 0xe0);
    valid.then_some(bytes)
}

pub(crate) fn resolve(
    names: &[String], map: Option<&SetFiles>, skins: &SkinStack, beatmap_hitsounds: bool,
) -> Samples {
    let mut output = Samples::default();
    let mut loaded = HashMap::new();
    // A single preview reply contains the encoded files plus base64 overhead.
    let mut remaining = 128 * 1024 * 1024usize;
    let mut load = |source: Source| {
        *loaded.entry(source).or_insert_with_key(|source| {
            let bytes = match source {
                Source::File(path) => sound_bytes(path)?,
                Source::Default(stem) => skins.stable_defaults.as_ref()?.hit_sound(stem)?,
            };
            remaining = remaining.checked_sub(bytes.len())?;
            output.files.push(bytes);
            Some(output.files.len() - 1)
        })
    };
    output.slots = names.iter().map(|name| {
        // Storyboard samples are independent of beatmap hitsounds. A
        // missing event file must never turn into a skin hit.
        if let Some(file) = name.strip_prefix("sample:") {
            return load(Source::File(named_sample(map?, file)?));
        }
        let key: SampleKey = serde_json::from_str(name.strip_prefix("hit:")?).ok()?;
        if key.layered || !matches!(key.bank.as_str(), "normal" | "soft" | "drum")
            || !matches!(key.name.as_str(), "hitnormal" | "hitclap" | "hitfinish" | "hitwhistle")
        {
            return None;
        }
        let stem = format!("{}-{}", key.bank, key.name);
        if let Some(slot) = map.filter(|_| beatmap_hitsounds).and_then(|files| map_sample(files, &key, &stem))
            .and_then(|path| load(Source::File(path)))
        {
            return Some(slot);
        }
        for (root, index) in &skins.dirs {
            for ext in EXTENSIONS {
                let Some(rel) = index.get(&format!("{stem}.{ext}")) else { continue };
                if let Some(slot) = load(Source::File(root.join(rel))) {
                    return Some(slot);
                }
            }
        }
        load(Source::Default(stem))
    }).collect();
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(index: i32, file: Option<&str>) -> String {
        let key = SampleKey {
            bank: "soft".into(), name: "hitnormal".into(), custom_bank: index,
            filename: file.map(str::to_owned), layered: false,
        };
        format!("hit:{}", serde_json::to_string(&key).unwrap())
    }

    #[test]
    fn beatmap_indices_named_keys_and_skin_fallback_share_only_identical_files() {
        // File markers test source selection only. Decoding belongs to the hosts.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp")
            .join(format!("sample-selection-{}", std::process::id()));
        fs::create_dir_all(root.parent().unwrap()).unwrap();
        fs::create_dir(&root).unwrap();
        let top = root.join("top");
        let base = root.join("base");
        let map = root.join("map");
        for dir in [&top, &base, &map] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(top.join("soft-hitnormal.wav"), b"broken").unwrap();
        fs::write(top.join("SOFT-hitnormal.OGG"), b"OggStop").unwrap();
        fs::write(top.join("soft-hitnormal29.wav"), b"RIFFskinWAVE").unwrap();
        fs::write(base.join("soft-hitnormal.wav"), b"RIFFbaseWAVE").unwrap();
        fs::write(map.join("soft-hitnormal.wav"), b"RIFFbaseWAVE").unwrap();
        fs::write(map.join("soft-hitnormal2.mp3"), b"ID3two").unwrap();
        fs::write(map.join("custom.wav"), b"RIFFfileWAVE").unwrap();
        let names = [
            "nightcore-kick".into(), sample(0, None), sample(1, None), sample(2, None),
            sample(29, None), sample(1, Some("custom.wav")), sample(1, Some("custom")),
            sample(1, Some("../base/soft-hitnormal.wav")), sample(1, Some("custom.txt")),
        ];
        let stack = SkinStack::new(&[top.clone(), base.clone()]);
        let files = SetFiles::Folder(map.clone());
        let hits = resolve(&names, Some(&files), &stack, true);
        assert_eq!(hits.slots, [None, Some(0), Some(1), Some(2), Some(0), Some(3), Some(3), Some(0), Some(0)]);
        assert_eq!(hits.files, [b"OggStop".to_vec(), b"RIFFbaseWAVE".to_vec(), b"ID3two".to_vec(), b"RIFFfileWAVE".to_vec()]);
        let events = ["sample:custom.wav".into(), sample(1, Some("custom.wav")),
            "sample:missing.wav".into(), "sample:../top/soft-hitnormal.ogg".into()];
        let both = resolve(&events, Some(&files), &stack, true);
        assert_eq!(both.slots, [Some(0), Some(0), None, None]);
        let no_hits = resolve(&events, Some(&files), &stack, false);
        assert_eq!(no_hits.slots, [Some(0), Some(1), None, None]);
        assert_eq!(no_hits.files[0], b"RIFFfileWAVE");
        let stored = SetFiles::Stored(vec![("custom.WAV".into(), map.join("custom.wav"))]);
        let from_store = resolve(&names, Some(&stored), &stack, true);
        assert_eq!(from_store.files, [b"OggStop".to_vec(), b"RIFFfileWAVE".to_vec()]);
        let skin_only = resolve(&names, None, &stack, true);
        assert_eq!(skin_only.files, [b"OggStop".to_vec()]);
        assert!(skin_only.slots[1..].iter().all(|slot| *slot == Some(0)));
        fs::remove_file(top.join("SOFT-hitnormal.OGG")).unwrap();
        assert_eq!(resolve(&names, None, &stack, true).files, [b"RIFFbaseWAVE".to_vec()]);
        assert_eq!(resolve(&names, None, &SkinStack::new(&[]), true).slots, [None; 9]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "needs OSU_STABLE_DIR with local stable samples"]
    fn local_defaults_supply_unindexed_hit_sounds_only_in_auto_mode() {
        use super::super::StableSkinSource;
        let root = PathBuf::from(std::env::var_os("OSU_STABLE_DIR").unwrap());
        let mut names = Vec::new();
        for bank in ["normal", "soft", "drum"] {
            for name in ["hitnormal", "hitwhistle", "hitclap", "hitfinish"] {
                let key = SampleKey {
                    bank: bank.into(), name: name.into(), custom_bank: 29, filename: None, layered: false,
                };
                names.push(format!("hit:{}", serde_json::to_string(&key).unwrap()));
            }
        }
        let read = |mode| resolve(&names, None, &SkinStack::new(&[]).with_default_source(&root, mode), true);
        assert_eq!(read(StableSkinSource::Auto).files.len(), 12);
        assert_eq!(read(StableSkinSource::Builtin).files.len(), 0);
    }
}
