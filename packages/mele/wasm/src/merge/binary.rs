//! The data of an object after its property list, class by class: which of
//! its bytes name something, point at an object, or hold a place in the file.

use std::ops::Range;

use super::bytecode;
use super::package::{Game, Package, Reader};
use super::props::{self, Field, Tag, Walker, What};
use super::types::Types;

type Result<T = ()> = std::result::Result<T, String>;

/// Every field of an export's data. An unknown class with data of its own
/// is taken to hold none, as Mod Manager takes it.
pub fn fields(package: &Package, types: &Types, index: i32, data: &[u8]) -> Result<Vec<Field>> {
    walk(package, types, index, data)
        .map(|(fields, _)| fields)
        .map_err(|error| {
            let class = package.class_name(index);
            format!(
                "the {class} {} in {}: {error}",
                package.path(index),
                package.file
            )
        })
}

/// The fields, and where the walk stopped: at the data's end when the class
/// is known.
pub fn walk(
    package: &Package,
    types: &Types,
    index: i32,
    data: &[u8],
) -> Result<(Vec<Field>, Option<usize>)> {
    let export = package.export(index).ok_or("no such export")?;
    let class = package.class_name(index).to_owned();
    let mut w = Walker {
        package,
        types,
        base: export.offset(),
        fields: Vec::new(),
    };
    let mut r = Reader::new(data, 0);
    let start = props::start(package, index, data, Some(types))?;
    if export.class == 0 {
        r.at = 4;
    } else {
        if export.has_stack() {
            w.object(&mut r)?;
            w.object(&mut r)?;
        } else if let Some(owner) = props::template_owner(package, index, data, types)? {
            r.at = owner;
            w.object(&mut r)?;
            if start - owner >= 16 {
                w.name(&mut r)?;
            }
        }
        r.at = start;
        if start + 8 > data.len() {
            return Ok((w.fields, None));
        }
        w.list(&mut r, &class, export.is_default())?;
        if export.is_default() {
            // The engine keeps nothing after a class's defaults.
            return Ok((w.fields, None));
        }
    }
    if r.at == data.len() {
        return Ok((w.fields, None));
    }
    let known = {
        let mut b = Binary {
            game: package.game,
            w: &mut w,
            r: &mut r,
        };
        b.object_data(index, &class)?
    };
    let end = r.at;
    Ok((w.fields, known.then_some(end)))
}

/// Whether an export's data holds places in the file the game reads by: it
/// cannot move without a change.
pub fn holds_offsets(package: &Package, index: i32) -> bool {
    let stays = match package.class_name(index) {
        "ShaderCache" => return true,
        "WwiseStream" => "Filename",
        "TextureMovie" => "TextureFileCacheName",
        _ => return false,
    };
    if package.export(index).is_some_and(|e| e.is_default()) {
        return false;
    }
    // One that names another file has its data there.
    let Ok(data) = package.data(index) else {
        return true;
    };
    let Ok((tags, _)) = props::tags(package, &data, 4) else {
        return true;
    };
    !tags.iter().any(|tag| tag.name.is(stays))
}

/// Corrects the places in the file that `data` holds, once it lies at
/// `offset`.
pub fn rebase(package: &Package, index: i32, data: &mut [u8], offset: usize) -> Result {
    let holds = matches!(
        package.class_name(index),
        "ShaderCache"
            | "WwiseStream"
            | "WwiseBank"
            | "TextureMovie"
            | "Texture2D"
            | "TextureCube"
            | "ShadowMapTexture2D"
            | "LightMapTexture2D"
            | "TextureFlipBook"
            | "SoundNodeWave"
            | "TextureRenderTarget2D"
            | "TerrainWeightMapTexture"
    );
    if !holds || package.export(index).is_some_and(|e| e.is_default()) {
        return Ok(());
    }
    // None of these classes needs a type to be read past its list.
    let (_, start) = props::tags(package, data, 4)?;
    let types = Types::default();
    let base = package.export(index).map_or(0, |e| e.offset());
    let mut w = Walker {
        package,
        types: &types,
        base,
        fields: Vec::new(),
    };
    let mut r = Reader::new(data, start);
    if start < data.len() {
        let class = package.class_name(index).to_owned();
        Binary {
            game: package.game,
            w: &mut w,
            r: &mut r,
        }
        .object_data(index, &class)?;
    }
    let fields = w.fields;
    for field in fields {
        if let What::Offset(to) = field.what {
            let place = i32::try_from(offset + to).map_err(|_| "the package passes 2 GB")?;
            data[field.at..field.at + 4].copy_from_slice(&place.to_le_bytes());
        }
    }
    Ok(())
}

/// Where the parts of a shader cache lie in its data.
#[derive(Default)]
pub struct Cache {
    pub shaders: Vec<Shader>,
    /// Between the last shader and the count of the maps.
    pub factories: Range<usize>,
    pub maps: Vec<ShaderMap>,
}

pub struct Shader {
    pub guid: [u8; 16],
    /// The place that says where it ends.
    pub end_at: usize,
    pub at: Range<usize>,
}

/// The shaders of one material.
pub struct ShaderMap {
    /// The material's GUID and its static parameters.
    pub key: Range<usize>,
    pub end_at: usize,
    pub at: Range<usize>,
    pub shaders: Vec<[u8; 16]>,
}

/// The fields of a shader cache, and where its parts lie.
pub fn shader_cache(package: &Package, index: i32, data: &[u8]) -> Result<(Vec<Field>, Cache)> {
    let types = Types::default();
    let base = package.export(index).map_or(0, |e| e.offset());
    let mut w = Walker {
        package,
        types: &types,
        base,
        fields: Vec::new(),
    };
    let mut r = Reader::new(data, 4);
    w.list(&mut r, "ShaderCache", false)?;
    let mut cache = Cache::default();
    Binary {
        game: package.game,
        w: &mut w,
        r: &mut r,
    }
    .shader_cache(&mut cache)?;
    Ok((w.fields, cache))
}

/// The static parameters a material's shaders are kept under, as they lie in
/// its data: none when it brings no shader of its own.
pub fn shader_key(package: &Package, index: i32, data: &[u8]) -> Result<Option<Range<usize>>> {
    let (_, start) = props::tags(package, data, 4)?;
    let types = Types::default();
    let mut w = Walker {
        package,
        types: &types,
        base: 0,
        fields: Vec::new(),
    };
    let mut r = Reader::new(data, start);
    let mut b = Binary {
        game: package.game,
        w: &mut w,
        r: &mut r,
    };
    match package.class_name(index) {
        "Material" => {
            b.each(Binary::string)?;
            b.each(|b| b.skip(8))?;
            b.skip(4)?;
            let at = b.r.at;
            // A plain material has its GUID alone.
            Ok(Some(at..at + 16))
        }
        "MaterialInstanceConstant" | "MaterialInstanceTimeVarying" => {
            let resource = b.tag(index, "bHasStaticPermutationResource");
            if !resource.is_some_and(|tag| data[tag.value] != 0) {
                return Ok(None);
            }
            b.material_resource()?;
            let at = b.r.at;
            b.parameter_set()?;
            Ok(Some(at..b.r.at))
        }
        _ => Ok(None),
    }
}

struct Binary<'w, 'p, 'r, 'd> {
    game: Game,
    w: &'w mut Walker<'p>,
    r: &'r mut Reader<'d>,
}

impl Binary<'_, '_, '_, '_> {
    fn name(&mut self) -> Result<super::package::Name> {
        self.w.name(self.r)
    }

    fn object(&mut self) -> Result<i32> {
        self.w.object(self.r)
    }

    fn skip(&mut self, count: usize) -> Result {
        self.r.take(count).map(drop)
    }

    fn string(&mut self) -> Result {
        self.r.string().map(drop)
    }

    /// The next four bytes hold the place right after them.
    fn here(&mut self) -> Result {
        let at = self.r.at;
        self.w.fields.push(Field {
            at,
            what: What::Offset(at + 4),
        });
        self.skip(4)
    }

    fn each(&mut self, mut item: impl FnMut(&mut Self) -> Result) -> Result {
        for _ in 0..self.r.count()? {
            item(self)?;
        }
        Ok(())
    }

    /// A count of items of `size` bytes.
    fn items(&mut self, size: usize) -> Result {
        let count = self.r.count()?;
        self.skip(count * size)
    }

    /// The same, after the size of one.
    fn sized(&mut self) -> Result {
        let size = self.r.count()?;
        self.items(size)
    }

    fn objects(&mut self) -> Result {
        self.each(|b| b.object().map(drop))
    }

    /// Flags, a count, a size, a place, then the bytes.
    fn bulk(&mut self) -> Result {
        self.skip(8)?;
        let size = self.r.count()?;
        self.here()?;
        self.skip(size)
    }

    fn tag(&self, index: i32, name: &str) -> Option<Tag> {
        let start = props::start(self.w.package, index, self.r.bytes, None).ok()?;
        let (tags, _) = props::tags(self.w.package, self.r.bytes, start).ok()?;
        tags.into_iter().find(|tag| tag.name.is(name))
    }

    /// False when the class is not known.
    fn object_data(&mut self, index: i32, class: &str) -> Result<bool> {
        let (first, second, third) = (
            self.game == Game::Le1,
            self.game == Game::Le2,
            self.game == Game::Le3,
        );
        match class {
            "Class" => {
                self.state()?;
                self.skip(4)?;
                self.object()?;
                self.name()?;
                self.each(|b| {
                    b.name()?;
                    b.object().map(drop)
                })?;
                self.each(|b| {
                    b.object()?;
                    b.object().map(drop)
                })?;
                self.name()?;
                self.skip(if second { 8 } else { 4 })?;
                self.object()?;
                if third {
                    self.objects()?;
                }
            }
            "State" => self.state()?,
            "Function" => {
                self.structure()?;
                // Its number, its precedence, its flags, its friendly name.
                self.skip(if third { 6 } else { 7 })?;
                if !third {
                    self.name()?;
                }
            }
            "ScriptStruct" => {
                self.structure()?;
                self.skip(4)?;
                let name = self.w.package.object_name(index).to_string();
                self.w.list(self.r, &name, true)?;
            }
            "Enum" => {
                self.field()?;
                self.each(|b| b.name().map(drop))?;
            }
            "Const" => {
                self.field()?;
                self.string()?;
            }
            "IntProperty" | "BoolProperty" | "FloatProperty" | "NameProperty" | "StrProperty"
            | "StringRefProperty" => self.property()?,
            "ByteProperty" | "BioMask4Property" | "ObjectProperty" | "ComponentProperty"
            | "InterfaceProperty" | "ArrayProperty" | "StructProperty" => {
                self.property()?;
                self.object()?;
            }
            "ClassProperty" | "MapProperty" | "DelegateProperty" => {
                self.property()?;
                self.object()?;
                self.object()?;
            }
            "ObjectRedirector" => drop(self.object()?),
            "Texture2D"
            | "ShadowMapTexture2D"
            | "TerrainWeightMapTexture"
            | "TextureFlipBook"
            | "LightMapTexture2D" => {
                self.source_art()?;
                self.each(|b| {
                    let storage = b.r.u32()?;
                    b.skip(4)?;
                    if storage & 1 == 0 {
                        let size = b.r.count()?;
                        b.here()?;
                        b.skip(size)?;
                    } else {
                        b.skip(8)?;
                    }
                    b.skip(8)
                })?;
                self.skip(if class == "LightMapTexture2D" { 28 } else { 24 })?;
            }
            "TextureCube" | "TextureRenderTarget2D" => self.source_art()?,
            "TextureMovie" => {
                if !third {
                    self.bulk()?;
                }
                let external = self.r.u32()? != 0;
                self.skip(4)?;
                let size = self.r.count()?;
                if external {
                    self.skip(4)?;
                } else {
                    self.here()?;
                    self.skip(size)?;
                }
            }
            "WwiseStream" => {
                if second {
                    self.skip(8)?;
                }
                self.skip(8)?;
                let size = self.r.count()?;
                if self.tag(index, "Filename").is_some() {
                    self.skip(4)?;
                } else {
                    self.here()?;
                    self.skip(size)?;
                }
            }
            "WwiseBank" => {
                if second && self.r.u64()? == 0 {
                    return Ok(true);
                }
                self.bulk()?;
            }
            "WwiseEvent" if third => self.objects()?,
            "WwiseEvent" => self.skip(4)?,
            "SoundNodeWave" => {
                self.skip(8)?;
                self.bulk()?;
                self.skip(4)?;
                self.bulk()?;
                self.bulk()?;
                self.bulk()?;
            }
            "SoundCue" => self.each(|b| {
                b.object()?;
                b.skip(8)
            })?,
            "Bio2DA" | "Bio2DANumberedRows" => {
                // A table that numbers its cells starts with a zero.
                let count = self.r.count()?;
                let indexed = count == 0;
                let count = if indexed { self.r.count()? } else { count };
                for _ in 0..count {
                    if indexed {
                        self.skip(4)?;
                    }
                    match self.r.u8()? {
                        0 | 2 => self.skip(4)?,
                        1 => drop(self.name()?),
                        other => return Err(format!("a cell is of an unknown kind, {other}")),
                    }
                }
                if !indexed {
                    self.skip(4)?;
                }
                self.each(|b| {
                    b.name()?;
                    b.skip(4)
                })?;
            }
            "GuidCache" => self.each(|b| {
                b.name()?;
                b.skip(16)
            })?,
            "BioDynamicAnimSet" => self.each(|b| {
                b.name()?;
                b.skip(4)
            })?,
            "BioTlkFileSet" => self.each(|b| {
                b.name()?;
                b.skip(4)?;
                b.object()?;
                b.object().map(drop)
            })?,
            "BioInert" => self.each(|b| {
                b.name()?;
                if first {
                    b.object()?;
                }
                b.skip(16)
            })?,
            "BioSquadCombat" if first => self.each(|b| {
                b.object()?;
                b.skip(20)
            })?,
            "BioStateEventMap" => self.each(|b| {
                b.skip(8)?;
                b.each(Self::state_event)
            })?,
            "BioQuestMap" => {
                self.each(Self::quest)?;
                for _ in 0..3 {
                    self.each(|b| {
                        b.skip(8)?;
                        b.items(20)
                    })?;
                }
            }
            "BioGestureRuntimeData" => {
                self.each(|b| {
                    b.name()?;
                    b.name().map(drop)
                })?;
                if first {
                    self.each(|b| (0..10).try_for_each(|_| b.name().map(drop)))?;
                } else {
                    self.each(Self::gesture_prop)?;
                }
            }
            "MorphTarget" => {
                self.each(|b| {
                    b.items(18)?;
                    b.skip(4)
                })?;
                self.each(|b| {
                    b.skip(12)?;
                    b.name().map(drop)
                })?;
            }
            "PrefabInstance" => {
                self.each(|b| {
                    b.object()?;
                    b.object().map(drop)
                })?;
                self.each(|b| {
                    b.object()?;
                    b.skip(4)
                })?;
            }
            "Material" | "DecalMaterial" => {
                self.material_resource()?;
                self.material_resource()?;
            }
            "MaterialInstanceConstant" | "MaterialInstanceTimeVarying" => {
                let resource = self.tag(index, "bHasStaticPermutationResource");
                if !resource.is_some_and(|tag| self.r.bytes[tag.value] != 0) {
                    return Ok(false);
                }
                for _ in 0..2 {
                    self.material_resource()?;
                    self.parameter_set()?;
                }
            }
            "StaticMesh" => self.static_mesh()?,
            "FracturedStaticMesh" => {
                self.static_mesh()?;
                self.object()?;
                // Nothing after it points at an object.
                self.r.at = self.r.bytes.len();
            }
            "SkeletalMesh" | "BioSocketSupermodel" => self.skeletal_mesh()?,
            "StaticMeshComponent"
            | "CoverMeshComponent"
            | "InteractiveFoliageComponent"
            | "SplineMeshComponent"
            | "FracturedStaticMeshComponent"
            | "FracturedSkinnedMeshComponent" => self.each(|b| {
                b.objects()?;
                b.objects()?;
                b.light_map()?;
                if b.r.u8()? != 0 {
                    b.color_buffer()?;
                }
                Ok(())
            })?,
            "FluidSurfaceComponent" => self.light_map()?,
            "DecalComponent" => self.each(|b| {
                b.object()?;
                b.sized()?;
                b.sized()?;
                b.skip(4)?;
                b.light_map()?;
                b.objects()?;
                b.skip(8)
            })?,
            "ShaderCache" => self.shader_cache(&mut Cache::default())?,
            "BioStage" if third => {
                if self.r.i32()? == 0 {
                    return Ok(true);
                }
                self.name()?;
                self.skip(4)?;
                let count = self.r.count()?;
                self.skip(4)?;
                for _ in 0..count {
                    self.name()?;
                    self.w.list(self.r, "BioStageCamera", false)?;
                }
            }
            "Level" | "World" | "Model" | "Polys" | "ModelComponent" | "Terrain"
            | "TerrainComponent" => return Err("a merge cannot carry this class".into()),
            // Numbers and text only.
            "AnimSequence" if second => {
                self.skip(12)?;
                self.here()?;
                self.items(1)?;
            }
            _ if self.w.types.is_a(class, "BioPawn") => self.each(|b| {
                b.name()?;
                b.object().map(drop)
            })?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn field(&mut self) -> Result {
        self.object()?;
        self.object().map(drop)
    }

    fn property(&mut self) -> Result {
        self.field()?;
        self.skip(4)?;
        let flags = self.r.u64()?;
        self.name()?;
        self.object()?;
        // One that is sent over the network says when.
        if flags & 0x20 != 0 {
            self.skip(2)
        } else {
            Ok(())
        }
    }

    fn structure(&mut self) -> Result {
        self.field()?;
        self.object()?;
        self.skip(4)?;
        let end = self.r.count()? + self.r.at;
        bytecode::walk(self.w, self.r, end)
    }

    fn state(&mut self) -> Result {
        self.structure()?;
        self.skip(22)?;
        self.each(|b| {
            b.name()?;
            b.object().map(drop)
        })
    }

    fn source_art(&mut self) -> Result {
        if self.game != Game::Le3 {
            self.skip(8)?;
            self.items(1)?;
            self.here()?;
        }
        Ok(())
    }

    fn state_event(&mut self) -> Result {
        let kind = self.r.i32()?;
        self.skip(4)?;
        match kind {
            // Bool, consequence, float, function, int, then a local's three.
            0 => self.skip(12),
            1 => self.skip(4),
            2 | 4 => self.skip(16),
            3 => {
                (0..3).try_for_each(|_| self.name().map(drop))?;
                self.skip(4)
            }
            5..=7 => {
                self.name()?;
                self.name()?;
                self.skip(12)
            }
            8 => {
                self.skip(20)?;
                self.items(4)
            }
            other => Err(format!("an event is of an unknown kind, {other}")),
        }
    }

    fn quest(&mut self) -> Result {
        self.skip(12)?;
        self.items(20)?;
        self.each(|b| {
            b.skip(16)?;
            b.items(4)?;
            b.name()?;
            b.string()
        })?;
        self.items(24)
    }

    fn gesture_prop(&mut self) -> Result {
        let second = self.game == Game::Le2;
        self.name()?;
        self.name()?;
        self.string()?;
        self.name()?;
        self.skip(36)?;
        self.each(|b| {
            b.name()?;
            b.name()?;
            if second {
                b.string()?;
            }
            b.skip(4)?;
            b.name()?;
            b.skip(36)?;
            if !second {
                b.string()?;
                b.string()?;
                b.skip(28)?;
                b.name()?;
                b.skip(24)?;
            }
            Ok(())
        })
    }

    fn material_resource(&mut self) -> Result {
        self.each(Self::string)?;
        self.each(|b| {
            b.object()?;
            b.skip(4)
        })?;
        self.skip(24)?;
        self.objects()?;
        self.skip(28)?;
        self.items(20)?;
        self.skip(4)
    }

    fn parameter_set(&mut self) -> Result {
        self.skip(16)?;
        for size in [24, 36, 21] {
            self.each(|b| {
                b.name()?;
                b.skip(size)
            })?;
        }
        Ok(())
    }

    fn color_buffer(&mut self) -> Result {
        self.skip(4)?;
        if self.r.u32()? > 0 {
            self.sized()
        } else {
            Ok(())
        }
    }

    fn static_mesh(&mut self) -> Result {
        self.skip(28)?;
        self.object()?;
        self.skip(24)?;
        self.sized()?;
        self.sized()?;
        self.skip(4)?;
        self.each(|b| {
            b.bulk()?;
            b.each(|b| {
                b.object()?;
                b.skip(32)?;
                b.items(8)?;
                b.skip(1)
            })?;
            b.skip(12)?;
            b.sized()?;
            b.skip(20)?;
            b.sized()?;
            b.color_buffer()?;
            b.skip(8)?;
            b.sized()?;
            b.skip(4)?;
            b.sized()?;
            b.sized()?;
            b.sized()?;
            b.items(1)
        })?;
        self.skip(24)?;
        self.string()?;
        self.skip(20)
    }

    fn skeletal_mesh(&mut self) -> Result {
        self.skip(28)?;
        self.objects()?;
        self.skip(24)?;
        self.each(|b| {
            b.name()?;
            b.skip(44)
        })?;
        self.skip(4)?;
        self.each(|b| {
            b.items(12)?;
            b.sized()?;
            b.items(2)?;
            b.items(2)?;
            b.items(1)?;
            b.each(|b| {
                b.skip(4)?;
                b.items(33)?;
                b.items(40)?;
                b.items(2)?;
                b.skip(12)
            })?;
            b.skip(8)?;
            b.items(16)?;
            b.items(1)?;
            b.bulk()?;
            b.skip(32)?;
            b.sized()?;
            match b.r.i32()? {
                0 => Ok(()),
                _ => Err("it has vertex influences".into()),
            }
        })?;
        self.each(|b| {
            b.name()?;
            b.skip(4)
        })?;
        self.each(|b| {
            b.skip(24)?;
            b.sized()?;
            b.sized()?;
            b.items(12)
        })?;
        self.each(Self::string)?;
        self.objects()
    }

    fn light_map(&mut self) -> Result {
        let kind = self.r.i32()?;
        if kind == 0 {
            return Ok(());
        }
        self.items(16)?;
        match kind {
            1 => {
                self.object()?;
                self.bulk()?;
                self.skip(36)?;
                self.bulk()
            }
            2 => {
                for _ in 0..3 {
                    self.object()?;
                    self.skip(12)?;
                }
                self.skip(16)
            }
            3 => {
                self.skip(4)?;
                self.bulk()?;
                self.skip(24)
            }
            4 | 6 => {
                for _ in 0..3 {
                    self.object()?;
                    self.skip(32)?;
                }
                self.skip(16)
            }
            5 => {
                self.skip(4)?;
                self.bulk()?;
                self.skip(12)
            }
            other => Err(format!("a light map is of an unknown kind, {other}")),
        }
    }

    fn shader_cache(&mut self, cache: &mut Cache) -> Result {
        self.skip(1)?;
        for _ in 0..2 {
            self.each(|b| {
                b.name()?;
                b.skip(4)
            })?;
        }
        for _ in 0..self.r.count()? {
            let start = self.r.at;
            self.name()?;
            let guid = self.r.array()?;
            let end_at = self.r.at;
            let end = self.jump()?;
            self.shader(end)?;
            self.r.at = end;
            cache.shaders.push(Shader {
                guid,
                end_at,
                at: start..end,
            });
        }
        cache.factories.start = self.r.at;
        self.each(|b| {
            b.name()?;
            b.skip(4)
        })?;
        cache.factories.end = self.r.at;
        for _ in 0..self.r.count()? {
            let start = self.r.at;
            self.parameter_set()?;
            let key = start..self.r.at;
            self.skip(8)?;
            let end_at = self.r.at;
            let end = self.jump()?;
            let mut shaders = Vec::new();
            self.shader_references(&mut shaders)?;
            self.each(|b| {
                b.shader_references(&mut shaders)?;
                b.name().map(drop)
            })?;
            self.skip(16)?;
            self.string()?;
            self.parameter_set()?;
            for _ in 0..6 {
                self.each(|b| b.uniform_expression(0))?;
            }
            self.skip(4)?;
            if self.r.at != end {
                return Err(format!("a shader map ends at {}, not at {end}", self.r.at));
            }
            cache.maps.push(ShaderMap {
                key,
                end_at,
                at: start..end,
                shaders,
            });
        }
        if self.game == Game::Le3 {
            self.skip(4)
        } else {
            Ok(())
        }
    }

    /// Four bytes that hold where the shader or the map they start ends.
    fn jump(&mut self) -> Result<usize> {
        let at = self.r.at;
        let place = self.r.count()?;
        let to = place
            .checked_sub(self.w.base)
            .filter(|&to| to > at && to <= self.r.bytes.len());
        let to = to.ok_or("a shader ends outside its cache")?;
        self.w.fields.push(Field {
            at,
            what: What::Offset(to),
        });
        Ok(to)
    }

    /// A shader, up to `end`. A vertex shader names the vertex factory it was
    /// made for, after some parameters of 6 bytes each.
    fn shader(&mut self, end: usize) -> Result {
        self.skip(1)?;
        let vertex = self.r.u8()? == 0;
        self.items(1)?;
        self.skip(20)?;
        self.name()?;
        self.skip(4)?;
        while vertex && self.r.at + 8 <= end {
            let raw = Reader::new(self.r.bytes, self.r.at).array::<8>()?;
            let [index, number] =
                [0, 4].map(|i| i32::from_le_bytes(raw[i..i + 4].try_into().unwrap()));
            if number == 0 && self.w.package.text(index).ends_with("VertexFactory") {
                self.name()?;
                break;
            }
            self.skip(6)?;
        }
        Ok(())
    }

    fn shader_references(&mut self, guids: &mut Vec<[u8; 16]>) -> Result {
        self.each(|b| {
            b.name()?;
            guids.push(b.r.array()?);
            b.name().map(drop)
        })
    }

    fn uniform_expression(&mut self, deep: u32) -> Result {
        if deep > 200 {
            return Err("a material's expression nests too deep".into());
        }
        let deep = deep + 1;
        let kind = self.name()?;
        let kind = kind
            .text
            .strip_prefix("FMaterialUniformExpression")
            .unwrap_or(&kind.text)
            .to_owned();
        match &*kind {
            "Time" | "RealTime" | "FractionOfEffectEnabled" => Ok(()),
            "Abs" | "Ceil" | "Floor" | "Frac" | "Periodic" | "SquareRoot" => {
                self.uniform_expression(deep)
            }
            "Sine" => {
                self.uniform_expression(deep)?;
                self.skip(4)
            }
            "FlipbookParameter" => self.skip(8),
            "Fmod" | "Max" | "Min" => {
                self.uniform_expression(deep)?;
                self.uniform_expression(deep)
            }
            "AppendVector" => {
                self.uniform_expression(deep)?;
                self.uniform_expression(deep)?;
                self.skip(4)
            }
            "FoldedMath" => {
                self.uniform_expression(deep)?;
                self.uniform_expression(deep)?;
                self.skip(1)
            }
            "Clamp" => (0..3).try_for_each(|_| self.uniform_expression(deep)),
            "Constant" => self.skip(17),
            "Texture" | "FlipBookTextureParameter" => self.skip(4),
            "TextureParameter" => {
                self.name()?;
                self.skip(4)
            }
            "ScalarParameter" => {
                self.name()?;
                self.skip(4)
            }
            "VectorParameter" => {
                self.name()?;
                self.skip(16)
            }
            other => Err(format!(
                "a material's expression is of an unknown kind, {other}"
            )),
        }
    }
}
