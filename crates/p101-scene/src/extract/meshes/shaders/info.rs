use crate::{
    extract::{
        fallback::MeshFallback,
        meshes::watched_reader::{ReadAt, WatchedReader},
        names::ShortName,
    },
    stream::{AttributeName, Blob, CullMode, ShaderAttribute},
};
use arrayvec::ArrayVec;
use p101_engine::abi::{
    Name,
    mesh::{
        ConstantEntry, ConstantMap, D3dTextureStage, Program, SamplerGroup, Shader, StageMap,
        StateEntry, StateGroup,
    },
};
use std::sync::Arc;

/// What a shader says about one texture stage.
pub(in crate::extract::meshes) struct StageInfo {
    pub number: u32,
    /// `None` for a kind of map that the engine does not know. It leaves such a stage empty.
    pub map: Option<StageMap>,
    pub sampler: ShaderSampler,
}

/// The sampler states that a shader sets for a stage, in Direct3D's numbers. `None` for one that comes from
/// the map of each mesh.
#[derive(Default)]
pub(in crate::extract::meshes) struct ShaderSampler {
    pub address_u: Option<u32>,
    pub address_v: Option<u32>,
    pub magnify: Option<u32>,
    pub minify: Option<u32>,
    pub mip: Option<u32>,
}

/// A value that the shader takes from the extra data of each mesh.
#[derive(Clone, Copy)]
pub(in crate::extract::meshes) struct WantedAttribute {
    pub interned_name: *mut Name,
    /// For a mesh without this extra data.
    pub default: ShaderAttribute,
}

/// What we read of one of the engine's shaders, the same for every mesh that uses it.
pub(in crate::extract::meshes) struct ShaderInfo {
    pub address: *mut Shader,
    /// The vertex shader, then the pixel shader.
    pub programs: [Arc<Blob>; 2],
    pub takes_bones_as_colors: bool,
    /// `None` if the culling mode of the mesh counts.
    pub culling: Option<CullMode>,
    pub attributes: ArrayVec<WantedAttribute, { Self::MAX_ATTRIBUTES }>,
    pub stages: ArrayVec<StageInfo, { Self::MAX_STAGES }>,
}

impl ShaderInfo {
    pub const MAX_STAGES: usize = 16;
    pub const MAX_ATTRIBUTES: usize = 16;
    const MAX_PROGRAM_BYTES: u32 = 16 << 10;

    /// Reads a shader of the engine, whether it was loaded from a file or generated. Only one from a file
    /// has attributes and sampler states of its own.
    pub fn read(
        reader: &mut WatchedReader<'_>,
        address: *mut Shader,
    ) -> Result<Self, MeshFallback> {
        let class = reader.read_class_name(address)?;
        let is_from_file = match class.as_bytes() {
            b"NiDX9FragmentShader" => false,
            b"NiBinaryShader" => true,
            _ => return Err(MeshFallback::UnknownShader(class)),
        };
        let shader = reader.read(address)?;
        if shader.applies_properties == 0 {
            return Err(MeshFallback::IgnoredProperties);
        }
        if shader.pass_count != 1 {
            return Err(MeshFallback::MultiplePasses);
        }
        let culling = Self::read_culling(reader, shader.states)?;
        let pass = reader.read(shader.passes)?;
        let pass = reader.read(pass)?;
        if Self::read_culling(reader, pass.states)?.is_some() {
            return Err(MeshFallback::UnsupportedShaderStates);
        }
        let stage_count = usize::from(pass.stage_count);
        if stage_count > Self::MAX_STAGES {
            return Err(MeshFallback::TooManyTextureStages);
        }
        if stage_count > pass.consecutive_stages as usize {
            return Err(MeshFallback::GapInTextureStages);
        }
        let mut stages = ArrayVec::new();
        for index in 0..stage_count {
            let stage = pass.stages.wrapping_add(index);
            stages.push(Self::read_stage(reader, stage, is_from_file)?);
        }
        let mut attributes = ArrayVec::new();
        if is_from_file {
            for constants in [pass.vertex_constants, pass.pixel_constants] {
                Self::read_attributes(reader, constants, &mut attributes)?;
            }
        }
        Ok(Self {
            address,
            programs: Self::read_programs(reader, [pass.vertex_program, pass.pixel_program])?,
            takes_bones_as_colors: shader.takes_bones_as_colors != 0,
            culling,
            attributes,
            stages,
        })
    }

    fn read_programs(
        reader: &mut WatchedReader<'_>,
        programs: [*mut Program; 2],
    ) -> Result<[Arc<Blob>; 2], MeshFallback> {
        reader.bytes.clear();
        let mut first_size = 0;
        for program in programs {
            let program = reader.read(program)?;
            if !(1..=Self::MAX_PROGRAM_BYTES).contains(&program.code_bytes) {
                return Err(MeshFallback::UnsupportedProgramSize);
            }
            first_size = reader.bytes.len();
            let size = program.code_bytes as usize;
            reader.game.read_to_vec(program.code, size, reader.bytes)?;
        }
        let (first, second) = reader.bytes.split_at(first_size);
        Ok([first, second].map(|code| Blob::new(code.to_vec())))
    }

    /// Returns the culling mode that the state group sets, if any. Fails if it sets any other render
    /// state.
    fn read_culling(
        reader: &mut WatchedReader<'_>,
        group: *mut StateGroup,
    ) -> Result<Option<CullMode>, MeshFallback> {
        if group.is_null() {
            return Ok(None);
        }
        let group = reader.read(group)?;
        let mut culling = None;
        let entries = [group.states, group.temporary_states];
        for entry in entries.into_iter().filter(|entry| !entry.is_null()) {
            let entry = reader.read(entry)?;
            if entry.state != StateEntry::CULLING || !entry.next.is_null() {
                return Err(MeshFallback::UnsupportedShaderStates);
            }
            let mode = CullMode::from_number(entry.value);
            culling = Some(mode.ok_or(MeshFallback::UnsupportedCulling(entry.value))?);
        }
        Ok(culling)
    }

    /// Adds the attributes among the constants of a program.
    fn read_attributes(
        reader: &mut WatchedReader<'_>,
        constants: *mut ConstantMap,
        attributes: &mut ArrayVec<WantedAttribute, { Self::MAX_ATTRIBUTES }>,
    ) -> Result<(), MeshFallback> {
        if constants.is_null() {
            return Ok(());
        }
        let constants = reader.read(constants)?;
        for index in 0..usize::from(constants.entry_count) {
            let entry = reader.read(constants.entries.wrapping_add(index))?;
            if entry.is_null() {
                continue;
            }
            let entry = reader.read(entry)?;
            let is_known = attributes
                .iter()
                .any(|other| other.interned_name == entry.name);
            if entry.source() != ConstantEntry::ATTRIBUTE || is_known {
                continue;
            }
            if !entry.is_float() {
                return Err(MeshFallback::UnsupportedShaderAttribute);
            }
            let name = ShortName::read(reader.game, entry.name)?;
            let name = name.and_then(|name| AttributeName::new(name.as_bytes()));
            let attribute = WantedAttribute {
                interned_name: entry.name,
                default: ShaderAttribute {
                    name: name.ok_or(MeshFallback::UnsupportedShaderAttribute)?,
                    value: reader.read(entry.default)?,
                },
            };
            let pushed = attributes.try_push(attribute);
            pushed.map_err(|_| MeshFallback::TooManyShaderAttributes)?;
        }
        Ok(())
    }

    fn read_stage(
        reader: &mut WatchedReader<'_>,
        address: *mut *mut D3dTextureStage,
        is_from_file: bool,
    ) -> Result<StageInfo, MeshFallback> {
        let stage = reader.read(address)?;
        let stage = reader.read(stage)?;
        if stage.number >= Self::MAX_STAGES as u32 {
            return Err(MeshFallback::TooManyTextureStages);
        }
        let map = stage.map();
        if stage.effect != 0 && map.is_none() {
            return Err(MeshFallback::UnsupportedTextureEffect(stage.effect));
        }
        if stage.is_transformed != 0 {
            return Err(MeshFallback::TransformedStage);
        }
        let sampler = if is_from_file {
            ShaderSampler::read(reader, stage.samplers)?
        } else {
            ShaderSampler::default()
        };
        Ok(StageInfo {
            number: stage.number,
            map,
            sampler,
        })
    }
}

impl ShaderSampler {
    /// Reads the sampler states of a stage. The value of one that comes from the map is not watched,
    /// because the engine leaves there what the last mesh had.
    fn read(
        reader: &mut WatchedReader<'_>,
        group: *mut SamplerGroup,
    ) -> Result<Self, MeshFallback> {
        if group.is_null() {
            return Err(MeshFallback::UnsupportedSamplerState);
        }
        let states = &ReadAt {
            address: group,
            value: reader.game.read(group)?,
        };
        let mut read = |number: usize| {
            if reader.watch_field(states, |it| &it.is_from_map[number])? != 0 {
                return Ok(None);
            }
            if reader.watch_field(states, |it| &it.is_temporary[number])? != 0 {
                let value = reader.watch_field(states, |it| &it.temporary[number])?;
                return Ok(Some(value));
            }
            if reader.watch_field(states, |it| &it.is_set[number])? != 0 {
                let value = reader.watch_field(states, |it| &it.values[number])?;
                return Ok(Some(value));
            }
            Err(MeshFallback::UnsupportedSamplerState)
        };
        Ok(Self {
            address_u: read(SamplerGroup::ADDRESS_U)?,
            address_v: read(SamplerGroup::ADDRESS_V)?,
            magnify: read(SamplerGroup::MAGNIFY)?,
            minify: read(SamplerGroup::MINIFY)?,
            mip: read(SamplerGroup::MIP)?,
        })
    }
}
