use crate::{
    commands::{Command, DrawState, Encode, ObjectAddress, SetVertexShaderConstantF},
    draw_thread::command_buffer::{CommandBuffer, Marker},
    interleaver::{DeviceObjects, Interleaver},
};
use hashbrown::HashMap;
use p101_mirror::plan::{CameraMatrices, CameraRegisters, FramePlan};
use zerocopy::transmute_ref;

/// Encodes the engine's draws of the world's view for another camera.
#[derive(Default)]
pub(super) struct CameraDrawEncoder {
    /// The registers in which a shader keeps the camera. `None` if its code does not tell them.
    registers: HashMap<ObjectAddress, Option<CameraRegisters>>,
}

impl CameraDrawEncoder {
    pub fn remove_object(&mut self, object: ObjectAddress) {
        self.registers.remove(&object);
    }

    /// Returns for each of the engine's draws in the world's view the calls that draw it with the
    /// camera of `moved_plan`, or `None` if one of them cannot be drawn so. Plays nothing.
    ///
    /// The sky keeps its distance from the camera, so it only takes the rotation of the moved one.
    pub fn encode(
        &mut self,
        commands: &CommandBuffer,
        interleaver: &Interleaver,
        plan: &FramePlan,
        moved_plan: &FramePlan,
    ) -> Option<Vec<Vec<u8>>> {
        let mut state = interleaver.start_state().draw_state.clone();
        let objects = &interleaver.objects;
        let mut sky_camera = moved_plan.camera();
        sky_camera.world.translation = plan.camera().world.translation;
        let sky_view = CameraMatrices::new(&sky_camera);
        let mut draws = vec![];
        for (marker, calls) in commands.commands_by_marker() {
            let view = match marker {
                None => None,
                Some(Marker::ViewBegin) => Some(&sky_view),
                Some(Marker::GameDraw { .. }) => Some(&moved_plan.matrices),
                Some(Marker::BlendedEnd) => return Some(draws),
            };
            for command in calls {
                state.apply(&command);
                if let Some(view) = view
                    && command.is_draw()
                {
                    draws.push(self.encode_draw(&command, &state, objects, view)?);
                }
            }
        }
        None
    }

    /// Returns the calls of one draw: the camera's registers, the draw, and the registers as they were.
    fn encode_draw(
        &mut self,
        draw: &Command<'_>,
        state: &DrawState,
        objects: &DeviceObjects,
        view: &CameraMatrices,
    ) -> Option<Vec<u8>> {
        self.find_registers(state.pixel_shader.shader, objects)?;
        let registers = self.find_registers(state.vertex_shader.shader, objects)?;
        let constants = &state.vertex_shader_constants;
        let (mut calls, mut restore) = (Vec::with_capacity(256), Vec::with_capacity(128));
        registers.write(view, constants, |first, values| {
            let set = SetVertexShaderConstantF { start: first };
            set.write(transmute_ref!(values), &mut calls);
            let old = &constants[first as usize..][..values.len()];
            set.write(old, &mut restore);
        })?;
        draw.write(&mut calls);
        calls.extend(restore);
        Some(calls)
    }

    fn find_registers(
        &mut self,
        shader: ObjectAddress,
        objects: &DeviceObjects,
    ) -> Option<&CameraRegisters> {
        let parse = || CameraRegisters::parse(&objects.shader_code(shader)?);
        let registers = self.registers.entry(shader).or_insert_with(parse);
        registers.as_ref()
    }
}
