//! Baldur's Gate 3 mod paks and the game's mod order file.
//!
//! - [`read_meta`] reads a mod pak (LSPK v15, v16 or v18) and returns the
//!   module info of its `Mods/<Folder>/meta.lsx`, or `None` for an override
//!   pak without one.
//! - [`parse_header`], [`locate_meta`] and [`decode_meta`] do the same in
//!   three steps, each on a small slice of the pak, so a host never needs the
//!   whole pak in memory; [`read_info_from`] chains them over a fetch
//!   callback.
//! - [`render_modsettings`] writes `PlayerProfiles/Public/modsettings.lsx`
//!   from a load order, keeping the prior file's header and base module;
//!   [`read_modsettings`] reads one back.
//!
//! Pure Rust, no I/O, no clock: it builds for `wasm32-unknown-unknown`.
//! The format facts and their sources are in `wasm/NOTES.md`. Ported from
//! the bg3-pak scratch crate (MIT OR Apache-2.0).

mod lsx;
mod meta;
mod modsettings;
mod pak;

#[cfg(test)]
pub(crate) mod testpak;

use std::fmt;

pub use meta::{Dependency, LARIAN_MODULES, ModMeta, is_larian_module, parse_meta_lsx};
pub use modsettings::{BaseModule, read_modsettings, render_modsettings, render_modsettings_with};
pub use pak::{
    Compression, HEADER_LEN, MAX_META_SIZE, MetaLocation, PakEntry, PakHeader, PakInfo, Storage,
    decode_meta, find_meta, locate_meta, parse_file_list, parse_header, read_info_from, read_meta,
};

/// What went wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The bytes do not start with the `LSPK` signature.
    NotAPak,
    /// An LSPK version this crate does not read (BG3 uses 15, 16 and 18).
    UnsupportedVersion(u32),
    /// A slice is shorter than the layout needs.
    Truncated {
        what: &'static str,
        need: u64,
        have: u64,
    },
    /// Sizes or compressed data that do not add up.
    Corrupt(String),
    /// A compression method other than none, zlib, LZ4 or zstd.
    UnsupportedCompression(u32),
    /// The meta.lsx lives in archive part N (`<name>_N.pak`), which
    /// [`read_meta`] does not have.
    OtherPart(u32),
    /// The host's fetch callback failed.
    Fetch(String),
    /// XML that even a lenient reader cannot parse.
    Xml(String),
    /// A meta.lsx without the module info the game needs.
    Meta(String),
    /// A modsettings.lsx that is not the game's layout.
    ModSettings(String),
    /// A mod passed to the renderer that the game could not load.
    InvalidModule(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotAPak => f.write_str("not an LSPK pak: no LSPK signature"),
            Error::UnsupportedVersion(v) => {
                write!(
                    f,
                    "LSPK version {v} is not supported (BG3 paks are v15, v16 or v18)"
                )
            }
            Error::Truncated { what, need, have } => {
                write!(f, "{what} is truncated: needs {need} bytes, has {have}")
            }
            Error::Corrupt(m) => write!(f, "corrupt pak: {m}"),
            Error::UnsupportedCompression(m) => write!(f, "unsupported compression method {m}"),
            Error::OtherPart(p) => {
                write!(
                    f,
                    "meta.lsx is stored in archive part {p}, a separate _{p}.pak file"
                )
            }
            Error::Fetch(m) => write!(f, "fetch failed: {m}"),
            Error::Xml(m) => write!(f, "malformed XML: {m}"),
            Error::Meta(m) => write!(f, "invalid meta.lsx: {m}"),
            Error::ModSettings(m) => write!(f, "invalid modsettings.lsx: {m}"),
            Error::InvalidModule(m) => write!(f, "invalid module: {m}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T, E = Error> = std::result::Result<T, E>;
