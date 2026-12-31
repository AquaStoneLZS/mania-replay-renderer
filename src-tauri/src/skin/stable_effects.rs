//! Read selected PNGs, hit samples and font byte arrays from local stable resources.
//! Never instantiate serialized objects from the resource store.

use std::{
    collections::HashMap,
    fs::{File, Metadata},
    io::{Cursor, Read, Seek, SeekFrom},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::SystemTime,
};

use crate::lazer::resources::ResourceDll;

use super::{STABLE_EFFECTS, TextureMode};

const PARTS: [&str; 2] = ["ui", "gameplay"];
// Keep just the latest installation and no open handles between loads.
// The cached bytes remain compressed, including across HD/SD switches.
static STORES: [Mutex<Option<Arc<Store>>>; PARTS.len()] = [const { Mutex::new(None) }; PARTS.len()];

#[derive(Clone)]
pub(super) struct StableDefaults([Option<Arc<Store>>; PARTS.len()]);

pub(super) fn defaults(root: &Path) -> Option<StableDefaults> {
    let stores = std::array::from_fn(|i| {
        let path = root.join(format!("osu!{}.dll", PARTS[i]));
        let stamp = stamp(&path.metadata().ok()?)?;
        let mut cache = STORES[i].lock().ok()?;
        if let Some(hit) = cache.as_ref().filter(|s| s.path == path && s.stamp == stamp) {
            return Some(Arc::clone(hit));
        }
        let dll = ResourceDll::open(&path).ok()?;
        let manifest = format!("osu_{}.ResourcesStore.resources", PARTS[i]);
        // Both name tables fit in 64 KiB. Leave room for future additions,
        // without trusting a corrupt data offset as an allocation size.
        let (range, prefix) = dll.read_manifest_prefix(&manifest, 256 * 1024).ok()??;
        let entries = index_records(&prefix, range)?;
        let store = Arc::new(Store { path, stamp, entries });
        *cache = Some(Arc::clone(&store));
        Some(store)
    });
    stores.iter().any(Option::is_some).then_some(StableDefaults(stores))
}

/// Keep all three faces from the same UI resource store. Font selection
/// is independent of the preference for built-in or local skin textures.
pub(crate) fn stable_aller(root: &Path) -> Option<[Vec<u8>; 3]> {
    let stores = defaults(root)?;
    let ui = stores.0[0].as_ref()?;
    let font = |key: &str| {
        let record = ui.record(ui.entries.get(key)?)?;
        let bytes = byte_array(&record)?;
        let face = ttf_parser::Face::parse(bytes, 0).ok()?;
        face.tables().glyf?;
        face.tables().cmap?;
        Some(bytes.to_vec())
    };
    Some([font("aller")?, font("aller_lt")?, font("aller_bd")?])
}

// ResourceReader v2 ByteArray: type code, little-endian length, raw bytes.
fn byte_array(record: &[u8]) -> Option<&[u8]> {
    let [32, rest @ ..] = record else { return None };
    let len = read_u32(rest, 0)?;
    rest.get(4..)?.get(..len)
}

impl StableDefaults {
    pub(super) fn hit_sound(&self, stem: &str) -> Option<Vec<u8>> {
        let gameplay = self.0[1].as_ref()?;
        let record = gameplay.record(gameplay.entries.get(stem)?)?;
        let wav = byte_array(&record)?;
        (wav.starts_with(b"RIFF") && wav.get(8..12) == Some(b"WAVE")).then(|| wav.to_vec())
    }

    // The skin probe asks for @2x first. Suppress that candidate only when
    // this same store has the SD image, retaining HD-only fallback images.
    fn find(&self, rel: &str, mode: TextureMode) -> Option<(&Store, &Entry)> {
        let key = rel.strip_suffix(".png")?;
        let (store, entry) = self.0.iter().flatten()
            .find_map(|s| s.entries.get(key).map(|entry| (s.as_ref(), entry)))?;
        if mode != TextureMode::Hd
            && key.strip_suffix("@2x").is_some_and(|sd| store.entries.contains_key(sd))
        {
            return None;
        }
        Some((store, entry))
    }

    pub(super) fn contains(&self, rel: &str, mode: TextureMode) -> bool {
        self.find(rel, mode).is_some()
    }

    pub(super) fn validate(&self, rel: &str, mode: TextureMode) -> bool {
        self.find(rel, mode).is_some_and(|(store, entry)| store.read(entry).is_some())
    }

    pub(super) fn read(&self, rel: &str, mode: TextureMode) -> Option<Vec<u8>> {
        let (store, entry) = self.find(rel, mode)?;
        store.read(entry).map(<[u8]>::to_vec)
    }
}

pub(super) fn load(root: &Path, mode: TextureMode) -> HashMap<String, Vec<u8>> {
    let mut effects = HashMap::new();
    let Some(stores) = defaults(root) else { return effects };
    for (part, store) in PARTS.into_iter().zip(stores.0) {
        let Some(store) = store else { continue };
        for (_, name, _) in STABLE_EFFECTS.iter().filter(|(_, _, from)| *from == part) {
            let hi_res = format!("{name}@2x");
            let order = match mode {
                TextureMode::Hd => [hi_res.as_str(), *name],
                _ => [*name, hi_res.as_str()],
            };
            for key in order {
                if let Some(png) = store.entries.get(key).and_then(|entry| store.read(entry)) {
                    effects.insert(format!("__stable_fx/{key}.png"), png.to_vec());
                    break;
                }
            }
        }
    }
    effects
}

struct Store {
    path: PathBuf,
    stamp: (SystemTime, u64),
    entries: HashMap<String, Entry>,
}

fn stamp(meta: &Metadata) -> Option<(SystemTime, u64)> {
    Some((meta.modified().ok()?, meta.len()))
}

struct Entry {
    range: Range<u64>,
    png: OnceLock<Vec<u8>>,
}

impl Store {
    fn record(&self, entry: &Entry) -> Option<Vec<u8>> {
        // Reopen on a cache miss only. Don't apply stale offsets to a
        // different DLL installed after the skin stack was constructed.
        let mut file = File::open(&self.path).ok()?;
        if stamp(&file.metadata().ok()?)? != self.stamp {
            return None;
        }
        let len = entry.range.end.checked_sub(entry.range.start)?;
        if len > 16 * 1024 * 1024 {
            return None;
        }
        let mut record = vec![0; len as usize];
        file.seek(SeekFrom::Start(entry.range.start)).ok()?;
        file.read_exact(&mut record).ok()?;
        Some(record)
    }

    fn read<'a>(&self, entry: &'a Entry) -> Option<&'a [u8]> {
        if let Some(bytes) = entry.png.get() {
            return Some(bytes);
        }
        let record = self.record(entry)?;
        let bytes = embedded_png(&record)?;
        // A corrupt image must fall through before the selected filename
        // and bytes are handed to the preview or export session.
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(64 * 1024 * 1024);
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        reader.limits(limits);
        reader.decode().ok()?;
        Some(entry.png.get_or_init(|| bytes.to_vec()))
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(offset..)?.get(..4)?.try_into().ok()?) as usize)
}

fn read_7bit(bytes: &[u8], offset: &mut usize) -> Option<usize> {
    let mut value = 0u32;
    for shift in (0..=28).step_by(7) {
        let b = *bytes.get(*offset)?;
        *offset += 1;
        if shift == 28 && b > 0x0f {
            return None;
        }
        value |= u32::from(b & 0x7f) << shift;
        if b < 128 {
            return Some(value as usize);
        }
    }
    None
}

fn index_records(bytes: &[u8], range: Range<u64>) -> Option<HashMap<String, Entry>> {
    // ResourceReader v2 layout: manager header, types, aligned name hashes
    // and offsets, UTF-16 names, then the typed data records.
    if read_u32(bytes, 0)? != 0xbeef_cace {
        return None;
    }
    let header = 12usize.checked_add(read_u32(bytes, 8)?)?;
    if read_u32(bytes, header)? != 2 {
        return None;
    }
    let count = read_u32(bytes, header + 4)?;
    let type_count = read_u32(bytes, header + 8)?;
    let mut cursor = header + 12;
    for _ in 0..type_count {
        let len = read_7bit(bytes, &mut cursor)?;
        cursor = cursor.checked_add(len)?;
    }
    let hashes = cursor.checked_add(7)? & !7;
    let positions = hashes.checked_add(count.checked_mul(4)?)?;
    let data_offset = positions.checked_add(count.checked_mul(4)?)?;
    let data = read_u32(bytes, data_offset)?;
    let names = bytes.get(data_offset + 4..data)?;
    let base = range.start.checked_add(data as u64)?;
    let mut records = Vec::with_capacity(count);
    for i in 0..count {
        let mut name = read_u32(bytes, positions + i * 4)?;
        let len = read_7bit(names, &mut name)?;
        let end = name.checked_add(len)?;
        let raw = names.get(name..end)?;
        if len % 2 != 0 { return None; }
        let units = raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>();
        let key = String::from_utf16(&units).ok()?.to_lowercase();
        let start = base.checked_add(read_u32(names, end)? as u64)?;
        records.push((start, key));
    }
    // Names are stored in hash order. Bound each record by the next
    // offset in file order, so a bad PNG never consumes its neighbour.
    records.sort_unstable_by_key(|(start, _)| *start);
    let mut entries = HashMap::with_capacity(count);
    let mut end = range.end;
    for (start, key) in records.into_iter().rev() {
        if start >= end { return None; }
        entries.insert(key, Entry { range: start..end, png: OnceLock::new() });
        end = start;
    }
    (!entries.is_empty()).then_some(entries)
}

fn embedded_png(record: &[u8]) -> Option<&[u8]> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    // The bitmap data is a serialized byte array. Its five-byte suffix
    // before the PNG is the little-endian length and the byte type code.
    // The bitmap header is short and no serialization objects are loaded.
    let start = record.get(..record.len().min(1024))?
        .windows(SIGNATURE.len()).position(|window| window == SIGNATURE)?;
    if *record.get(start.checked_sub(1)?)? != 2 {
        return None;
    }
    let len = read_u32(record, start.checked_sub(5)?)?;
    let png = record.get(start..start.checked_add(len)?)?;
    png.ends_with(b"IEND\xaeB\x60\x82").then_some(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use TextureMode::{Hd, Sd, SdStrict};

    // A ResourceReader directory without the data records. Each pair
    // supplies a name and an offset relative to the first data record.
    fn directory(names: &[(&str, u32)]) -> Vec<u8> {
        let mut index = Vec::new();
        for n in [0xbeef_cace, 1, 0, 2, names.len() as u32, 0] {
            index.extend(n.to_le_bytes());
        }
        index.resize(index.len() + 4 * names.len(), 0);
        let mut table = Vec::new();
        for &(name, offset) in names {
            index.extend((table.len() as u32).to_le_bytes());
            table.push((2 * name.len()) as u8);
            table.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
            table.extend(offset.to_le_bytes());
        }
        index.extend(((index.len() + 4 + table.len()) as u32).to_le_bytes());
        index.extend(table);
        index
    }

    impl crate::skin::SkinStack {
        pub(crate) fn test_hit_animation(path: &Path, broken: bool) -> Self {
            let png = tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap();
            let mut record = (png.len() as u32).to_le_bytes().to_vec();
            record.push(2);
            record.extend(png);
            let mut bytes = directory(&[("mania-hit300g-0", 0), ("mania-hit300g-1", record.len() as u32)]);
            bytes.extend(&record);
            if broken {
                record[17] = 0; // Break IHDR but keep frame 1 in the resource index.
            }
            bytes.extend(record);
            let entries = index_records(&bytes, 0..bytes.len() as u64).unwrap();
            std::fs::write(path, bytes).unwrap();
            let store = Store {
                path: path.to_owned(),
                stamp: stamp(&path.metadata().unwrap()).unwrap(),
                entries,
            };
            let mut stack = Self::new(&[]);
            stack.stable_defaults = Some(StableDefaults([None, Some(Arc::new(store))]));
            stack
        }
    }

    #[test]
    fn font_records_require_a_bounded_byte_array() {
        let record = [32, 3, 0, 0, 0, 10, 20, 30];
        assert_eq!(byte_array(&record), Some(&record[5..]));
        for length in 0..record.len() {
            assert!(byte_array(&record[..length]).is_none());
        }
        assert!(byte_array(&[33, 1, 0, 0, 0, 1]).is_none());
        assert!(byte_array(&[32, 255, 255, 255, 255]).is_none());
    }

    #[test]
    fn indexes_frames_by_name_without_loading_record_bytes() {
        let index = directory(&[("mania-note1L-0", 32), ("mania-note1L-0@2x", 0), ("only@2x", 48)]);
        let start = 700 + index.len() as u64;
        let entries = index_records(&index, 700..start + 80).unwrap();
        assert_eq!(entries["mania-note1l-0"].range, start + 32..start + 48);
        assert_eq!(entries["mania-note1l-0@2x"].range, start..start + 32);
        let store = Store { path: PathBuf::new(), stamp: (SystemTime::UNIX_EPOCH, 0), entries };
        let defaults = StableDefaults([None, Some(Arc::new(store))]);
        assert!(defaults.contains("mania-note1l-0@2x.png", Hd));
        for mode in [Sd, SdStrict] {
            assert!(!defaults.contains("mania-note1l-0@2x.png", mode));
            assert!(defaults.contains("mania-note1l-0.png", mode));
            assert!(defaults.contains("only@2x.png", mode));
        }
        assert!(!defaults.contains("skin.ini", Hd));
        assert!(!defaults.contains("mania-note1l-0.jpg", Hd));
        assert!(!defaults.validate("mania-note1l-0@2x.png", Hd));
    }

    #[test]
    fn rejects_truncated_tables_and_records_outside_the_manifest() {
        let index = directory(&[("sprite", 0), ("other", 8)]);
        let end = index.len() as u64 + 16;
        for len in 0..index.len() {
            assert!(index_records(&index[..len], 0..end).is_none());
        }
        assert!(index_records(&index, 0..end - 9).is_none());
        assert!(index_records(&directory(&[("sprite", 0), ("other", 0)]), 0..end).is_none());
    }

    #[test]
    fn only_validated_pngs_survive_an_installation_change() {
        let png = crate::skin::builtin::read("cursor@2x.png").unwrap();
        let mut record = (png.len() as u32).to_le_bytes().to_vec();
        record.push(2);
        record.extend_from_slice(png);
        let mut bad = record.clone();
        bad[17] = 0; // Broken IHDR, with both PNG signature and IEND intact.
        let size = record.len() as u32;
        let mut bytes = directory(&[("valid", 0), ("broken", size), ("uncached", 2 * size)]);
        bytes.extend(&record);
        bytes.extend(&bad);
        bytes.extend(&record);
        let entries = index_records(&bytes, 0..bytes.len() as u64).unwrap();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("stable-store-{}.resources", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let store = Store { path: path.clone(), stamp: stamp(&path.metadata().unwrap()).unwrap(), entries };
        let defaults = StableDefaults([Some(Arc::new(store)), None]);
        assert!(defaults.validate("valid.png", Hd));
        assert!(!defaults.validate("broken.png", Hd));
        bytes.push(0);
        std::fs::write(&path, &bytes).unwrap();
        assert!(!defaults.validate("uncached.png", Hd));
        std::fs::remove_file(path).unwrap();
        assert_eq!(defaults.read("valid.png", Hd).as_deref(), Some(png));
    }
}
