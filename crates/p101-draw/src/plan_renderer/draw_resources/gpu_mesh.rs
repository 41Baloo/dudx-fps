use super::{pipeline_state::GpuPipelineState, resource::Resource};
use crate::{
    commands::{Command, DrawIndexedPrimitive, SetIndices, SetStreamSource, SetVertexDeclaration},
    plan_renderer::DrawEncoder,
};
use p101_mirror::plan::{PlannedDraw, SkinMatrix};
use p101_scene::stream::NodeId;
use std::range::Range;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeshKey {
    pub mesh: NodeId,
    pub geometry_version: u64,
    pub max_bones: usize,
}

pub struct GpuMesh {
    draw_calls: Vec<DrawCall>,
    declaration: SetVertexDeclaration,
    vertices: SetStreamSource,
    indices: SetIndices,
    _resources: MeshResources,
}

#[derive(Clone)]
pub struct MeshResources {
    pub declaration: Resource,
    pub vertices: Resource,
    pub indices: Resource,
}

pub struct DrawCall {
    pub bones: Range<usize>,
    pub command: DrawIndexedPrimitive,
}

impl MeshKey {
    pub fn new(draw: &PlannedDraw<'_>, pipeline_state: &GpuPipelineState) -> Self {
        Self {
            mesh: draw.mesh,
            geometry_version: draw.geometry().version,
            max_bones: pipeline_state.max_bones,
        }
    }
}

impl GpuMesh {
    pub fn new(stride: usize, draw_calls: Vec<DrawCall>, resources: MeshResources) -> Self {
        Self {
            draw_calls,
            declaration: SetVertexDeclaration {
                declaration: resources.declaration.address(),
            },
            vertices: SetStreamSource {
                stream: 0,
                buffer: resources.vertices.address(),
                offset: 0,
                stride: stride as u32,
            },
            indices: SetIndices {
                buffer: resources.indices.address(),
            },
            _resources: resources,
        }
    }

    /// The pipeline state's `bind` and `bind_constants` must come first.
    pub fn draw(
        &self,
        pipeline_state: &GpuPipelineState,
        bones: &[SkinMatrix],
        encoder: &mut DrawEncoder,
    ) {
        encoder.set(&Command::SetVertexDeclaration(&self.declaration));
        encoder.set(&Command::SetStreamSource(&self.vertices));
        encoder.set(&Command::SetIndices(&self.indices));
        for draw_call in &self.draw_calls {
            pipeline_state.bind_bones(&bones[draw_call.bones], encoder);
            encoder.draw(&draw_call.command);
        }
    }
}
