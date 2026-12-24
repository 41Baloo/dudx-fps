use super::{
    CameraMatrices, ShaderConstant, camera::CameraConstant, constant_table::ConstantTable,
};
use glam::Mat4;
use std::ops::Range;
use zerocopy::little_endian::F32;

/// The registers of a shader of the engine that depend on the camera. With them the draw thread
/// replaces the camera in the engine's own draws when it moves a frame on.
pub struct CameraRegisters {
    constants: Vec<(Range<u32>, CameraConstant)>,
    /// The registers of the draw's world matrix. `None` only if no constant needs it.
    world: Option<Range<usize>>,
}

impl CameraRegisters {
    /// Returns `None` if the camera cannot be replaced in this shader: a vertex shader has to read it
    /// in ways that we know, a pixel shader must not read it at all.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let table = ConstantTable::parse(bytes)?;
        let mut constants = vec![];
        let (mut world, mut needs_world) = (None, false);
        for (name, registers) in table.floats {
            if name.contains("View") || name.contains("view") || name.contains("Eye") {
                let constant = ShaderConstant::from_name(name, registers.clone())?.camera()?;
                constants.push((registers, constant));
                needs_world |= name.contains("World");
            } else if matches!(name, "World" | "g_World") && (3..=4).contains(&registers.len()) {
                world = Some(registers.start as usize..registers.end as usize);
            }
        }
        let reads_camera = !constants.is_empty();
        if table.is_pixel == reads_camera || needs_world && world.is_none() {
            return None;
        }
        Some(Self { constants, world })
    }

    /// Calls `set` for each constant that depends on the camera, with its first register and its values
    /// for the camera of `matrices`.
    ///
    /// `values` are all registers as the engine set them. Returns `None` if a result is not finite.
    /// What `set` got until then is not complete.
    pub fn write(
        &self,
        matrices: &CameraMatrices,
        values: &[[F32; 4]; 256],
        mut set: impl FnMut(u32, &[[f32; 4]]),
    ) -> Option<()> {
        let world = &values[self.world.clone().unwrap_or_default()];
        let world = || {
            let mut rows = Mat4::IDENTITY.to_cols_array_2d();
            for (row, value) in rows.iter_mut().zip(world) {
                *row = value.map(F32::get);
            }
            Mat4::from_cols_array_2d(&rows).transpose()
        };
        for (registers, constant) in &self.constants {
            let rows = &constant.rows(matrices, world)[..registers.len()];
            if !rows.iter().flatten().all(|value| value.is_finite()) {
                return None;
            }
            set(registers.start, rows);
        }
        Some(())
    }
}
