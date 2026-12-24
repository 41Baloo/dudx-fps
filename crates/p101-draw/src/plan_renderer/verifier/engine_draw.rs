use super::mismatch::{Mismatch, Primitives};
use crate::{
    Marker,
    commands::{Command, DrawIndexedPrimitive, DrawState, F32, SetRenderState},
    interleaver::{DeviceObjects, Interleaver},
    plan_renderer::draw_resources::{GpuPipelineState, primitive_type, quad_buffers::QuadBuffers},
};
use p101_mirror::plan::{PipelineState, PlannedDraw, Quantity, SkinMatrix};
use p101_scene::{stream::TextureStage, world_split::DrawId};
use windows::Win32::Graphics::Direct3D9::{D3DRS_FOGEND, D3DRS_FOGSTART};

/// A draw call of the engine that is about to be played, and what it reads.
pub struct EngineDraw<'d> {
    pub id: DrawId,
    /// `None` for a draw without indices, which no plan has.
    call: Option<&'d DrawIndexedPrimitive>,
    draw_state: &'d DrawState,
    objects: &'d DeviceObjects,
    /// The depth by which the engine sorts it: `None` for an opaque draw, infinite if the depth is
    /// unknown.
    depth: Option<f32>,
}

impl<'d> EngineDraw<'d> {
    /// Returns the draw of a mesh that the scene knows, or `None` if the command is something else.
    pub fn new(
        marker: Option<Marker>,
        command: &'d Command<'_>,
        interleaver: &'d Interleaver,
    ) -> Option<Self> {
        let Some(Marker::GameDraw {
            id: Some(id),
            depth,
        }) = marker
        else {
            return None;
        };
        let call = match *command {
            Command::DrawIndexedPrimitive(call) => Some(call),
            Command::DrawPrimitive(_) => None,
            _ => return None,
        };
        Some(Self {
            id,
            call,
            draw_state: &interleaver.game_state().draw_state,
            objects: &interleaver.objects,
            depth,
        })
    }

    /// Returns the calls that the engine makes for a mesh, with their bones: one for each submesh
    /// that is not empty, or one for all particle quads.
    pub fn expected_calls<'a>(
        draw: &PlannedDraw<'a>,
    ) -> impl Iterator<Item = (Primitives, &'a [SkinMatrix])> {
        let primitive = draw.geometry().primitive;
        let submeshes = draw.submeshes();
        let submeshes =
            submeshes.map(move |(submesh, bones)| (primitive, submesh.primitive_count, bones));
        let quads = draw.quads();
        let quads = quads.map(|quads| (QuadBuffers::PRIMITIVE, 2 * quads.len() as u32, &[][..]));
        let calls = submeshes.chain(quads).filter(|(_, count, _)| *count > 0);
        calls.map(|(primitive, count, bones)| {
            let primitives = Primitives {
                primitive_type: primitive_type(primitive),
                count,
            };
            (primitives, bones)
        })
    }

    /// Compares the call with ours. The engine has made `previous_call_count` calls for the same
    /// draw before. Only the first is compared in full, because the later ones change nothing but
    /// the bones. One call too many passes here, and
    /// [`Verifier::take_outcome`](super::Verifier::take_outcome) finds it.
    pub fn compare(
        &self,
        draw: &PlannedDraw<'_>,
        pipeline_state: &GpuPipelineState,
        previous_call_count: usize,
    ) -> Result<(), Mismatch> {
        let call = self.call.ok_or(Mismatch::Unplanned)?;
        let Some((ours, bones)) = Self::expected_calls(draw).nth(previous_call_count) else {
            return Ok(());
        };
        let engine = Primitives {
            primitive_type: call.primitive_type,
            count: call.primitive_count,
        };
        if engine != ours {
            return Err(Mismatch::Primitives { engine, ours });
        }
        if previous_call_count == 0 {
            self.compare_shaders(&pipeline_state.source)?;
            self.compare_render_states(pipeline_state, draw)?;
            self.compare_sampler_states(pipeline_state)?;
            self.compare_constants(pipeline_state, draw)?;
            self.compare_textures(&pipeline_state.source)?;
            self.compare_depth(draw.depth)?;
        }
        self.compare_bones(pipeline_state, bones)
    }

    fn compare_shaders(&self, source: &PipelineState) -> Result<(), Mismatch> {
        let vertex = self.draw_state.vertex_shader.shader;
        let pixel = self.draw_state.pixel_shader.shader;
        for (engine, ours, mismatch) in [
            (vertex, &source.vertex_shader, Mismatch::VertexShader),
            (pixel, &source.pixel_shader, Mismatch::PixelShader),
        ] {
            let is_same = |engine: Vec<u8>| ours.code.bytes.starts_with(&engine);
            if !self.objects.shader_code(engine).is_some_and(is_same) {
                return Err(mismatch);
            }
        }
        Ok(())
    }

    fn compare_render_states(
        &self,
        pipeline_state: &GpuPipelineState,
        draw: &PlannedDraw<'_>,
    ) -> Result<(), Mismatch> {
        for ours in pipeline_state.render_states(draw) {
            let engine = self.draw_state.render_states[ours.state as usize];
            if !is_same_render_state(engine, ours) {
                return Err(Mismatch::RenderState { engine, ours });
            }
        }
        Ok(())
    }

    fn compare_sampler_states(&self, pipeline_state: &GpuPipelineState) -> Result<(), Mismatch> {
        for &ours in &pipeline_state.sampler_states {
            let [sampler, state] = [ours.sampler, ours.state].map(|index| index as usize);
            let engine = self.draw_state.sampler_states[sampler][state];
            if engine.value != ours.value {
                return Err(Mismatch::SamplerState { engine, ours });
            }
        }
        Ok(())
    }

    fn compare_textures(&self, source: &PipelineState) -> Result<(), Mismatch> {
        for &TextureStage { stage, texture, .. } in &source.textures {
            let engine = self.draw_state.textures[stage as usize].texture;
            if engine.addr() as u64 != texture {
                return Err(Mismatch::Texture { stage });
            }
        }
        Ok(())
    }

    /// Compares the sort depths, allowing for the rounding of large ones.
    fn compare_depth(&self, ours: Option<f32>) -> Result<(), Mismatch> {
        let engine = self.depth;
        let is_same = match (engine, ours) {
            (Some(engine), Some(ours)) => {
                ours.is_finite() && (engine - ours).abs() <= 0.1 + ours.abs() * f32::EPSILON
            }
            _ => engine == ours,
        };
        if !is_same {
            return Err(Mismatch::Depth { engine, ours });
        }
        Ok(())
    }

    fn compare_constants(
        &self,
        pipeline_state: &GpuPipelineState,
        draw: &PlannedDraw<'_>,
    ) -> Result<(), Mismatch> {
        for (shader_stage, constant) in &pipeline_state.constants {
            let registers = self.draw_state.constants(*shader_stage).iter();
            let engine = registers.skip(constant.registers.start as usize);
            let ours = draw.constant_values(constant);
            let quantity = |register, component| constant.quantity(register, component);
            if let Some((register, engine, ours)) = find_difference(engine, ours, quantity) {
                return Err(Mismatch::Constant {
                    register,
                    constant: constant.clone(),
                    engine,
                    ours,
                });
            }
        }
        Ok(())
    }

    fn compare_bones(
        &self,
        pipeline_state: &GpuPipelineState,
        bones: &[SkinMatrix],
    ) -> Result<(), Mismatch> {
        let registers = self.draw_state.vertex_shader_constants.iter();
        let engine = registers.skip(pipeline_state.first_bone_register);
        let ours = bones.as_flattened().iter().copied();
        let quantity = |_, component| match component {
            3 => Quantity::Position,
            _ => Quantity::Rotation,
        };
        match find_difference(engine, ours, quantity) {
            Some((register, engine, ours)) => Err(Mismatch::Bones {
                register,
                engine,
                ours,
            }),
            None => Ok(()),
        }
    }
}

/// Returns the first register that differs, with the engine's values and ours, or `None` if all are
/// near enough. `quantity` takes the register and one of its four components.
fn find_difference<'e>(
    engine: impl Iterator<Item = &'e [F32; 4]>,
    ours: impl IntoIterator<Item = [f32; 4]>,
    quantity: impl Fn(usize, usize) -> Quantity,
) -> Option<(usize, [f32; 4], [f32; 4])> {
    let engine = engine.map(|register| register.map(F32::get));
    let mut registers = engine.zip(ours).enumerate();
    registers.find_map(|(register, (engine, ours))| {
        let is_same = (0..4).all(|component| {
            let quantity = quantity(register, component);
            is_near(engine[component], ours[component], quantity)
        });
        (!is_same).then_some((register, engine, ours))
    })
}

fn is_near(engine: f32, ours: f32, quantity: Quantity) -> bool {
    let tolerance = match quantity {
        Quantity::Rotation => 0.001,
        Quantity::Position | Quantity::Time => 0.1,
        Quantity::Amount => 0.02 * ours.abs() + f32::EPSILON,
    };
    engine == ours || ours.is_finite() && (engine - ours).abs() <= tolerance
}

fn is_same_render_state(engine: SetRenderState, ours: SetRenderState) -> bool {
    let float_states = [D3DRS_FOGSTART, D3DRS_FOGEND].map(|state| state.0 as u32);
    let [engine_float, our_float] = [engine, ours].map(|set| f32::from_bits(set.value));
    engine.value == ours.value
        || float_states.contains(&{ ours.state })
            && is_near(engine_float, our_float, Quantity::Amount)
}
