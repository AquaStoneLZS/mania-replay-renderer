//! Read-only reader for lazer's `client.realm`.
//!
//! Format knowledge comes from realm-core v20.1.2 (Apache-2.0, read as a
//! format reference only; no code ported), the core that Realm .NET 20.1.0
//! bundles (lazer `osu.Game/osu.Game.csproj`). Only the leaf kinds lazer's
//! lookups need are decoded; anything else is reported, never guessed.
//!
//! Layout: a 24-byte file header (two top refs, `T-DB`, file format, flags
//! bit 0 selecting the live ref) → group top array (`[0]` table names, `[1]`
//! table refs) → table top (`[0]` spec, `[2]` cluster tree, `[3]` table key,
//! `[7]` link target table per column) → spec (`[0]` types, `[1]` names,
//! `[2]` attributes, `[5]` column keys whose low 16 bits index the cluster
//! leaf). Every node starts with an 8-byte header: byte 4 holds the
//! inner-node / has-refs / context flags, the width type and the width code;
//! bytes 5–7 the element count (big-endian). Odd values are tagged integers
//! (`value >> 1`), even values are refs (file offsets).
//!
//! The whole file is read at once so one consistent version is decoded even
//! while lazer keeps writing; nothing is ever written back.

use std::{collections::HashMap, path::Path};

/// realm-core 20.x writes file format 24.
const FILE_FORMAT: u8 = 24;
/// Streaming-form files keep the top ref in a trailing footer.
const FOOTER_COOKIE: u64 = 0x3034_1252_37E5_26C8;

const COL_INT: i64 = 0;
const COL_BOOL: i64 = 1;
const COL_STRING: i64 = 2;
const COL_TIMESTAMP: i64 = 8;
const COL_FLOAT: i64 = 9;
const COL_DOUBLE: i64 = 10;
const COL_LINK: i64 = 12;
/// How realm-core 13 and older typed a list of links. Upgrading such a file
/// to format 24 rewrites the column keys but leaves this value in the type
/// array (realm-core `Spec::migrate_column_keys`, pitfalls §26).
const COL_LEGACY_LINK_LIST: i64 = 13;
const COL_UUID: i64 = 17;
const ATTR_NULLABLE: i64 = 16;
const ATTR_LIST: i64 = 32;
const ATTR_COLLECTION: i64 = 32 | 64 | 128;

/// Cluster inner nodes without an offsets array place child `i` at
/// `i << (depth * 8)` (realm-core `node_shift_factor` in release builds).
const NODE_SHIFT: u32 = 8;

pub struct Realm {
    data: Vec<u8>,
    tables: Vec<TableData>,
    by_name: HashMap<String, usize>,
    by_key: HashMap<i64, usize>,
}

struct TableData {
    name: String,
    columns: Vec<Column>,
    /// Link target table key, indexed by column leaf index.
    link_targets: Vec<i64>,
    /// Row → (cluster leaf ref, index in that leaf).
    rows: Vec<(usize, usize)>,
    /// Object key → row.
    rows_by_key: HashMap<i64, usize>,
}

struct Column {
    name: String,
    kind: i64,
    attrs: i64,
    leaf: usize,
}

/// One decoded node: header fields plus its payload bytes.
struct Node<'a> {
    flags: u8,
    width: usize,
    size: usize,
    payload: &'a [u8],
}

impl Node<'_> {
    fn is_inner(&self) -> bool {
        self.flags & 0x80 != 0
    }

    fn has_refs(&self) -> bool {
        self.flags & 0x40 != 0
    }

    fn context(&self) -> bool {
        self.flags & 0x20 != 0
    }

    /// Width type: 0 = bits per element, 1 = bytes per element, 2 = raw bytes.
    fn wtype(&self) -> u8 {
        (self.flags >> 3) & 3
    }

    /// Packed integer: widths 1/2/4 unsigned, 8–64 signed little-endian.
    fn get(&self, i: usize) -> Result<i64, String> {
        if i >= self.size {
            return Err(format!("realm: index {i} past node size {}", self.size));
        }
        let w = self.width;
        Ok(match w {
            0 => 0,
            1 | 2 | 4 => i64::from((self.payload[i * w / 8] >> (i * w % 8)) & ((1u8 << w) - 1)),
            8 => i64::from(self.payload[i] as i8),
            16 => i64::from(i16::from_le_bytes(self.payload[i * 2..i * 2 + 2].try_into().unwrap())),
            32 => i64::from(i32::from_le_bytes(self.payload[i * 4..i * 4 + 4].try_into().unwrap())),
            _ => i64::from_le_bytes(self.payload[i * 8..i * 8 + 8].try_into().unwrap()),
        })
    }

    /// `ArrayUnsigned` element (cluster keys and offsets): 8/16/32 bits
    /// unsigned, 64 bits raw.
    fn get_unsigned(&self, i: usize) -> Result<i64, String> {
        let v = self.get(i)?;
        Ok(match self.width {
            8 => v & 0xFF,
            16 => v & 0xFFFF,
            32 => v & 0xFFFF_FFFF,
            _ => v,
        })
    }

    /// Fixed-width IEEE 754 leaves use byte widths (realm-core
    /// `array_basic_tpl.hpp`). Nullable leaves reserve one quiet NaN
    /// payload rather than a separate bitmap (`null.hpp`).
    fn real_bits(&self, index: usize, width: usize, null: u64) -> Result<Option<u64>, String> {
        if self.wtype() != 1 || self.width != width || index >= self.size {
            return Err("realm: invalid floating-point leaf".into());
        }
        let mut bits = [0; 8];
        let begin = index * width;
        bits[..width].copy_from_slice(&self.payload[begin..begin + width]);
        let bits = u64::from_le_bytes(bits);
        Ok((bits != null).then_some(bits))
    }

    /// A packed integer leaf with its null marker at element zero.
    fn nullable_int(&self, index: usize) -> Result<Option<i64>, String> {
        let value = self.get(index + 1)?;
        Ok((value != self.get(0)?).then_some(value))
    }
}

/// A tagged integer, or `None` for a ref.
fn tagged(value: i64) -> Option<i64> {
    (value & 1 == 1).then_some(((value as u64) >> 1) as i64)
}

impl Realm {
    pub fn open(path: &Path) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|e| format!("realm: read {}: {e}", path.display()))?;
        Self::parse(data)
    }

    fn parse(data: Vec<u8>) -> Result<Self, String> {
        if data.len() < 24 || &data[16..20] != b"T-DB" {
            return Err("realm: not a Realm file".into());
        }
        let format = data[20 + usize::from(data[23] & 1)];
        if format != FILE_FORMAT {
            return Err(format!("realm: file format {format}, expected {FILE_FORMAT}"));
        }
        let slot = usize::from(data[23] & 1) * 8;
        let mut top = u64::from_le_bytes(data[slot..slot + 8].try_into().unwrap());
        if top == u64::MAX {
            let footer = data.len().checked_sub(16).ok_or("realm: truncated footer")?;
            if u64::from_le_bytes(data[footer + 8..footer + 16].try_into().unwrap()) != FOOTER_COOKIE {
                return Err("realm: bad streaming footer".into());
            }
            top = u64::from_le_bytes(data[footer..footer + 8].try_into().unwrap());
        }
        let mut realm = Self { data, tables: Vec::new(), by_name: HashMap::new(), by_key: HashMap::new() };
        let tables = {
            let group = realm.node(top as usize)?;
            let names = realm.short_strings(realm.node_at(&group, 0)?)?;
            let refs = realm.node_at(&group, 1)?;
            names.into_iter().enumerate()
                .map(|(i, name)| realm.read_table(name, refs.get(i)? as usize))
                .collect::<Result<Vec<_>, String>>()?
        };
        for (i, (table, key)) in tables.into_iter().enumerate() {
            realm.by_name.insert(table.name.clone(), i);
            realm.by_key.insert(key, i);
            realm.tables.push(table);
        }
        Ok(realm)
    }

    fn node(&self, at: usize) -> Result<Node<'_>, String> {
        let header = self.data.get(at..at + 8).filter(|_| at != 0 && at % 8 == 0)
            .ok_or_else(|| format!("realm: bad ref {at:#x}"))?;
        let flags = header[4];
        let width = (1usize << (flags & 7)) >> 1;
        let size = (usize::from(header[5]) << 16) | (usize::from(header[6]) << 8) | usize::from(header[7]);
        let len = match (flags >> 3) & 3 {
            0 => (size * width).div_ceil(8),
            1 => size * width,
            _ => size,
        };
        let payload = self.data.get(at + 8..at + 8 + len).ok_or_else(|| format!("realm: node {at:#x} overruns the file"))?;
        Ok(Node { flags, width, size, payload })
    }

    /// The node referenced by element `i` of `parent`.
    fn node_at(&self, parent: &Node, i: usize) -> Result<Node<'_>, String> {
        self.node(parent.get(i)? as usize)
    }

    /// `ArrayStringShort`: fixed-width slots whose last byte counts padding.
    fn short_strings(&self, node: Node) -> Result<Vec<String>, String> {
        (0..node.size)
            .map(|i| Ok(short_string(&node, i)?.unwrap_or_default().to_string()))
            .collect()
    }

    fn read_table(&self, name: String, at: usize) -> Result<(TableData, i64), String> {
        let top = self.node(at)?;
        let key = tagged(top.get(3)?).ok_or("realm: table key is not tagged")?;
        let spec = self.node_at(&top, 0)?;
        let types = self.node_at(&spec, 0)?;
        let names = self.short_strings(self.node_at(&spec, 1)?)?;
        let attrs = self.node_at(&spec, 2)?;
        let keys = self.node_at(&spec, 5)?;
        // Named (public) columns come first; backlink columns follow unnamed.
        let columns = names.into_iter().enumerate()
            .map(|(i, name)| {
                let attrs = attrs.get(i)?;
                let kind = match types.get(i)? & 0xFFFF {
                    COL_LEGACY_LINK_LIST if attrs & ATTR_COLLECTION == ATTR_LIST => COL_LINK,
                    kind => kind,
                };
                Ok(Column { name, kind, attrs, leaf: (keys.get(i)? & 0xFFFF) as usize })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let link_targets = match top.get(7)? {
            0 => Vec::new(),
            r => { let n = self.node(r as usize)?; (0..n.size).map(|i| n.get(i)).collect::<Result<_, _>>()? }
        };
        let mut table = TableData { name, columns, link_targets, rows: Vec::new(), rows_by_key: HashMap::new() };
        if let r @ 1.. = top.get(2)? {
            self.walk_cluster(r as usize, 0, &mut table)?;
        }
        Ok((table, key))
    }

    /// Collects rows depth-first. Inner nodes: `[0]` offsets (ref, or 0 for
    /// `i << depth*8`), `[1]` tagged depth, `[2]` tagged size, `[3..]`
    /// children. Leaves: `[0]` key array ref, or a tagged row count when the
    /// keys are simply `0..n`; `[1..]` one leaf per column.
    fn walk_cluster(&self, at: usize, offset: i64, table: &mut TableData) -> Result<(), String> {
        let node = self.node(at)?;
        if node.is_inner() {
            let depth = tagged(node.get(1)?).ok_or("realm: cluster depth is not tagged")?;
            let offsets = match node.get(0)? { 0 => None, r => Some(self.node(r as usize)?) };
            for c in 0..node.size.saturating_sub(3) {
                let child_offset = match &offsets {
                    Some(o) => o.get_unsigned(c)?,
                    None => (c as i64) << (depth as u32 * NODE_SHIFT),
                };
                self.walk_cluster(node.get(3 + c)? as usize, offset + child_offset, table)?;
            }
            return Ok(());
        }
        let first = node.get(0)?;
        let (count, keys) = match tagged(first) {
            Some(n) => (n as usize, None),
            None => { let k = self.node(first as usize)?; (k.size, Some(k)) }
        };
        for i in 0..count {
            let key = match &keys { Some(k) => k.get_unsigned(i)?, None => i as i64 };
            table.rows_by_key.insert(offset + key, table.rows.len());
            table.rows.push((at, i));
        }
        Ok(())
    }

    /// The table of a lazer model class (`Beatmap` → `class_Beatmap`).
    pub fn table(&self, class: &str) -> Result<Table<'_>, String> {
        let index = *self.by_name.get(&format!("class_{class}"))
            .ok_or_else(|| format!("realm: no table {class}"))?;
        Ok(Table { realm: self, data: &self.tables[index] })
    }
}

fn short_string<'a>(node: &Node<'a>, i: usize) -> Result<Option<&'a str>, String> {
    if node.width == 0 {
        return Ok(None);
    }
    let slot = node.payload.get(i * node.width..(i + 1) * node.width).ok_or("realm: string index out of range")?;
    let padding = usize::from(slot[node.width - 1]);
    if padding >= node.width {
        return Ok(None);
    }
    std::str::from_utf8(&slot[..node.width - 1 - padding]).map(Some).map_err(|_| "realm: string is not UTF-8".into())
}

/// Element `index` of a string leaf in any of its three forms (see
/// [`Obj::string`]).
fn string_in<'a>(realm: &'a Realm, leaf: &Node<'a>, index: usize, name: &str) -> Result<Option<&'a str>, String> {
    let bytes = if !leaf.has_refs() {
        if leaf.wtype() != 1 {
            return Err(format!("realm: enumerated strings in {name} are not supported"));
        }
        return short_string(leaf, index);
    } else if !leaf.context() {
        if realm.node_at(leaf, 2)?.get(index)? != 0 {
            return Ok(None);
        }
        let ends = realm.node_at(leaf, 0)?;
        let begin = if index == 0 { 0 } else { ends.get(index - 1)? as usize };
        let end = ends.get(index)? as usize;
        realm.node_at(leaf, 1)?.payload.get(begin..end).ok_or("realm: string past its blob")?
    } else {
        match leaf.get(index)? {
            0 => return Ok(None),
            r => {
                let blob = realm.node(r as usize)?;
                if blob.context() {
                    return Err(format!("realm: multi-part string in {name} is not supported"));
                }
                blob.payload
            }
        }
    };
    let text = bytes.strip_suffix(&[0]).ok_or("realm: string is not zero-terminated")?;
    std::str::from_utf8(text).map(Some).map_err(|_| "realm: string is not UTF-8".into())
}

#[derive(Clone, Copy)]
pub struct Table<'a> {
    realm: &'a Realm,
    data: &'a TableData,
}

impl<'a> Table<'a> {
    pub fn len(&self) -> usize {
        self.data.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.rows.is_empty()
    }

    pub fn rows(&self) -> impl Iterator<Item = Obj<'a>> + 'a {
        let (realm, data) = (self.realm, self.data);
        (0..data.rows.len()).map(move |row| Obj { realm, table: data, row })
    }

    fn column(&self, name: &str, kind: i64) -> Result<&'a Column, String> {
        let column = self.data.columns.iter().find(|c| c.name == name)
            .ok_or_else(|| format!("realm: {} has no column {name}", self.data.name))?;
        if column.kind != kind {
            return Err(format!("realm: {}.{name} has type {}, not {kind}", self.data.name, column.kind));
        }
        Ok(column)
    }
}

/// One object (row) of a table.
#[derive(Clone, Copy)]
pub struct Obj<'a> {
    realm: &'a Realm,
    table: &'a TableData,
    row: usize,
}

impl<'a> Obj<'a> {
    fn table(&self) -> Table<'a> {
        Table { realm: self.realm, data: self.table }
    }

    /// The column's leaf node in this row's cluster, and the row's index in it.
    fn leaf(&self, column: &Column) -> Result<(Node<'a>, usize), String> {
        let (cluster, index) = self.table.rows[self.row];
        let cluster = self.realm.node(cluster)?;
        Ok((self.realm.node_at(&cluster, 1 + column.leaf)?, index))
    }

    fn scalar(&self, name: &str, kind: i64) -> Result<(&'a Column, Node<'a>, usize), String> {
        let column = self.table().column(name, kind)?;
        if column.attrs & ATTR_COLLECTION != 0 {
            return Err(format!("realm: {}.{name} is a collection", self.table.name));
        }
        let (leaf, index) = self.leaf(column)?;
        Ok((column, leaf, index))
    }

    /// An integer leaf: a packed integer array; the nullable form
    /// (`ArrayIntNull`) keeps its null marker at `[0]` and values from `[1]`.
    pub fn int(&self, name: &str) -> Result<Option<i64>, String> {
        let (column, leaf, index) = self.scalar(name, COL_INT)?;
        if column.attrs & ATTR_NULLABLE == 0 {
            return leaf.get(index).map(Some);
        }
        leaf.nullable_int(index)
    }

    pub fn float(&self, name: &str) -> Result<Option<f32>, String> {
        let (_, leaf, index) = self.scalar(name, COL_FLOAT)?;
        Ok(leaf.real_bits(index, 4, 0x7fc0_00aa)?.map(|bits| f32::from_bits(bits as u32)))
    }

    pub fn double(&self, name: &str) -> Result<Option<f64>, String> {
        let (_, leaf, index) = self.scalar(name, COL_DOUBLE)?;
        Ok(leaf.real_bits(index, 8, 0x7ff8_0000_0000_00aa)?.map(f64::from_bits))
    }

    /// UTC seconds since the Unix epoch and a signed nanosecond remainder.
    /// The seconds child has its own null marker even for non-nullable
    /// columns (realm-core `array_timestamp.hpp`).
    pub fn timestamp(&self, name: &str) -> Result<Option<(i64, i32)>, String> {
        let (_, leaf, index) = self.scalar(name, COL_TIMESTAMP)?;
        let Some(seconds) = self.realm.node_at(&leaf, 0)?.nullable_int(index)? else {
            return Ok(None);
        };
        let nanos = self.realm.node_at(&leaf, 1)?.get(index)?;
        if !(-999_999_999..=999_999_999).contains(&nanos) {
            return Err(format!("realm: invalid nanoseconds in {name}"));
        }
        Ok(Some((seconds, nanos as i32)))
    }

    pub fn bool(&self, name: &str) -> Result<bool, String> {
        let (column, leaf, index) = self.scalar(name, COL_BOOL)?;
        if column.attrs & ATTR_NULLABLE != 0 {
            return Err(format!("realm: nullable bool {name} is not supported"));
        }
        Ok(leaf.get(index)? != 0)
    }

    /// String leaves come in three forms: short (fixed slots), medium
    /// (`[0]` end offsets, `[1]` blob, `[2]` null flags) and long (one blob
    /// per string, ref 0 = null). Stored strings end in a zero byte.
    pub fn string(&self, name: &str) -> Result<Option<&'a str>, String> {
        let (_, leaf, index) = self.scalar(name, COL_STRING)?;
        string_in(self.realm, &leaf, index, name)
    }

    /// A UUID leaf (`ArrayFixedBytes<UUID, 16>`, raw-byte width): blocks of
    /// one null-flag byte followed by eight 16-byte values; a set flag bit
    /// is null. The bytes are in the order of the textual form.
    pub fn uuid(&self, name: &str) -> Result<Option<[u8; 16]>, String> {
        let (_, leaf, index) = self.scalar(name, COL_UUID)?;
        let base = index / 8 * (16 * 8 + 1);
        let flags = *leaf.payload.get(base).ok_or("realm: UUID index out of range")?;
        if flags & (1 << (index % 8)) != 0 {
            return Ok(None);
        }
        let at = base + 1 + index % 8 * 16;
        let bytes = leaf.payload.get(at..at + 16).ok_or("realm: UUID past its leaf")?;
        Ok(Some(bytes.try_into().unwrap()))
    }

    fn target(&self, column: &Column) -> Result<Table<'a>, String> {
        let key = *self.table.link_targets.get(column.leaf).ok_or("realm: link column without a target")?;
        let index = *self.realm.by_key.get(&key).ok_or("realm: link to an unknown table")?;
        Ok(Table { realm: self.realm, data: &self.realm.tables[index] })
    }

    fn resolve(target: Table<'a>, key: i64) -> Result<Obj<'a>, String> {
        let row = *target.data.rows_by_key.get(&key)
            .ok_or_else(|| format!("realm: dangling link into {}", target.data.name))?;
        Ok(Obj { realm: target.realm, table: target.data, row })
    }

    /// A link column: stored as key + 1, 0 = null. Embedded objects
    /// (such as lazer's `RealmUser`) live in linked tables too.
    pub fn link(&self, name: &str) -> Result<Option<Obj<'a>>, String> {
        let (column, leaf, index) = self.scalar(name, COL_LINK)?;
        match leaf.get(index)? {
            0 => Ok(None),
            stored => Self::resolve(self.target(column)?, stored - 1).map(Some),
        }
    }

    /// A link list: the column leaf holds one B+tree root per row (0 =
    /// empty). Inner nodes hold children at `[1..n-1]` (`[0]` offsets, last
    /// = tagged size); leaves hold raw keys. Negative keys are unresolved
    /// links and are skipped, as lazer never sees them.
    pub fn links(&self, name: &str) -> Result<Vec<Obj<'a>>, String> {
        let column = self.table().column(name, COL_LINK)?;
        if column.attrs & ATTR_COLLECTION != ATTR_LIST {
            return Err(format!("realm: {}.{name} is not a link list", self.table.name));
        }
        let (leaf, index) = self.leaf(column)?;
        let target = self.target(column)?;
        let mut keys = Vec::new();
        if let r @ 1.. = leaf.get(index)? {
            self.collect_keys(r as usize, &mut keys)?;
        }
        keys.into_iter().filter(|&k| k >= 0).map(|k| Self::resolve(target, k)).collect()
    }

    fn collect_keys(&self, at: usize, keys: &mut Vec<i64>) -> Result<(), String> {
        let node = self.realm.node(at)?;
        if node.is_inner() {
            for c in 1..node.size.saturating_sub(1) {
                self.collect_keys(node.get(c)? as usize, keys)?;
            }
        } else {
            for i in 0..node.size {
                keys.push(node.get(i)?);
            }
        }
        Ok(())
    }
}

impl<'a> Obj<'a> {
    /// A list of strings: the column leaf holds one B+tree root per row (0 =
    /// empty) whose leaves are string leaves. A medium leaf's own size counts
    /// its three children, so its element count is its offsets' size.
    pub fn strings(&self, name: &str) -> Result<Vec<Option<&'a str>>, String> {
        let column = self.table().column(name, COL_STRING)?;
        if column.attrs & ATTR_COLLECTION != ATTR_LIST {
            return Err(format!("realm: {}.{name} is not a string list", self.table.name));
        }
        let (leaf, index) = self.leaf(column)?;
        let mut strings = Vec::new();
        if let r @ 1.. = leaf.get(index)? {
            self.collect_strings(r as usize, name, &mut strings)?;
        }
        Ok(strings)
    }

    /// A string list that may be absent in an older schema.
    pub fn optional_strings(&self, name: &str) -> Result<Vec<Option<&'a str>>, String> {
        if self.table.columns.iter().any(|column| column.name == name) {
            self.strings(name)
        } else {
            Ok(Vec::new())
        }
    }

    fn collect_strings(&self, at: usize, name: &str, strings: &mut Vec<Option<&'a str>>) -> Result<(), String> {
        let node = self.realm.node(at)?;
        if node.is_inner() {
            for c in 1..node.size.saturating_sub(1) {
                self.collect_strings(node.get(c)? as usize, name, strings)?;
            }
            return Ok(());
        }
        let count = if node.has_refs() && !node.context() { self.realm.node_at(&node, 0)?.size } else { node.size };
        for i in 0..count {
            strings.push(string_in(self.realm, &node, i, name)?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Appends a node (8-byte header, payload, padding) and returns its ref.
    fn push_node(data: &mut Vec<u8>, flags: u8, size: usize, payload: &[u8]) -> u64 {
        while data.len() % 8 != 0 {
            data.push(0);
        }
        let at = data.len() as u64;
        data.extend_from_slice(b"AAAA");
        data.extend_from_slice(&[flags, (size >> 16) as u8, (size >> 8) as u8, size as u8]);
        data.extend_from_slice(payload);
        at
    }

    /// A medium string leaf (`[0]` end offsets, `[1]` blob, `[2]` null flags)
    /// holding the given strings, which are short enough for 8-bit offsets.
    fn medium_leaf(data: &mut Vec<u8>, strings: &[&str]) -> u64 {
        let mut blob = Vec::new();
        let mut ends = Vec::new();
        for s in strings {
            blob.extend_from_slice(s.as_bytes());
            blob.push(0);
            ends.push(blob.len() as u8);
        }
        let offsets = push_node(data, 0b100, ends.len(), &ends);
        let bytes = push_node(data, 0b1_0000, blob.len(), &blob);
        let nulls = push_node(data, 0b001, strings.len(), &vec![0; strings.len().div_ceil(8)]);
        let refs: Vec<u8> = [offsets, bytes, nulls].into_iter().flat_map(u64::to_le_bytes).collect();
        push_node(data, 0x47, 3, &refs)
    }

    #[test]
    fn string_lists_read_medium_leaves_and_inner_nodes() {
        let mut data = vec![0; 8];
        let first = medium_leaf(&mut data, &["a".repeat(32).as_str(), "b".repeat(32).as_str()]);
        let second = medium_leaf(&mut data, &["c".repeat(32).as_str()]);
        // Inner node: `[0]` offsets (none), the leaves, the tagged total size.
        let inner: Vec<u8> = [0, first, second, 3 << 1 | 1].into_iter().flat_map(u64::to_le_bytes).collect();
        let inner = push_node(&mut data, 0xC7, 4, &inner);
        let realm = Realm { data, tables: Vec::new(), by_name: HashMap::new(), by_key: HashMap::new() };
        let table = TableData {
            name: "t".into(), columns: Vec::new(), link_targets: Vec::new(), rows: Vec::new(), rows_by_key: HashMap::new(),
        };
        let obj = Obj { realm: &realm, table: &table, row: 0 };
        let mut strings = Vec::new();
        obj.collect_strings(first as usize, "list", &mut strings).unwrap();
        assert_eq!(strings, vec![Some("a".repeat(32).as_str()), Some("b".repeat(32).as_str())]);
        strings.clear();
        obj.collect_strings(inner as usize, "list", &mut strings).unwrap();
        let expected: Vec<_> = ["a", "b", "c"].map(|c| Some(c.repeat(32))).into();
        assert_eq!(strings.iter().map(|s| s.map(str::to_string)).collect::<Vec<_>>(), expected);
    }

    #[test]
    fn optional_string_list_defaults_only_when_the_column_is_absent() {
        let realm = Realm { data: Vec::new(), tables: Vec::new(), by_name: HashMap::new(), by_key: HashMap::new() };
        let table = TableData {
            name: "Metadata".into(),
            columns: vec![
                Column { name: "WrongType".into(), kind: COL_INT, attrs: ATTR_LIST, leaf: 0 },
                Column { name: "Scalar".into(), kind: COL_STRING, attrs: 0, leaf: 1 },
                Column { name: "Unreadable".into(), kind: COL_STRING, attrs: ATTR_LIST, leaf: 2 },
            ],
            link_targets: Vec::new(),
            rows: vec![(8, 0)],
            rows_by_key: HashMap::new(),
        };
        let obj = Obj { realm: &realm, table: &table, row: 0 };
        assert!(obj.optional_strings("Missing").unwrap().is_empty());
        assert!(obj.optional_strings("WrongType").is_err());
        assert!(obj.optional_strings("Scalar").is_err());
        assert!(obj.optional_strings("Unreadable").is_err());
    }

    #[test]
    fn nullable_real_leaves_only_treat_the_reserved_nan_as_null() {
        let floats = [(-0.5_f32).to_bits(), 0x7fc0_00aa, f32::NAN.to_bits()];
        let floats: Vec<_> = floats.into_iter().flat_map(u32::to_le_bytes).collect();
        let node = Node { flags: 0b0000_1011, width: 4, size: 3, payload: &floats };
        assert_eq!(node.real_bits(0, 4, 0x7fc0_00aa).unwrap(), Some(u64::from((-0.5_f32).to_bits())));
        assert_eq!(node.real_bits(1, 4, 0x7fc0_00aa).unwrap(), None);
        assert!(node.real_bits(2, 4, 0x7fc0_00aa).unwrap().is_some());

        let doubles = [1.5_f64.to_bits(), 0x7ff8_0000_0000_00aa];
        let doubles: Vec<_> = doubles.into_iter().flat_map(u64::to_le_bytes).collect();
        let node = Node { flags: 0b0000_1100, width: 8, size: 2, payload: &doubles };
        assert_eq!(node.real_bits(0, 8, 0x7ff8_0000_0000_00aa).unwrap(), Some(1.5_f64.to_bits()));
        assert_eq!(node.real_bits(1, 8, 0x7ff8_0000_0000_00aa).unwrap(), None);
    }

    fn push_ints(data: &mut Vec<u8>, flags: u8, values: &[i64]) -> i64 {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        push_node(data, flags | 0b111, values.len(), &bytes) as i64
    }

    /// An `ArrayStringShort` of 32-byte slots.
    fn push_names(data: &mut Vec<u8>, names: &[&str]) -> i64 {
        let mut bytes = Vec::new();
        for name in names {
            let mut slot = [0; 32];
            slot[..name.len()].copy_from_slice(name.as_bytes());
            slot[31] = 31 - name.len() as u8;
            bytes.extend_from_slice(&slot);
        }
        push_node(data, 0b1110, names.len(), &bytes) as i64
    }

    /// A table top holding `rows` rows. Columns, in leaf order: name, type
    /// array entry, attributes, link target table key, leaf ref.
    fn push_table(data: &mut Vec<u8>, key: i64, rows: i64, columns: &[(&str, i64, i64, i64, i64)]) -> i64 {
        let types = push_ints(data, 0, &columns.iter().map(|c| c.1).collect::<Vec<_>>());
        let names = push_names(data, &columns.iter().map(|c| c.0).collect::<Vec<_>>());
        let attrs = push_ints(data, 0, &columns.iter().map(|c| c.2).collect::<Vec<_>>());
        // The key's type bits never say 13: the upgrade rewrites them.
        let keys = columns.iter().enumerate()
            .map(|(leaf, c)| leaf as i64 | (if c.1 == 13 { COL_LINK } else { c.1 }) << 16 | c.2 << 22)
            .collect::<Vec<_>>();
        let keys = push_ints(data, 0, &keys);
        let spec = push_ints(data, 0x40, &[types, names, attrs, 0, 0, keys]);
        let leaves: Vec<_> = std::iter::once(rows << 1 | 1).chain(columns.iter().map(|c| c.4)).collect();
        let cluster = push_ints(data, 0x40, &leaves);
        let targets = push_ints(data, 0, &columns.iter().map(|c| c.3).collect::<Vec<_>>());
        push_ints(data, 0x40, &[spec, 0, cluster, key << 1 | 1, 0, 0, 0, targets])
    }

    /// A whole file: three `Score` rows whose `Files` column has the given
    /// type array entry and attributes, and the `File` table it links to.
    fn score_file(files_type: i64, files_attrs: i64) -> Vec<u8> {
        let mut data = vec![0; 24];
        // `Files`: one leaf, no list, an inner node over two leaves.
        let leaf = push_ints(&mut data, 0, &[2, 0, 1]);
        let (left, right) = (push_ints(&mut data, 0, &[1]), push_ints(&mut data, 0, &[2, 0]));
        let inner = push_ints(&mut data, 0xC0, &[0, left, right, 3 << 1 | 1]);
        let files = push_ints(&mut data, 0x40, &[leaf, 0, inner]);
        let first = push_ints(&mut data, 0, &[3, 0, 1]);
        let total = push_ints(&mut data, 0, &[-5, 0, 900]);
        let words = medium_leaf(&mut data, &["x", "y"]) as i64;
        let words = push_ints(&mut data, 0x40, &[words, 0, 0]);
        let ids = push_ints(&mut data, 0, &[100, 101, 102]);
        let score = push_table(&mut data, 7, 3, &[
            ("Total", COL_INT, 0, 0, total),
            ("Files", files_type, files_attrs, 9, files),
            ("First", COL_LINK, ATTR_NULLABLE, 9, first),
            ("Words", COL_STRING, ATTR_LIST, 0, words),
        ]);
        let file = push_table(&mut data, 9, 3, &[("ID", COL_INT, 0, 0, ids)]);
        let names = push_names(&mut data, &["class_Score", "class_File"]);
        let tables = push_ints(&mut data, 0x40, &[score, file]);
        let top = push_ints(&mut data, 0x40, &[names, tables]);
        data[..8].copy_from_slice(&top.to_le_bytes());
        data[16..22].copy_from_slice(b"T-DB\x18\x18");
        data
    }

    fn file_ids(realm: &Realm) -> Result<Vec<Vec<i64>>, String> {
        realm.table("Score")?.rows()
            .map(|row| row.links("Files")?.iter().map(|file| Ok(file.int("ID")?.unwrap())).collect())
            .collect()
    }

    #[test]
    fn link_lists_read_the_same_in_both_type_encodings() {
        for (files_type, files_attrs) in [(12, ATTR_LIST), (13, ATTR_LIST), (13, ATTR_LIST | ATTR_NULLABLE)] {
            let realm = Realm::parse(score_file(files_type, files_attrs)).unwrap();
            let lists = vec![vec![102, 100, 101], vec![], vec![101, 102, 100]];
            assert_eq!(file_ids(&realm), Ok(lists), "type {files_type}");
            let rows: Vec<_> = realm.table("Score").unwrap().rows().collect();
            assert_eq!(rows[0].link("Files").err().unwrap(), "realm: class_Score.Files is a collection");
            // The other columns, a plain link among them, read as ever.
            let first: Vec<_> = rows.iter().map(|r| r.link("First").unwrap().map(|f| f.int("ID").unwrap().unwrap())).collect();
            assert_eq!(first, [Some(102), None, Some(100)]);
            assert_eq!(rows[0].links("First").err().unwrap(), "realm: class_Score.First is not a link list");
            assert_eq!(rows.iter().map(|r| r.int("Total").unwrap()).collect::<Vec<_>>(), [Some(-5), Some(0), Some(900)]);
            assert_eq!(rows[0].strings("Words").unwrap(), [Some("x"), Some("y")]);
        }
    }

    #[test]
    fn only_a_list_may_carry_the_legacy_link_list_type() {
        const DICTIONARY: i64 = 64;
        const SET: i64 = 128;
        let errors = |files_type, files_attrs| {
            let realm = Realm::parse(score_file(files_type, files_attrs)).unwrap();
            let row = realm.table("Score").unwrap().rows().next().unwrap();
            (row.links("Files").err(), row.link("Files").err())
        };
        for attrs in [0, ATTR_NULLABLE, DICTIONARY, SET, ATTR_LIST | DICTIONARY, ATTR_LIST | SET] {
            let error = Some("realm: class_Score.Files has type 13, not 12".to_string());
            assert_eq!(errors(13, attrs), (error.clone(), error), "attributes {attrs}");
        }
        for attrs in [DICTIONARY, SET] {
            let not_a_list = Some("realm: class_Score.Files is not a link list".to_string());
            let collection = Some("realm: class_Score.Files is a collection".to_string());
            assert_eq!(errors(12, attrs), (not_a_list, collection), "attributes {attrs}");
        }
        for kind in [COL_INT, COL_BOOL, COL_STRING, COL_TIMESTAMP, COL_FLOAT, COL_DOUBLE, 14, COL_UUID] {
            let error = Some(format!("realm: class_Score.Files has type {kind}, not 12"));
            assert_eq!(errors(kind, ATTR_LIST), (error.clone(), error));
        }
    }

    /// Every link list lazer's lookups read.
    const LINK_LISTS: [(&str, &str); 4] = [("BeatmapSet", "Beatmaps"), ("BeatmapSet", "Files"), ("Score", "Files"), ("Skin", "Files")];

    /// Where a file image keeps a column's (one-byte) type array entry.
    fn type_entry(realm: &Realm, class: &str, column: &str) -> usize {
        let slot = usize::from(realm.data[23] & 1) * 8;
        let top = u64::from_le_bytes(realm.data[slot..slot + 8].try_into().unwrap());
        assert_ne!(top, u64::MAX, "streaming-form file");
        let tables = realm.node_at(&realm.node(top as usize).unwrap(), 1).unwrap();
        let table = realm.node_at(&tables, realm.by_name[&format!("class_{class}")]).unwrap();
        let spec = realm.node_at(&table, 0).unwrap();
        let names = realm.short_strings(realm.node_at(&spec, 1).unwrap()).unwrap();
        let index = names.iter().position(|name| name == column).unwrap();
        let types = realm.node_at(&spec, 0).unwrap();
        assert_eq!((types.wtype(), types.width), (0, 8));
        let key = realm.node_at(&spec, 5).unwrap().get(index).unwrap();
        assert_eq!((key >> 16 & 0x3F, key >> 22 & ATTR_COLLECTION), (COL_LINK, ATTR_LIST), "column key of {class}.{column}");
        spec.get(0).unwrap() as usize + 8 + index
    }

    /// One reading of the library: sample counts and the whole content as text.
    type Reading = Result<(Vec<(&'static str, usize)>, String), String>;

    /// What the app reads through link lists: the lists themselves, the
    /// recent replays, every beatmap's chart and files, the song-select
    /// library and the skins.
    fn readings(realm: &Realm, dir: &Path) -> Vec<(&'static str, Reading)> {
        use crate::{beatmap_resources::SetFiles, lazer::{carousel, library, skin::info}, recent};
        let lists = || {
            let mut counts = Vec::new();
            let mut content = Vec::new();
            for (class, column) in LINK_LISTS {
                let rows = realm.table(class)?.rows()
                    .map(|row| Ok(row.links(column)?.iter().map(|obj| obj.row).collect()))
                    .collect::<Result<Vec<Vec<usize>>, String>>()?;
                counts.push((class, rows.iter().map(Vec::len).sum()));
                content.push(rows);
            }
            Ok((counts, format!("{content:?}")))
        };
        let recent = || {
            let list = recent::lazer::scan(realm, dir)?;
            Ok((vec![("replays", list.len())], format!("{list:?}")))
        };
        let charts = || {
            let (mut on_disk, mut files, mut content) = (0, 0, Vec::new());
            for beatmap in realm.table("Beatmap")?.rows() {
                let Some(md5) = beatmap.string("MD5Hash")? else { continue };
                let Some(found) = library::find_beatmap(realm, dir, md5)? else { continue };
                on_disk += usize::from(found.chart.is_file());
                if let SetFiles::Stored(list) = &found.files {
                    files += list.len();
                }
                content.push((md5, found.chart, found.files));
            }
            Ok((vec![("charts", content.len()), ("on disk", on_disk), ("files", files)], format!("{content:?}")))
        };
        let select = || {
            let library = carousel::Library::read(realm)?;
            let files = library.sets.iter().map(|set| set.files.len()).sum();
            Ok((vec![("sets", library.sets.len()), ("beatmaps", library.beatmaps.len()), ("files", files)], format!("{library:?}")))
        };
        let skins = || {
            let (skins, current) = (info::usable(realm, dir)?, info::current(realm, dir)?);
            let user = skins.iter().filter(|skin| !skin.protected).count();
            let files = skins.iter().map(|skin| skin.files.len()).sum();
            Ok((vec![("skins", skins.len()), ("user skins", user), ("files", files)], format!("{skins:?} {current:?}")))
        };
        vec![("link lists", lists()), ("recent replays", recent()), ("beatmap files", charts()), ("song select", select()), ("skins", skins())]
    }

    /// The local lazer library reads the same whichever way its link lists
    /// are typed. The types are written into copies in memory, never into
    /// the file, so this models an upgraded library; it is not one. Prints
    /// counts only.
    #[test]
    #[ignore = "needs a local lazer library with mania replays and a user skin"]
    fn local_library_reads_the_same_with_legacy_link_list_types() {
        let dir = crate::lazer::install::data_dir().expect("no lazer data folder");
        // Not `Realm::open`: its error names the path.
        let stored = Realm::parse(std::fs::read(dir.join("client.realm")).unwrap()).unwrap();
        let entries = LINK_LISTS.map(|(class, column)| type_entry(&stored, class, column));
        eprintln!("stored types: {:?}", entries.map(|at| stored.data[at]));
        let expected = readings(&stored, &dir);
        for (name, reading) in &expected {
            let (counts, _) = reading.as_ref().unwrap();
            eprintln!("as stored, {name}: {counts:?}");
            assert!(counts.iter().all(|&(_, n)| n > 0), "{name}: no samples");
        }
        // Every case sets all four, so a library that already holds legacy
        // types is compared with the current ones too.
        let image = |legacy: &[usize]| {
            let mut data = stored.data.clone();
            for at in entries {
                data[at] = if legacy.contains(&at) { 13 } else { 12 };
            }
            data
        };
        let current = image(&[]);
        let mut failures = Vec::new();
        for (case, legacy) in [("none legacy", &[][..]), ("Score.Files legacy", &entries[2..3]), ("all legacy", &entries[..])] {
            let data = image(legacy);
            let changed = data.iter().zip(&current).filter(|(a, b)| a != b).count();
            assert_eq!(changed, legacy.len(), "{case}: bytes changed");
            let realm = Realm::parse(data).unwrap();
            for ((name, reading), (_, expected)) in readings(&realm, &dir).iter().zip(&expected) {
                let outcome = match reading {
                    Ok(_) if reading == expected => "same content and order".to_string(),
                    Ok((counts, _)) => format!("DIFFERS: {counts:?}"),
                    Err(error) => format!("FAILED: {error}"),
                };
                eprintln!("{case}, {name}: {outcome}");
                if reading != expected {
                    failures.push(format!("{case}, {name}: {outcome}"));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
