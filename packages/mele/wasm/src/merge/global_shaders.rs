//! `GlobalShaderCache-PC-D3D-SM5.bin`: the shaders the engine itself draws
//! with, which a `GlobalShader-<number>-….m3gs` replaces one of.

use super::package::Reader;

/// The number of the shader a file replaces, and its record's name.
pub fn number(file: &str) -> Option<usize> {
    let rest = file.strip_prefix("GlobalShader-")?;
    rest.split_once('-')?.0.parse().ok()
}

/// Puts each shader of `replaced` in the place of the one of its number.
pub fn merge(cache: &[u8], replaced: &[(usize, &[u8])]) -> Result<Vec<u8>, String> {
    let mut r = Reader::new(cache, 0);
    if r.take(4)? != b"BMSG" {
        return Err("it is not a global shader cache".into());
    }
    // The versions, the platform, then a checksum for each kind of shader.
    r.take(9)?;
    for _ in 0..r.count()? {
        r.string()?;
        r.take(4)?;
    }
    for _ in 0..r.count()? {
        r.string()?;
    }
    let count = r.count()?;
    if let Some((number, _)) = replaced.iter().find(|&&(number, _)| number >= count) {
        return Err(format!("there is no shader {number}: the game has {count}"));
    }
    let mut out = cache[..r.at].to_vec();
    for number in 0..count {
        let start = r.at;
        let kind = r.string()?;
        r.take(16)?;
        // Where the next one starts, as a place in the file.
        let end_at = r.at;
        let end = r.count()?;
        // The platform and the kind of shader; two have their parameters here.
        r.take(match &*kind {
            "FBinkYCrCbAToRGBAPixelShader" => 8,
            "FBinkYCrCbToRGBNoPixelAlphaPixelShader" => 50,
            _ => 2,
        })?;
        let code = r.at;
        let size = r.count()?;
        let after = r.at + size;
        if end < after || end > cache.len() {
            return Err(format!("unexpected end of file in shader {number}"));
        }
        out.extend(&cache[start..end_at]);
        let place = out.len();
        out.extend([0; 4]);
        out.extend(&cache[end_at + 4..code]);
        match replaced.iter().rev().find(|&&(known, _)| known == number) {
            Some((_, shader)) => {
                out.extend((shader.len() as u32).to_le_bytes());
                out.extend(*shader);
            }
            None => out.extend(&cache[code..after]),
        }
        out.extend(&cache[after..end]);
        let next = out.len() as u32;
        out[place..place + 4].copy_from_slice(&next.to_le_bytes());
        r.at = end;
    }
    out.extend(&cache[r.at..]);
    Ok(out)
}
