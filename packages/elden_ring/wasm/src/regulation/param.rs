//! PARAM tables at row level: ids, optional names and raw row bytes; no
//! paramdef is needed (SoulsFormatsNEXT `PARAM.cs`, `Row.cs`).
//!
//! Header (endianness from byte 0x2C: 0x00 little, 0xFF big):
//! - 0x00 u32 strings offset
//! - 0x04 u16 row data start, or 0 when format flags 1 has `LongDataOffset`
//!   (0x04) or both `Flag01` (0x01) and `IntDataOffset` (0x02)
//! - 0x06 u16 unknown; 0x08 u16 data version; 0x0A u16 row count
//! - 0x0C with `OffsetParamType` (0x80): u32 0, u64 param type offset,
//!   20 zero bytes; else the param type inline in 32 bytes
//! - 0x2C big-endian byte, 0x2D format flags 1, 0x2E format flags 2
//!   (bit 0: UTF-16 row names, else Shift-JIS), 0x2F paramdef format version
//! - 0x30 with `Flag01`+`IntDataOffset`: u32 data start + 12 zero bytes;
//!   with `LongDataOffset`: u64 data start + u64 0; else the rows start here
//!
//! Row entry: `LongDataOffset`: i32 id, u32 0, u64 data offset, u64 name
//! offset (24 bytes); else i32 id, u32 data offset, u32 name offset (12), the
//! name offset absent in name-less 32-bit tables. Name offset 0 means no name.

use super::Error;
use super::bytes::{Reader, Writer, to_u16, to_u32};

const WHAT: &str = "PARAM";

const F1_FLAG01: u8 = 0x01;
const F1_INT_DATA_OFFSET: u8 = 0x02;
const F1_LONG_DATA_OFFSET: u8 = 0x04;
const F1_OFFSET_PARAM_TYPE: u8 = 0x80;
const F2_UNICODE_ROW_NAMES: u8 = 0x01;

/// One row: its id, its name if it has one, and its bytes as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: i32,
    /// `None` when the row has no name offset; `Some("")` when it points at
    /// an empty string (every row of Elden Ring's shipped regulation is one of
    /// these two).
    pub name: Option<String>,
    /// The row's fields, uninterpreted. Every row of a param has the same size.
    pub data: Vec<u8>,
}

/// A parsed PARAM file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    /// The paramdef type name, e.g. `EQUIP_PARAM_WEAPON_ST`.
    pub param_type: String,
    pub big_endian: bool,
    /// Header byte 0x2D (0x85 in every Elden Ring param).
    pub format_flags1: u8,
    /// Header byte 0x2E (0x07 in every Elden Ring param).
    pub format_flags2: u8,
    /// Header byte 0x2F.
    pub paramdef_format_version: u8,
    /// Header word 0x06, meaning unknown.
    pub unk06: u16,
    /// Header word 0x08: the version of the row layout.
    pub data_version: u16,
    pub rows: Vec<Row>,
    pub(crate) layout: Layout,
}

/// Details of the stored bytes that carry no meaning but are reproduced so a
/// decoded param is re-encoded byte for byte.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Layout {
    /// The header's strings offset was the strings start rounded up to 16.
    strings_offset_aligned: bool,
    /// The bytes after the last string.
    trailer: Vec<u8>,
    /// The inline 32-byte param type field as stored.
    inline_type: Option<[u8; 32]>,
    /// A 32-bit table whose row entries have no name offset.
    unnamed_rows: bool,
}

impl Param {
    /// An empty param in Elden Ring's form: little-endian, format flags
    /// 0x85/0x07 (64-bit offsets, param type by offset, UTF-16 names).
    pub fn new(param_type: impl Into<String>, data_version: u16) -> Self {
        Self {
            param_type: param_type.into(),
            big_endian: false,
            format_flags1: 0x85,
            format_flags2: 0x07,
            paramdef_format_version: 0,
            unk06: 0,
            data_version,
            rows: Vec::new(),
            layout: Layout::default(),
        }
    }

    /// The size every row has, or `None` for a param without rows.
    pub fn row_size(&self) -> Option<usize> {
        self.rows.first().map(|r| r.data.len())
    }

    fn long(&self) -> bool {
        self.format_flags1 & F1_LONG_DATA_OFFSET != 0
    }

    fn int_data(&self) -> bool {
        self.format_flags1 & F1_FLAG01 != 0 && self.format_flags1 & F1_INT_DATA_OFFSET != 0
    }

    fn unicode_names(&self) -> bool {
        self.format_flags2 & F2_UNICODE_ROW_NAMES != 0
    }

    fn row_header_size(&self) -> usize {
        match (self.long(), self.layout.unnamed_rows) {
            (true, false) => 24,
            (true, true) => 16,
            (false, false) => 12,
            (false, true) => 8,
        }
    }

    pub(crate) fn read(data: &[u8]) -> Result<Self, Error> {
        let big_endian = match Reader::new(data, false, WHAT).u8(0x2C)? {
            0 => false,
            0xFF => true,
            v => return Err(Error::format(WHAT, format!("endianness byte 0x{v:X}"))),
        };
        let r = Reader::new(data, big_endian, WHAT);
        let mut p = Param {
            param_type: String::new(),
            big_endian,
            format_flags1: r.u8(0x2D)?,
            format_flags2: r.u8(0x2E)?,
            paramdef_format_version: r.u8(0x2F)?,
            unk06: r.u16(0x06)?,
            data_version: r.u16(0x08)?,
            rows: Vec::new(),
            layout: Layout::default(),
        };
        let strings_offset = r.u32(0x00)? as usize;
        let row_count = r.u16(0x0A)? as usize;
        let mut data_start = None;
        if p.int_data() || p.long() {
            r.expect(0x04, &[0, 0])?;
        } else {
            data_start = Some(r.u16(0x04)? as usize);
        }

        let mut type_end = 0;
        let type_offset = if p.format_flags1 & F1_OFFSET_PARAM_TYPE != 0 {
            r.expect(0x0C, &[0; 4])?;
            let offset = r.usize64(0x10)?;
            r.expect(0x18, &[0; 0x14])?;
            let raw = r.cstr(offset)?;
            p.param_type = ascii(raw, "param type")?;
            type_end = offset + raw.len() + 1;
            Some(offset)
        } else {
            let mut raw = [0; 32];
            raw.copy_from_slice(r.bytes(0x0C, 32)?);
            let len = raw.iter().position(|&b| b == 0).unwrap_or(32);
            p.param_type = ascii(&raw[..len], "param type")?;
            p.layout.inline_type = Some(raw);
            None
        };

        let mut rows_start = 0x30;
        if p.int_data() {
            data_start = Some(r.u32(0x30)? as usize);
            r.expect(0x34, &[0; 12])?;
            rows_start = 0x40;
        } else if p.long() {
            data_start = Some(r.usize64(0x30)?);
            r.expect(0x38, &[0; 8])?;
            rows_start = 0x40;
        }

        if row_count > 0 {
            if data_start.is_some_and(|d| d <= rows_start) {
                // DS2's header-less rows; never used by Elden Ring.
                return Err(Error::Unsupported("PARAM without row headers".into()));
            }
            let first_data = if p.long() {
                r.usize64(rows_start + 8)?
            } else {
                r.u32(rows_start + 4)? as usize
            };
            let named = if p.long() { 24 } else { 12 };
            if first_data.saturating_sub(rows_start) < row_count * named {
                p.layout.unnamed_rows = true;
            }
        }
        let header_size = p.row_header_size();
        let mut headers_end = rows_start + row_count * header_size;
        if p.format_flags1 == F1_FLAG01 {
            headers_end += 0x20;
        }

        let mut offsets = Vec::with_capacity(row_count);
        let mut names_end = 0;
        let mut first_name = usize::MAX;
        for i in 0..row_count {
            let at = rows_start + i * header_size;
            let id = r.i32(at)?;
            let (data_offset, name_offset) = if p.long() {
                let name = if p.layout.unnamed_rows {
                    0
                } else {
                    r.usize64(at + 16)?
                };
                (r.usize64(at + 8)?, name)
            } else {
                let name = if p.layout.unnamed_rows {
                    0
                } else {
                    r.u32(at + 8)? as usize
                };
                (r.u32(at + 4)? as usize, name)
            };
            if data_offset == 0 {
                return Err(Error::Unsupported(format!("row {id} has no data")));
            }
            let name = if name_offset == 0 {
                None
            } else {
                first_name = first_name.min(name_offset);
                Some(if p.unicode_names() {
                    let units = r.utf16(name_offset)?;
                    names_end = names_end.max(name_offset + 2 * units.len() + 2);
                    String::from_utf16(&units).map_err(|_| {
                        Error::format(WHAT, format!("row {id}: name is not valid UTF-16"))
                    })?
                } else {
                    let raw = r.cstr(name_offset)?;
                    names_end = names_end.max(name_offset + raw.len() + 1);
                    ascii(raw, "Shift-JIS row name")?
                })
            };
            offsets.push(data_offset);
            p.rows.push(Row {
                id,
                name,
                data: Vec::new(),
            });
        }

        // Rows are fixed-size and stored back to back: the size is the
        // smallest gap between distinct data offsets, or for a single
        // distinct offset the distance to the strings.
        let mut sorted = offsets.clone();
        sorted.sort_unstable();
        sorted.dedup();
        let row_size = match sorted.as_slice() {
            [] => 0,
            [only] => {
                let strings_start = type_offset
                    .or((first_name != usize::MAX).then_some(first_name))
                    .unwrap_or(strings_offset);
                strings_start.checked_sub(*only).ok_or_else(|| {
                    Error::format(WHAT, "row data starts after the strings".into())
                })?
            }
            many => many
                .windows(2)
                .map(|w| w[1] - w[0])
                .min()
                .expect("two or more"),
        };
        let mut data_end = headers_end;
        for (row, &offset) in p.rows.iter_mut().zip(&offsets) {
            row.data = r.bytes(offset, row_size)?.to_vec();
            data_end = data_end.max(offset + row_size);
        }

        let strings_start = type_offset.unwrap_or(data_end);
        p.layout.strings_offset_aligned =
            strings_offset != strings_start && strings_offset == strings_start.next_multiple_of(16);
        let end = data_end.max(type_end).max(names_end).min(data.len());
        p.layout.trailer = data[end..].to_vec();
        Ok(p)
    }

    pub(crate) fn write(&self) -> Result<Vec<u8>, Error> {
        let row_count = to_u16(self.rows.len(), WHAT, "row count")?;
        let row_size = self.row_size().unwrap_or(0);
        if let Some(row) = self.rows.iter().find(|r| r.data.len() != row_size) {
            return Err(Error::RowSize {
                param: self.param_type.clone(),
                id: row.id,
                expected: row_size,
                found: row.data.len(),
            });
        }
        if self.layout.unnamed_rows && self.rows.iter().any(|r| r.name.is_some()) {
            return Err(Error::Unsupported(format!(
                "{}: row names in a param stored without name slots",
                self.param_type
            )));
        }
        let long = self.long();
        let mut w = Writer::new(self.big_endian);
        w.u32(0); // strings offset
        w.u16(0); // data start when 16-bit
        w.u16(self.unk06);
        w.u16(self.data_version);
        w.u16(row_count);
        let mut type_offset_at = None;
        if self.format_flags1 & F1_OFFSET_PARAM_TYPE != 0 {
            w.u32(0);
            type_offset_at = Some(w.pos());
            w.u64(0);
            w.zeros(0x14);
        } else {
            match self.layout.inline_type {
                Some(raw) if raw.split(|&b| b == 0).next() == Some(self.param_type.as_bytes()) => {
                    w.bytes(&raw)
                }
                _ => {
                    let text = self.param_type.as_bytes();
                    if !text.is_ascii() || text.len() > 31 {
                        return Err(Error::Unsupported(format!(
                            "inline param type {:?}",
                            self.param_type
                        )));
                    }
                    let padding = if self.format_flags1 & F1_FLAG01 != 0 {
                        0x20
                    } else {
                        0
                    };
                    let mut raw = [padding; 32];
                    raw[..text.len()].copy_from_slice(text);
                    raw[text.len()] = 0;
                    w.bytes(&raw);
                }
            }
        }
        w.u8(if self.big_endian { 0xFF } else { 0 });
        w.u8(self.format_flags1);
        w.u8(self.format_flags2);
        w.u8(self.paramdef_format_version);
        let data_start_at = w.pos();
        if self.int_data() || long {
            w.zeros(16); // data start + padding, filled below
        }

        let mut slots = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            w.i32(row.id);
            if long {
                w.u32(0);
                slots.push((w.pos(), w.pos() + 8));
                w.u64(0);
                if !self.layout.unnamed_rows {
                    w.u64(0);
                }
            } else {
                slots.push((w.pos(), w.pos() + 4));
                w.u32(0);
                if !self.layout.unnamed_rows {
                    w.u32(0);
                }
            }
        }
        if self.format_flags1 == F1_FLAG01 {
            w.zeros(0x20);
        }
        let data_start = w.pos();
        if self.int_data() {
            w.fill_u32(data_start_at, to_u32(data_start, WHAT, "data start")?);
        } else if long {
            w.fill_u64(data_start_at, data_start as u64);
        } else {
            w.fill_u16(4, to_u16(data_start, WHAT, "data start")?);
        }

        let fill = |w: &mut Writer, at: usize, v: usize| -> Result<(), Error> {
            if long {
                w.fill_u64(at, v as u64);
            } else {
                w.fill_u32(at, to_u32(v, WHAT, "offset")?);
            }
            Ok(())
        };
        for (row, &(data_at, _)) in self.rows.iter().zip(&slots) {
            let at = w.pos();
            fill(&mut w, data_at, at)?;
            w.bytes(&row.data);
        }

        let strings_start = w.pos();
        if let Some(at) = type_offset_at {
            w.fill_u64(at, strings_start as u64);
            if !self.param_type.is_ascii() {
                return Err(Error::Unsupported(format!(
                    "param type {:?}",
                    self.param_type
                )));
            }
            w.bytes(self.param_type.as_bytes());
            w.u8(0);
        }
        if !self.layout.unnamed_rows {
            let mut empty_at = None;
            for (row, &(_, name_at)) in self.rows.iter().zip(&slots) {
                let Some(name) = &row.name else { continue };
                let at = match empty_at {
                    Some(at) if name.is_empty() => at,
                    _ => {
                        let at = w.pos();
                        self.write_name(&mut w, name)?;
                        if name.is_empty() {
                            empty_at = Some(at);
                        }
                        at
                    }
                };
                fill(&mut w, name_at, at)?;
            }
        }
        let strings_offset = if self.layout.strings_offset_aligned {
            strings_start.next_multiple_of(16)
        } else {
            strings_start
        };
        w.fill_u32(0, to_u32(strings_offset, WHAT, "strings offset")?);
        w.bytes(&self.layout.trailer);
        Ok(w.buf)
    }

    fn write_name(&self, w: &mut Writer, name: &str) -> Result<(), Error> {
        if self.unicode_names() {
            w.utf16z(name.encode_utf16());
        } else if name.is_ascii() {
            w.bytes(name.as_bytes());
            w.u8(0);
        } else {
            return Err(Error::Unsupported("non-ASCII Shift-JIS row name".into()));
        }
        Ok(())
    }
}

fn ascii(bytes: &[u8], what: &str) -> Result<String, Error> {
    if bytes.is_ascii() {
        Ok(String::from_utf8(bytes.to_vec()).expect("ASCII is UTF-8"))
    } else {
        Err(Error::Unsupported(format!("non-ASCII {what}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(size: usize) -> Vec<Row> {
        vec![
            Row {
                id: 10,
                name: Some(String::new()),
                data: vec![1; size],
            },
            Row {
                id: 20,
                name: None,
                data: vec![2; size],
            },
            Row {
                id: 20,
                name: Some("Dagger ダガー".into()),
                data: vec![3; size],
            },
            Row {
                id: 30,
                name: Some(String::new()),
                data: vec![4; size],
            },
        ]
    }

    #[test]
    fn elden_ring_form_round_trips_byte_for_byte() {
        let mut p = Param::new("EQUIP_PARAM_WEAPON_ST", 5);
        p.rows = rows(12);
        let bytes = p.write().unwrap();
        // Header facts of the 0x85 form.
        assert_eq!(&bytes[0x2C..0x30], &[0, 0x85, 0x07, 0]);
        assert_eq!(
            u64::from_le_bytes(bytes[0x30..0x38].try_into().unwrap()),
            0x40 + 4 * 24
        );
        let back = Param::read(&bytes).unwrap();
        assert_eq!(back, p);
        assert_eq!(back.write().unwrap(), bytes);
    }

    #[test]
    fn empty_names_share_one_string_and_other_names_do_not() {
        let mut p = Param::new("T", 1);
        p.rows = rows(4);
        let bytes = p.write().unwrap();
        let name_offset =
            |i: usize| u64::from_le_bytes(bytes[0x40 + i * 24 + 16..][..8].try_into().unwrap());
        assert_eq!(name_offset(0), name_offset(3));
        assert_eq!(name_offset(1), 0);
        assert_ne!(name_offset(2), 0);
    }

    #[test]
    fn single_row_size_comes_from_the_strings_start() {
        let mut p = Param::new("ONE_ST", 1);
        p.rows = vec![Row {
            id: 0,
            name: None,
            data: (0..=200).collect(),
        }];
        let back = Param::read(&p.write().unwrap()).unwrap();
        assert_eq!(back.rows, p.rows);
    }

    #[test]
    fn stored_details_survive_a_round_trip() {
        let mut p = Param::new("PAD_ST", 1);
        p.rows = rows(8);
        let mut bytes = p.write().unwrap();
        // Strings offset rounded up to 16 and 8 trailing zero bytes, as many
        // shipped params have.
        let strings = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        bytes[..4].copy_from_slice(&strings.next_multiple_of(16).to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        let back = Param::read(&bytes).unwrap();
        assert_eq!(back.rows, p.rows);
        assert_eq!(back.write().unwrap(), bytes);
    }

    #[test]
    fn other_layouts_round_trip() {
        // (flags1, flags2, big endian, names)
        for (f1, f2, be, named) in [
            (0x85, 0x07, true, true),   // big-endian 64-bit
            (0x00, 0x00, false, true),  // 32-bit, inline type, 16-bit data start
            (0x01, 0x00, true, true),   // 32-bit with the 0x20-byte gap
            (0x03, 0x01, false, true),  // 32-bit data start at 0x30, UTF-16 names
            (0x80, 0x01, false, true),  // 32-bit offsets, type by offset
            (0x00, 0x00, false, false), // 32-bit without name slots
        ] {
            let mut p = Param::new("LAYOUT_ST", 3);
            p.format_flags1 = f1;
            p.format_flags2 = f2;
            p.big_endian = be;
            p.layout.unnamed_rows = !named;
            p.rows = (0..3)
                .map(|i| Row {
                    id: i * 100 - 1,
                    name: named.then(|| format!("row{i}")),
                    data: vec![i as u8; 16],
                })
                .collect();
            let bytes = p.write().unwrap();
            let back = Param::read(&bytes).unwrap();
            assert_eq!(back.rows, p.rows, "flags {f1:02X}/{f2:02X} be={be}");
            assert_eq!(back.param_type, "LAYOUT_ST");
            assert_eq!(
                back.write().unwrap(),
                bytes,
                "flags {f1:02X}/{f2:02X} be={be}"
            );
        }
    }

    #[test]
    fn mixed_row_sizes_are_refused() {
        let mut p = Param::new("T", 1);
        p.rows = vec![
            Row {
                id: 1,
                name: None,
                data: vec![0; 4],
            },
            Row {
                id: 2,
                name: None,
                data: vec![0; 5],
            },
        ];
        assert!(matches!(p.write(), Err(Error::RowSize { id: 2, .. })));
    }
}
