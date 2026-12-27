//! Read the built-in effects from the user's stable installation.
//! The PE manifest reader is shared with lazer. The .resources entries are
//! read as bytes and only their embedded PNG payloads are used.

use std::{collections::HashMap, path::Path};

use crate::lazer::resources::ResourceDll;

use super::{STABLE_EFFECTS, TextureMode};

pub(super) fn load(root: &Path, mode: TextureMode) -> HashMap<String, Vec<u8>> {
    let mut effects = HashMap::new();
    for part in ["ui", "gameplay"] {
        let manifest = format!("osu_{part}.ResourcesStore.resources");
        let Ok(Some(bytes)) = ResourceDll::open(&root.join(format!("osu!{part}.dll")))
            .and_then(|dll| dll.read_manifest(&manifest))
        else {
            continue;
        };
        for (_, name, _) in STABLE_EFFECTS.iter().filter(|(_, _, from)| *from == part) {
            let hi_res = format!("{name}@2x");
            let order = match mode {
                TextureMode::Hd => [hi_res.as_str(), *name],
                _ => [*name, hi_res.as_str()],
            };
            for key in order {
                if let Some(png) = bitmap_png(&bytes, key) {
                    effects.insert(format!("__stable_fx/{key}.png"), png.to_vec());
                    break;
                }
            }
        }
    }
    effects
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

fn bitmap_png<'a>(bytes: &'a [u8], key: &str) -> Option<&'a [u8]> {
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
    let data = bytes.get(data..)?;
    let target: Vec<u8> = key.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for i in 0..count {
        let mut name = read_u32(bytes, positions + i * 4)?;
        let len = read_7bit(names, &mut name)?;
        let end = name.checked_add(len)?;
        if names.get(name..end)? == target {
            let start = read_u32(names, end)?;
            return embedded_png(data.get(start..)?);
        }
    }
    None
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
