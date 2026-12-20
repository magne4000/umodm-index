//! Row-level merging of Elden Ring `regulation.bin` param changes.
//!
//! A `regulation.bin` is an AES-256-CBC envelope (fixed public key, IV in the
//! first 16 bytes) around a DCX envelope (DFLT/zlib through game 1.10, ZSTD
//! from 1.12.1) around a BND4 binder whose members are `*.param` files.
//!
//! - [`decode`] turns the file into a [`Regulation`]: binder members, each
//!   `.param` member parsed into [`Row`]s (id, optional name, raw bytes).
//! - [`diff`] lists the rows a modded regulation adds, removes or changes
//!   against vanilla, as [`RowChange`]s keyed `<ParamName>:<row id>`.
//! - [`merge`] lays several mods' changes over vanilla, later mods winning,
//!   and reports the rows more than one mod changes.
//! - [`encode`] rebuilds the binder, recompresses it in the regulation's own
//!   DCX format and re-encrypts it with the regulation's own IV.
//!
//! Pure computation: no file system, clock or threads; builds for
//! `wasm32-unknown-unknown`.
//!
//! Every format fact comes from these sources, pinned to the commits read
//! (December 2026); each file names the source files it follows:
//!
//! - SoulsFormatsNEXT, commit `defe6ce445084aa9d1a1d78e146da3ab2977d92a`:
//!   <https://github.com/soulsmods/SoulsFormatsNEXT/tree/defe6ce445084aa9d1a1d78e146da3ab2977d92a>
//!   (`Formats/DCX.cs`, `Formats/Binder/BND4/BND4.cs`,
//!   `Formats/PARAM/PARAM/PARAM.cs`, `Formats/PARAM/PARAM/Row.cs`,
//!   `Utilities/Cryptography/RegulationDecryptor.cs`).
//! - Smithbox, commit `12765c6d077522819cda623791cbff925de8382d`:
//!   <https://github.com/vawser/Smithbox/tree/12765c6d077522819cda623791cbff925de8382d>
//!   (its SoulsFormats fork under `src/Andre`; rows keyed by (ID, Index) in
//!   `Editors/Param Editor/Tools/Merge/ParamRegulationAutoMerge.cs`).
//! - Engine Wiki, "PARAM tables and regulation", a byte-level survey of 29
//!   Elden Ring regulations (1.00.0 to 1.17.3):
//!   <https://kalmarv.github.io/engine-wiki/engines/fromsoft/data-model/params/>.
//!   DFLT in regulations through 1.10, ZSTD from 1.12.1; every param
//!   little-endian with 64-bit offsets and UTF-16 names.
//!
//! Ported from the `er-params` crate (MIT OR Apache-2.0). Encode writes the
//! compression decode found; KRAK (Oodle) never occurs in a regulation and is
//! refused. Checked by hand against `openssl` and the reference `zstd` CLI,
//! not in the game.

mod bnd4;
mod bytes;
mod crypto;
mod dcx;
mod merge;
mod param;

use std::fmt;

pub use bnd4::Bnd4Header;
pub use crypto::ER_REGULATION_KEY;
pub use dcx::Compression;
pub use merge::{
    ChangeKind, Conflict, Merged, RowChange, apply_records, compatible, diff, merge, parse_key,
    row_key,
};
pub use param::{Param, Row};

/// A decoded `regulation.bin`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Regulation {
    /// The AES IV (the file's first 16 bytes), reused by [`encode`].
    pub iv: [u8; 16],
    /// The DCX envelope's compression, reused by [`encode`].
    pub compression: Compression,
    pub header: Bnd4Header,
    /// The binder's members in stored order.
    pub files: Vec<BinderFile>,
}

/// One member of the regulation binder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinderFile {
    pub id: i32,
    /// The member's path as stored in the binder.
    pub name: String,
    /// The flag byte as stored.
    pub raw_flags: u8,
    /// The member's own DCX envelope, when its flags mark it compressed.
    pub compression: Option<Compression>,
    pub content: FileContent,
}

/// What a binder member holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileContent {
    /// A member whose name ends in `.param`.
    Param(Param),
    /// Any other member, kept as bytes.
    Other(Vec<u8>),
}

impl BinderFile {
    /// An uncompressed member with the flag SoulsFormats gives new files
    /// (raw byte 0x40, for a header with the default bit order).
    pub fn new(id: i32, name: impl Into<String>, content: FileContent) -> Self {
        Self {
            id,
            name: name.into(),
            raw_flags: bnd4::file_flags_raw(false, bnd4::FILE_FLAG1),
            compression: None,
            content,
        }
    }

    /// The param name of a `.param` member: its file name without directory
    /// or extension (`…\EquipParamWeapon.param` gives `EquipParamWeapon`).
    pub fn param_name(&self) -> Option<&str> {
        param_name(&self.name)
    }
}

fn param_name(path: &str) -> Option<&str> {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let split = file.len().checked_sub(".param".len())?;
    let (stem, ext) = file.split_at_checked(split)?;
    ext.eq_ignore_ascii_case(".param").then_some(stem)
}

impl Regulation {
    /// An empty regulation: zero IV, SoulsFormats' default BND4 header with
    /// the given version bytes, and the given compression.
    pub fn new(version: [u8; 8], compression: Compression) -> Self {
        Self {
            iv: [0; 16],
            compression,
            header: Bnd4Header {
                version,
                ..Bnd4Header::default()
            },
            files: Vec::new(),
        }
    }

    /// The params in binder order, with their names (see
    /// [`BinderFile::param_name`]).
    pub fn params(&self) -> impl Iterator<Item = (&str, &Param)> {
        self.files
            .iter()
            .filter_map(|f| match (&f.content, f.param_name()) {
                (FileContent::Param(p), Some(name)) => Some((name, p)),
                _ => None,
            })
    }

    /// The param of the given name.
    pub fn param(&self, name: &str) -> Option<&Param> {
        self.params().find(|(n, _)| *n == name).map(|(_, p)| p)
    }

    /// The param of the given name, mutably.
    pub fn param_mut(&mut self, name: &str) -> Option<&mut Param> {
        self.files.iter_mut().find_map(|f| match &mut f.content {
            FileContent::Param(p) if param_name(&f.name) == Some(name) => Some(p),
            _ => None,
        })
    }
}

/// Decrypts, decompresses and parses a `regulation.bin`. Members named
/// `*.param` are parsed as params; param names must be unique.
pub fn decode(bytes: &[u8]) -> Result<Regulation, Error> {
    let (iv, plain) = crypto::decrypt(bytes)?;
    let (compression, binder) = dcx::decompress(&plain)?;
    drop(plain);
    let (header, raw) = bnd4::read(&binder)?;
    drop(binder);
    let mut files = Vec::with_capacity(raw.len());
    let mut seen = std::collections::HashSet::new();
    for f in raw {
        let content = match param_name(&f.name) {
            Some(name) => {
                if !seen.insert(name.to_owned()) {
                    return Err(Error::DuplicateParam(name.to_owned()));
                }
                FileContent::Param(Param::read(&f.bytes).map_err(|e| e.in_file(&f.name))?)
            }
            None => FileContent::Other(f.bytes),
        };
        files.push(BinderFile {
            id: f.id,
            name: f.name,
            raw_flags: f.raw_flags,
            compression: f.compression,
            content,
        });
    }
    Ok(Regulation {
        iv,
        compression,
        header,
        files,
    })
}

/// Rebuilds the binder, wraps it in `regulation.compression` and encrypts it
/// with `regulation.iv`.
pub fn encode(regulation: &Regulation) -> Result<Vec<u8>, Error> {
    let raw = regulation
        .files
        .iter()
        .map(|f| {
            let bytes = match &f.content {
                FileContent::Param(p) => p.write().map_err(|e| e.in_file(&f.name))?,
                FileContent::Other(b) => b.clone(),
            };
            Ok(bnd4::RawFile {
                raw_flags: f.raw_flags,
                id: f.id,
                name: f.name.clone(),
                compression: f.compression,
                bytes,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let binder = bnd4::write(&regulation.header, &raw)?;
    drop(raw);
    let dcx = dcx::compress(&binder, &regulation.compression)?;
    drop(binder);
    Ok(crypto::encrypt(&regulation.iv, dcx))
}

/// Why decoding, merging or encoding failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Bytes that do not follow the format: which structure, and what is wrong.
    Format { what: &'static str, detail: String },
    /// A valid variant this crate does not handle.
    Unsupported(String),
    /// A DCX envelope compressed with Oodle Kraken (`KRAK`), a proprietary
    /// codec with no pure-Rust implementation.
    Oodle,
    /// A size or count that does not fit its field, or exceeds the memory
    /// budget.
    TooLarge(String),
    /// A row whose byte size differs from the param's other rows.
    RowSize {
        param: String,
        id: i32,
        expected: usize,
        found: usize,
    },
    /// Two `.param` members with the same param name.
    DuplicateParam(String),
    /// A mod's param cannot be laid over vanilla's: different row size or
    /// param type (typically a mod built for another game version).
    Incompatible {
        param: String,
        mod_index: usize,
        detail: String,
    },
    /// An error inside the named binder member.
    InFile { file: String, error: Box<Error> },
}

impl Error {
    pub(crate) fn format(what: &'static str, detail: String) -> Self {
        Self::Format { what, detail }
    }

    fn in_file(self, file: &str) -> Self {
        Self::InFile {
            file: file.to_owned(),
            error: Box::new(self),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format { what, detail } => write!(f, "invalid {what}: {detail}"),
            Self::Unsupported(what) => write!(f, "unsupported: {what}"),
            Self::Oodle => f.write_str("DCX KRAK (Oodle Kraken) compression is not supported"),
            Self::TooLarge(what) => write!(f, "too large: {what}"),
            Self::RowSize {
                param,
                id,
                expected,
                found,
            } => write!(
                f,
                "{param}: row {id} is {found} bytes, the param's rows are {expected}"
            ),
            Self::DuplicateParam(name) => write!(f, "two members are named param {name}"),
            Self::Incompatible {
                param,
                mod_index,
                detail,
            } => {
                write!(
                    f,
                    "mod {mod_index}: param {param} does not match vanilla: {detail}"
                )
            }
            Self::InFile { file, error } => write!(f, "{file}: {error}"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests;
