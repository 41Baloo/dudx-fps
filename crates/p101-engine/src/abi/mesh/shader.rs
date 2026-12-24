use super::TexturingProperty;
use crate::abi::{Name, structs::structs};

structs! {
    Shader {
        /// Whether the properties of the mesh become render states.
        0x80 pub applies_properties: u8,
        0x82 pub takes_bones_as_colors: u8,
        0x88 pub states: *mut StateGroup,
        0xa4 pub pass_count: u32,
        0xb8 pub passes: *mut *mut Pass,
    }

    Pass {
        /// The number of stages before the first gap.
        0x24 pub consecutive_stages: u32,
        0x38 pub stages: *mut *mut D3dTextureStage,
        0x42 pub stage_count: u16,
        0x48 pub states: *mut StateGroup,
        0x50 pub pixel_constants: *mut ConstantMap,
        0x70 pub pixel_program: *mut Program,
        0x78 pub vertex_constants: *mut ConstantMap,
        0x98 pub vertex_program: *mut Program,
    }

    Program {
        0x28 pub code_bytes: u32,
        0x30 pub code: *mut u8,
    }

    /// The render states that a shader or a pass sets, in two lists. Later the engine puts back the
    /// old values of the `temporary_states`, but not of the `states`.
    StateGroup {
        0x08 pub states: *mut StateEntry,
        0x18 pub temporary_states: *mut StateEntry,
    }

    /// A render state and its value, both with Direct3D's numbers.
    StateEntry {
        0x00 pub state: u32,
        0x04 pub value: u32,
        0x08 pub next: *mut StateEntry,
    }

    ConstantMap {
        0x38 pub entries: *mut *mut ConstantEntry,
        0x42 pub entry_count: u16,
    }

    ConstantEntry {
        0x10 pub name: *mut Name,
        0x1c pub flags: u32,
        0x40 pub default: *mut f32,
    }

    D3dTextureStage {
        0x10 pub number: u32,
        /// The kind of the map in the bits 20 to 27, and its number in the low 16. [`Self::map`] reads
        /// it.
        0x20 pub map_selector: u32,
        0x28 pub samplers: *mut SamplerGroup,
        /// Zero, or an effect map that the stage uses instead, its kind in the high byte.
        0x80 pub effect: u16,
        0x82 pub is_transformed: u8,
    }

    /// The sampler states that a texture stage sets, by number. Later the engine puts back the old
    /// values of the `temporary` ones, but not of the `values`.
    SamplerGroup {
        0x16c pub temporary: [u32; 14],
        0x1a4 pub is_temporary: [u8; 14],
        0x1bc pub values: [u32; 14],
        0x1f4 pub is_set: [u8; 14],
        /// Marks the states that come from the texture's map instead.
        0x208 pub is_from_map: [u8; 14],
    }
}

impl StateEntry {
    /// `D3DRS_CULLMODE`.
    pub const CULLING: u32 = 22;
}

impl ConstantEntry {
    /// The value comes from the mesh's extra data with the name of the entry, or else from
    /// `default`.
    pub const ATTRIBUTE: u32 = 3;
    const FLOAT: u32 = 4;

    /// Returns where the value comes from, such as [`Self::ATTRIBUTE`].
    pub fn source(&self) -> u32 {
        self.flags >> 28
    }

    pub fn is_float(&self) -> bool {
        self.flags & 0xff == Self::FLOAT
    }
}

/// Where a texture stage gets its texture from: a map of the [`TexturingProperty`] or of its
/// [`ShaderMaps`], by index, or the environment map.
#[derive(Clone, Copy, Debug)]
pub enum StageMap {
    Common(usize),
    Shader(usize),
    Environment,
}

impl D3dTextureStage {
    const ENVIRONMENT_MAP: u16 = 8;

    /// Returns where the stage gets its texture from, or `None` if that is an effect other than the
    /// environment map, or a kind of map that the engine does not know.
    pub fn map(&self) -> Option<StageMap> {
        if self.effect != 0 {
            let is_environment = self.effect >> 8 == Self::ENVIRONMENT_MAP;
            return is_environment.then_some(StageMap::Environment);
        }
        let number = usize::from(self.map_selector as u16);
        match self.map_selector >> 20 & 0xff {
            kind @ 0x02..=0x09 => Some(StageMap::Common(kind as usize - 2)),
            0x10..=0x1f => Some(StageMap::Common(TexturingProperty::FIXED_MAPS + number)),
            0x20..=0x2f => Some(StageMap::Shader(number)),
            _ => None,
        }
    }
}

/// The sampler states that we can draw with, as indices into the arrays. They are numbered like
/// `D3DSAMPLERSTATETYPE`, but from zero.
impl SamplerGroup {
    pub const ADDRESS_U: usize = 0;
    pub const ADDRESS_V: usize = 1;
    pub const MAGNIFY: usize = 4;
    pub const MINIFY: usize = 5;
    pub const MIP: usize = 6;
}
