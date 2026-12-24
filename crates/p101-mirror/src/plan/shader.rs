use super::{FallbackReasons, ShaderConstant, constant_table::ConstantTable};
use p101_scene::stream::Blob;
use std::{ops::Range, sync::Arc};

/// A compiled shader whose constants are all known.
#[derive(Debug, PartialEq)]
pub struct Shader {
    pub code: Arc<Blob>,
    pub constants: Vec<ShaderConstant>,
    pub bone_registers: Option<Range<u32>>,
    /// The registers of the textures that it reads.
    pub(crate) samplers: Vec<u32>,
}

impl Shader {
    const REGISTERS_PER_BONE: usize = 3;

    /// Returns how many bones fit into its registers, or `None` if it draws no skins.
    pub fn max_bones(&self) -> Option<usize> {
        let registers = self.bone_registers.as_ref()?;
        Some(registers.len() / Self::REGISTERS_PER_BONE)
    }

    pub fn parse(code: Arc<Blob>) -> Result<Self, FallbackReasons> {
        let table = ConstantTable::parse(&code.bytes).ok_or(FallbackReasons::INVALID_SHADER)?;
        if table.has_preshader {
            return Err(FallbackReasons::PRESHADER);
        }
        if table.has_other_constants {
            return Err(FallbackReasons::UNKNOWN_SHADER_CONSTANT);
        }
        let mut constants = vec![];
        let mut bone_registers = None;
        for (name, registers) in table.floats {
            if name == "g_SkinBoneMatrix3" && !table.is_pixel {
                bone_registers = Some(registers);
            } else {
                constants.push(
                    ShaderConstant::from_name(name, registers)
                        .ok_or(FallbackReasons::UNKNOWN_SHADER_CONSTANT)?,
                );
            }
        }
        Ok(Self {
            constants,
            bone_registers,
            samplers: table.samplers,
            code,
        })
    }
}
