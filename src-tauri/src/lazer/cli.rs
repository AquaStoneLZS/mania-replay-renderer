//! ECMA-335 metadata of a .NET assembly, read-only: Partition II §25 (PE
//! file and CLI header), §24.2 (metadata root, streams, table stream) and
//! §22 (table schemas). Tables up to ManifestResource (0x28) are located.

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
};

pub(crate) const TYPE_REF: usize = 0x01;
pub(crate) const TYPE_DEF: usize = 0x02;
pub(crate) const INTERFACE_IMPL: usize = 0x09;
pub(crate) const TYPE_SPEC: usize = 0x1B;
pub(crate) const ASSEMBLY_REF: usize = 0x23;
pub(crate) const MANIFEST_RESOURCE: usize = 0x28;
const TABLES: usize = MANIFEST_RESOURCE + 1;

pub(crate) fn truncated() -> String {
    "assembly: truncated or malformed".into()
}

pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Result<u16, String> {
    let b = bytes.get(at..at + 2).ok_or_else(truncated)?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    let b = bytes.get(at..at + 4).ok_or_else(truncated)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// A heap or table index: 2 or 4 bytes wide.
pub(crate) fn index_at(bytes: &[u8], at: usize, width: usize) -> Result<u32, String> {
    if width == 2 { u16_at(bytes, at).map(u32::from) } else { u32_at(bytes, at) }
}

pub(crate) fn read_at(file: &mut File, offset: u64, len: usize) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0; len];
    file.seek(SeekFrom::Start(offset))
        .and_then(|_| file.read_exact(&mut bytes))
        .map_err(|e| format!("assembly: {e}"))?;
    Ok(bytes)
}

/// PE section: (virtual address, virtual size, raw data offset, raw size).
pub(crate) type Section = (u32, u32, u32, u32);

pub(crate) fn rva_to_offset(sections: &[Section], rva: u32) -> Result<u64, String> {
    sections
        .iter()
        .find(|&&(va, vsize, _, raw_size)| rva >= va && rva - va < vsize.max(raw_size))
        .map(|&(va, _, raw, _)| u64::from(rva - va) + u64::from(raw))
        .ok_or_else(|| format!("assembly: RVA {rva:#x} outside every section"))
}

pub(crate) struct Metadata {
    pub sections: Vec<Section>,
    /// RVA of the embedded resources (CLI header).
    pub resources_rva: u32,
    pub widths: Widths,
    data: Vec<u8>,
    strings: (usize, usize),
    blobs: (usize, usize),
    /// Offset of each table's first row in `data`, and its row size.
    tables: [(usize, usize); TABLES],
}

impl Metadata {
    pub fn read(file: &mut File) -> Result<Self, String> {
        let file_len = file.metadata().map_err(|e| format!("assembly: {e}"))?.len();
        let head = read_at(file, 0, file_len.min(4096) as usize)?;

        // §25.2: DOS stub → PE signature → COFF header → optional header.
        let pe = u32_at(&head, 0x3C)? as usize;
        if head.get(pe..pe + 4) != Some(b"PE\0\0") {
            return Err("assembly: not a PE file".into());
        }
        let coff = pe + 4;
        let section_count = usize::from(u16_at(&head, coff + 2)?);
        let optional_size = usize::from(u16_at(&head, coff + 16)?);
        let optional = coff + 20;
        // Data directories start at 96 (PE32) or 112 (PE32+); the CLI header is #14.
        let directories = match u16_at(&head, optional)? {
            0x10b => optional + 96,
            0x20b => optional + 112,
            magic => return Err(format!("assembly: unknown optional header {magic:#x}")),
        };
        let cli_rva = u32_at(&head, directories + 14 * 8)?;
        if cli_rva == 0 {
            return Err("assembly: no CLI header (not a .NET assembly)".into());
        }
        let sections = (0..section_count)
            .map(|i| {
                let s = optional + optional_size + i * 40;
                Ok((u32_at(&head, s + 12)?, u32_at(&head, s + 8)?, u32_at(&head, s + 20)?, u32_at(&head, s + 16)?))
            })
            .collect::<Result<Vec<Section>, String>>()?;

        // §25.3.3: CLI header — metadata at +8, resources at +24 (RVA, size).
        let cli = read_at(file, rva_to_offset(&sections, cli_rva)?, 32)?;
        let metadata_rva = u32_at(&cli, 8)?;
        let metadata_size = u32_at(&cli, 12)? as usize;
        let resources_rva = u32_at(&cli, 24)?;
        let data = read_at(file, rva_to_offset(&sections, metadata_rva)?, metadata_size)?;

        // §24.2.1–2: metadata root and stream headers.
        if u32_at(&data, 0)? != 0x424A_5342 {
            return Err("assembly: bad metadata signature".into());
        }
        let version_len = u32_at(&data, 12)? as usize;
        let stream_count = u16_at(&data, 16 + version_len + 2)?;
        let mut at = 16 + version_len + 4;
        let mut streams = HashMap::new();
        for _ in 0..stream_count {
            let (offset, size) = (u32_at(&data, at)? as usize, u32_at(&data, at + 4)? as usize);
            let name_start = at + 8;
            let name_len = data.get(name_start..).and_then(|rest| rest.iter().position(|&b| b == 0)).ok_or_else(truncated)?;
            let name = String::from_utf8_lossy(&data[name_start..name_start + name_len]).into_owned();
            streams.insert(name, (offset, size));
            at = (name_start + name_len + 4) & !3;
        }
        let &(tables_at, _) = streams.get("#~").or_else(|| streams.get("#-")).ok_or("assembly: no table stream")?;
        let strings = *streams.get("#Strings").ok_or("assembly: no #Strings heap")?;
        let blobs = streams.get("#Blob").copied().unwrap_or((0, 0));

        // §24.2.6: table stream header — heap widths, present tables, row counts.
        let heap_sizes = *data.get(tables_at + 6).ok_or_else(truncated)?;
        let valid = u64::from(u32_at(&data, tables_at + 8)?) | (u64::from(u32_at(&data, tables_at + 12)?) << 32);
        let mut rows = [0u32; 64];
        let mut at = tables_at + 24;
        for (table, count) in rows.iter_mut().enumerate() {
            if valid >> table & 1 == 1 {
                *count = u32_at(&data, at)?;
                at += 4;
            }
        }
        if heap_sizes & 0x40 != 0 {
            at += 4; // extra data word of uncompressed (#-) table streams
        }
        let widths = Widths::new(&rows, heap_sizes);
        let sizes = widths.row_sizes();
        let mut tables = [(0, 0); TABLES];
        for (t, slot) in tables.iter_mut().enumerate() {
            *slot = (at, sizes[t]);
            at += rows[t] as usize * sizes[t];
        }
        Ok(Self { sections, resources_rva, widths, data, strings, blobs, tables })
    }

    pub fn rows(&self, table: usize) -> u32 {
        self.widths.rows[table]
    }

    /// Row `i` (0-based) of `table`.
    pub fn row(&self, table: usize, i: u32) -> Result<&[u8], String> {
        let (start, size) = self.tables[table];
        let at = start + i as usize * size;
        self.data.get(at..at + size).ok_or_else(truncated)
    }

    /// A zero-terminated `#Strings` entry.
    pub fn string(&self, index: u32) -> Result<&str, String> {
        let (start, size) = self.strings;
        let heap = self.data.get(start..start + size).ok_or_else(truncated)?;
        let bytes = heap.get(index as usize..).and_then(|rest| rest.split(|&b| b == 0).next()).ok_or_else(truncated)?;
        std::str::from_utf8(bytes).map_err(|_| "assembly: non-UTF-8 string".into())
    }

    /// A `#Blob` entry (§24.2.4: compressed length, then the bytes).
    pub fn blob(&self, index: u32) -> Result<&[u8], String> {
        let (start, size) = self.blobs;
        let heap = self.data.get(start..start + size).ok_or_else(truncated)?;
        let rest = heap.get(index as usize..).ok_or_else(truncated)?;
        let (len, used) = compressed(rest)?;
        rest.get(used..used + len as usize).ok_or_else(truncated)
    }
}

/// A compressed unsigned integer (§23.2) and the bytes it used.
pub(crate) fn compressed(bytes: &[u8]) -> Result<(u32, usize), String> {
    let b = |i: usize| bytes.get(i).copied().map(u32::from).ok_or_else(truncated);
    let first = b(0)?;
    Ok(match first {
        f if f & 0x80 == 0 => (f, 1),
        f if f & 0xC0 == 0x80 => (((f & 0x3F) << 8) | b(1)?, 2),
        f if f & 0xE0 == 0xC0 => (((f & 0x1F) << 24) | (b(1)? << 16) | (b(2)? << 8) | b(3)?, 4),
        _ => return Err("assembly: bad compressed integer".into()),
    })
}


/// Index widths of one table stream (§24.2.6).
pub(crate) struct Widths {
    rows: [u32; 64],
    pub string: usize,
    pub guid: usize,
    pub blob: usize,
    pub implementation: usize,
}

impl Widths {
    fn new(rows: &[u32; 64], heap_sizes: u8) -> Self {
        let mut widths = Self {
            rows: *rows,
            string: if heap_sizes & 1 != 0 { 4 } else { 2 },
            guid: if heap_sizes & 2 != 0 { 4 } else { 2 },
            blob: if heap_sizes & 4 != 0 { 4 } else { 2 },
            implementation: 0,
        };
        widths.implementation = widths.coded(2, &[0x26, 0x23, 0x27]);
        widths
    }

    /// A simple index into `table`.
    pub fn index(&self, table: usize) -> usize {
        if self.rows[table] < 1 << 16 { 2 } else { 4 }
    }

    /// A coded index over `tables` with `tag_bits` of tag (§24.2.6).
    pub fn coded(&self, tag_bits: u32, tables: &[usize]) -> usize {
        let max = tables.iter().map(|&t| self.rows[t]).max().unwrap_or(0);
        if max < 1 << (16 - tag_bits) { 2 } else { 4 }
    }

    /// Row sizes of tables 0x00..=0x28 (§22.2–22.27, in table-number order).
    fn row_sizes(&self) -> [usize; TABLES] {
        let (s, g, b) = (self.string, self.guid, self.blob);
        let idx = |t| self.index(t);
        let type_def_or_ref = self.coded(2, &[0x02, 0x01, 0x1B]);
        let resolution_scope = self.coded(2, &[0x00, 0x1A, 0x23, 0x01]);
        let member_ref_parent = self.coded(3, &[0x02, 0x01, 0x1A, 0x06, 0x1B]);
        let has_constant = self.coded(2, &[0x04, 0x08, 0x17]);
        let has_custom_attribute = self.coded(5, &[
            0x06, 0x04, 0x01, 0x02, 0x08, 0x09, 0x0A, 0x00, 0x0E, 0x17, 0x14,
            0x11, 0x1A, 0x1B, 0x20, 0x23, 0x26, 0x27, 0x28, 0x2A, 0x2C, 0x2B,
        ]);
        let custom_attribute_type = self.coded(3, &[0x06, 0x0A]);
        let has_field_marshal = self.coded(1, &[0x04, 0x08]);
        let has_decl_security = self.coded(2, &[0x02, 0x06, 0x20]);
        let has_semantics = self.coded(1, &[0x14, 0x17]);
        let method_def_or_ref = self.coded(1, &[0x06, 0x0A]);
        let member_forwarded = self.coded(1, &[0x04, 0x06]);
        [
            2 + s + 3 * g,                                   // 0x00 Module
            resolution_scope + 2 * s,                        // 0x01 TypeRef
            4 + 2 * s + type_def_or_ref + idx(0x04) + idx(0x06), // 0x02 TypeDef
            idx(0x04),                                       // 0x03 FieldPtr
            2 + s + b,                                       // 0x04 Field
            idx(0x06),                                       // 0x05 MethodPtr
            8 + s + b + idx(0x08),                           // 0x06 MethodDef
            idx(0x08),                                       // 0x07 ParamPtr
            4 + s,                                           // 0x08 Param
            idx(0x02) + type_def_or_ref,                     // 0x09 InterfaceImpl
            member_ref_parent + s + b,                       // 0x0A MemberRef
            2 + has_constant + b,                            // 0x0B Constant
            has_custom_attribute + custom_attribute_type + b, // 0x0C CustomAttribute
            has_field_marshal + b,                           // 0x0D FieldMarshal
            2 + has_decl_security + b,                       // 0x0E DeclSecurity
            6 + idx(0x02),                                   // 0x0F ClassLayout
            4 + idx(0x04),                                   // 0x10 FieldLayout
            b,                                               // 0x11 StandAloneSig
            idx(0x02) + idx(0x14),                           // 0x12 EventMap
            idx(0x14),                                       // 0x13 EventPtr
            2 + s + type_def_or_ref,                         // 0x14 Event
            idx(0x02) + idx(0x17),                           // 0x15 PropertyMap
            idx(0x17),                                       // 0x16 PropertyPtr
            2 + s + b,                                       // 0x17 Property
            2 + idx(0x06) + has_semantics,                   // 0x18 MethodSemantics
            idx(0x02) + 2 * method_def_or_ref,               // 0x19 MethodImpl
            s,                                               // 0x1A ModuleRef
            b,                                               // 0x1B TypeSpec
            2 + member_forwarded + s + idx(0x1A),            // 0x1C ImplMap
            4 + idx(0x04),                                   // 0x1D FieldRVA
            8,                                               // 0x1E EncLog
            4,                                               // 0x1F EncMap
            16 + b + 2 * s,                                  // 0x20 Assembly
            4,                                               // 0x21 AssemblyProcessor
            12,                                              // 0x22 AssemblyOS
            12 + 2 * b + 2 * s,                              // 0x23 AssemblyRef
            4 + idx(0x23),                                   // 0x24 AssemblyRefProcessor
            12 + idx(0x23),                                  // 0x25 AssemblyRefOS
            4 + s + b,                                       // 0x26 File
            8 + 2 * s + self.implementation,                 // 0x27 ExportedType
            8 + s + self.implementation,                     // 0x28 ManifestResource
        ]
    }
}

