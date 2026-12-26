use crate::{
    commands::{Command, DrawState, Encode, ObjectAddress, SetVertexShaderConstantF},
    draw_thread::command_buffer::{CommandBuffer, DrawMarker},
    interleaver::{DeviceObjects, Interleaver},
};
use hashbrown::HashMap;
use p101_mirror::plan::{CameraMatrices, CameraRegisters, FramePlan};
use zerocopy::transmute_ref;

#[derive(Default)]
pub(super) struct CameraDrawEncoder {
    /// `None` if the shader's code does not tell them.
    registers: HashMap<ObjectAddress, Option<CameraRegisters>>,
}

impl CameraDrawEncoder {
    pub fn remove_object(&mut self, object: ObjectAddress) {
        self.registers.remove(&object);
    }

    /// `None` if a draw cannot follow the moving camera or `BlendedEnd` is missing.
    pub fn encode(
        &mut self,
        commands: &CommandBuffer,
        interleaver: &Interleaver,
        plan: &FramePlan,
        moved_plan: &FramePlan,
    ) -> Option<Vec<Vec<u8>>> {
        let (camera, moved_camera) = (plan.camera(), moved_plan.camera());
        let mut draw_cameras = HashMap::new();
        for (marker, _) in commands.commands_by_marker() {
            if let Some(DrawMarker::GameDraw { id: Some(id), .. }) = marker {
                draw_cameras.insert(id, moved_camera);
            }
        }
        for (draw, moved) in plan.draws().zip(moved_plan.draws()) {
            if let Some(draw_camera) = draw_cameras.get_mut(&draw.id) {
                draw_camera.world.translation -= moved.world.translation - draw.world.translation;
            }
        }
        let camera_moves = moved_camera != camera;
        if !camera_moves && draw_cameras.values().all(|it| *it == camera) {
            return Some(vec![]);
        }
        let mut sky_camera = moved_camera;
        sky_camera.world.translation = camera.world.translation;
        let mut state = interleaver.start_state().draw_state.clone();
        let objects = &interleaver.objects;
        let mut draws = vec![];
        for (marker, calls) in commands.commands_by_marker() {
            let draw_camera = match marker {
                None => camera,
                Some(DrawMarker::ViewBegin) => sky_camera,
                Some(DrawMarker::GameDraw { id: None, .. }) => moved_camera,
                Some(DrawMarker::GameDraw { id: Some(id), .. }) => draw_cameras[&id],
                Some(DrawMarker::BlendedEnd) => return Some(draws),
            };
            let view = (draw_camera != camera).then(|| CameraMatrices::new(&draw_camera));
            for command in calls {
                state.apply(&command);
                if marker.is_none() || !command.is_draw() {
                    continue;
                }
                match view.and_then(|view| self.encode_draw(&command, &state, objects, &view)) {
                    Some(draw) => draws.push(draw),
                    None if view.is_some() && camera_moves => return None,
                    None => {
                        let mut copy = vec![];
                        command.write(&mut copy);
                        draws.push(copy);
                    }
                }
            }
        }
        None
    }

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
