//! The textures of the three games, by the number a `.mem` names each with: the CRC-32 of
//! its largest image. Each comes with the path the game loads it under, which LE Texture
//! Override goes by. `data/` holds a table for each game, which `examples/texture_tables`
//! makes of an installation.

use std::io::Read as _;

use super::package::{Game, Reader};

/// A texture of a game's own packages. One path has two rows where two packages hold
/// another image under it, and one image a row for each path it has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub crc: u32,
    /// `<package>.<group>.<name>`.
    pub path: String,
    /// Its pixel format, by its place in [`super::textures::FORMATS`].
    pub format: u8,
    pub srgb: bool,
    /// Whether it has one image, and no smaller ones.
    pub single: bool,
    pub width: u16,
    pub height: u16,
}

impl Row {
    /// What people call it.
    pub fn name(&self) -> &str {
        self.path.rsplit('.').next().unwrap_or(&self.path)
    }
}

/// The table of `game`.
pub fn table(game: Game) -> Vec<Row> {
    let packed: &[u8] = match game {
        Game::Le1 => include_bytes!("../../data/le1.textures"),
        Game::Le2 => include_bytes!("../../data/le2.textures"),
        Game::Le3 => include_bytes!("../../data/le3.textures"),
    };
    let mut plain = Vec::new();
    lzma_rust2::LzmaReader::new_mem_limit(packed, u32::MAX, None)
        .and_then(|mut reader| reader.read_to_end(&mut plain))
        .expect("the package's own table is whole");
    read(&plain).expect("the package's own table is valid")
}

/// Writes `rows`, sorted by their paths, a column after the other: most of a path is the
/// start of the one before it.
pub fn write(rows: &[Row]) -> Vec<u8> {
    let mut out = (rows.len() as u32).to_le_bytes().to_vec();
    out.extend(rows.iter().flat_map(|row| row.crc.to_le_bytes()));
    out.extend(rows.iter().map(|row| row.format));
    let flags = |row: &Row| u8::from(row.srgb) | (u8::from(row.single) << 1);
    out.extend(rows.iter().map(flags));
    out.extend(rows.iter().flat_map(|row| row.width.to_le_bytes()));
    out.extend(rows.iter().flat_map(|row| row.height.to_le_bytes()));
    let mut before: &[u8] = &[];
    for row in rows {
        let path = row.path.as_bytes();
        let same = before.iter().zip(path).take_while(|(a, b)| a == b).count();
        out.extend([same as u8, (path.len() - same) as u8]);
        out.extend(&path[same..]);
        before = path;
    }
    out
}

fn read(bytes: &[u8]) -> Result<Vec<Row>, String> {
    let mut r = Reader::new(bytes, 0);
    let count = r.count()?;
    let crcs = r.take(count * 4)?.as_chunks::<4>().0;
    let (formats, flags) = (r.take(count)?, r.take(count)?);
    let widths = r.take(count * 2)?.as_chunks::<2>().0;
    let heights = r.take(count * 2)?.as_chunks::<2>().0;
    let mut path = Vec::new();
    let rows = (0..count).map(|i| {
        let (same, more) = (r.u8()?, r.u8()?);
        path.truncate(same.into());
        path.extend(r.take(more.into())?);
        Ok(Row {
            crc: u32::from_le_bytes(crcs[i]),
            path: String::from_utf8(path.clone()).map_err(|error| error.to_string())?,
            format: formats[i],
            srgb: flags[i] & 1 != 0,
            single: flags[i] & 2 != 0,
            width: u16::from_le_bytes(widths[i]),
            height: u16::from_le_bytes(heights[i]),
        })
    });
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_reads_as_it_was_written() {
        let row = |crc, path: &str, srgb, single| Row {
            crc,
            path: path.into(),
            format: 53,
            srgb,
            single,
            width: 4096,
            height: 2,
        };
        let rows = [
            row(1, "A.Faces.Eye", true, false),
            row(0xFFFF_FFFF, "A.Faces.Eyelash", false, true),
            row(3, "B", false, false),
        ];
        assert_eq!(read(&write(&rows)).unwrap(), rows);
        assert_eq!(rows[0].name(), "Eye");
    }

    #[test]
    fn each_game_has_its_table() {
        for (game, least) in [
            (Game::Le1, 15_000),
            (Game::Le2, 17_000),
            (Game::Le3, 28_000),
        ] {
            let rows = table(game);
            assert!(rows.len() > least, "{game:?}: {}", rows.len());
            // A face all three games have.
            assert!(
                rows.iter()
                    .any(|row| row.path == "BIOG_HMM_HED_PROMorph.Eye.EYE_Diff"),
                "{game:?}"
            );
        }
    }
}
