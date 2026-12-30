//! The shaders of the materials a merge brings: a package keeps the ones the
//! game's own cache lacks in an object of its own, `SeekFreeShaderCache`.

use std::collections::HashSet;

use super::binary::{self, Cache};
use super::package::{Export, FLAGS_LOADED, Name, Package, put};
use super::props::{Field, What};

const CACHE: &str = "SeekFreeShaderCache";
const STANDALONE: u64 = 0x0008_0000_0000_0000;

fn relink(from: &Package, to: &mut Package, data: &mut [u8], fields: &[Field]) {
    for field in fields {
        if field.what == What::Name {
            let index = i32::from_le_bytes(data[field.at..field.at + 4].try_into().unwrap());
            let index = to.add_name(from.text(index));
            data[field.at..field.at + 4].copy_from_slice(&index.to_le_bytes());
        }
    }
}

/// Copies the shaders of `materials`, objects of `from`, that `to` lacks.
pub fn copy(from: &Package, to: &mut Package, materials: &[i32]) -> Result<(), String> {
    let Some(source) = from
        .find_class(CACHE, "ShaderCache")
        .filter(|&index| index > 0)
    else {
        return Ok(());
    };
    let mut wanted = HashSet::new();
    for &index in materials {
        let data = from.data(index)?;
        if let Some(key) = binary::shader_key(from, index, &data)? {
            let mut key = data[key].to_vec();
            // A material with no static parameter keeps its GUID alone.
            key.resize(key.len().max(28), 0);
            wanted.insert(key);
        }
    }
    if wanted.is_empty() {
        return Ok(());
    }
    let mut data = from.data(source)?.into_owned();
    let (fields, cache) = binary::shader_cache(from, source, &data)?;
    let maps: Vec<usize> = (0..cache.maps.len())
        .filter(|&i| wanted.contains(&data[cache.maps[i].key.clone()]))
        .collect();
    if maps.is_empty() {
        return Ok(());
    }
    relink(from, to, &mut data, &fields);
    let guids: HashSet<[u8; 16]> = maps
        .iter()
        .flat_map(|&i| cache.maps[i].shaders.iter().copied())
        .collect();
    let shaders = (0..cache.shaders.len())
        .filter(|&i| guids.contains(&cache.shaders[i].guid))
        .collect::<Vec<_>>();
    let added = Part {
        data: &data,
        cache: &cache,
        shaders,
        maps,
    };

    let known = to
        .find_class(CACHE, "ShaderCache")
        .filter(|&index| index > 0);
    if let Some(index) = known {
        let old = to.data(index)?.into_owned();
        let (_, cache) = binary::shader_cache(to, index, &old)?;
        let had: HashSet<[u8; 16]> = cache.shaders.iter().map(|s| s.guid).collect();
        let keys: HashSet<&[u8]> = cache.maps.iter().map(|m| &old[m.key.clone()]).collect();
        let mut added = added;
        added
            .shaders
            .retain(|&i| !had.contains(&added.cache.shaders[i].guid));
        added
            .maps
            .retain(|&i| !keys.contains(&added.data[added.cache.maps[i].key.clone()]));
        let kept = Part {
            shaders: (0..cache.shaders.len()).collect(),
            maps: (0..cache.maps.len()).collect(),
            data: &old,
            cache: &cache,
        };
        let joined = join(&[kept, added]);
        to.set_data(index, joined);
        return Ok(());
    }
    let joined = join(&[added]);
    let class = super::port::class_import(to, "Engine", "ShaderCache");
    let mut export = Export::new(class, 0, 0, 0, joined);
    export.name = to.put_name(&Name::parse(CACHE));
    export.flags = FLAGS_LOADED | STANDALONE;
    to.add_export(export);
    Ok(())
}

/// Some shaders and maps of one cache.
struct Part<'a> {
    data: &'a [u8],
    cache: &'a Cache,
    shaders: Vec<usize>,
    maps: Vec<usize>,
}

/// One cache of several, with what the first says of the engine's shaders.
/// Its places count from its own start.
fn join(parts: &[Part<'_>]) -> Vec<u8> {
    let first = &parts[0];
    // What comes first ends with the count of the shaders.
    let start = first
        .cache
        .shaders
        .first()
        .map_or(first.cache.factories.start, |s| s.at.start);
    let mut out = first.data[..start - 4].to_vec();
    let append = |out: &mut Vec<u8>, data: &[u8], at: &std::ops::Range<usize>, end_at: usize| {
        let place = out.len() + end_at - at.start;
        out.extend(&data[at.clone()]);
        let end = out.len() as i32;
        out[place..place + 4].copy_from_slice(&end.to_le_bytes());
    };
    put(&mut out, parts.iter().map(|p| p.shaders.len() as i32).sum());
    for part in parts {
        for shader in part.shaders.iter().map(|&i| &part.cache.shaders[i]) {
            append(&mut out, part.data, &shader.at, shader.end_at);
        }
    }
    out.extend(&first.data[first.cache.factories.clone()]);
    put(&mut out, parts.iter().map(|p| p.maps.len() as i32).sum());
    for part in parts {
        for map in part.maps.iter().map(|&i| &part.cache.maps[i]) {
            append(&mut out, part.data, &map.at, map.end_at);
        }
    }
    let end = first
        .cache
        .maps
        .last()
        .map_or(first.cache.factories.end + 4, |m| m.at.end);
    out.extend(&first.data[end..]);
    out
}
