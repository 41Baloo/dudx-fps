use super::{pipeline_state::GpuPipelineState, resource::Resource};
use crate::{
    commands::{Command, DrawIndexedPrimitive, SetIndices, SetStreamSource, SetVertexDeclaration},
    plan_renderer::DrawEncoder,
};
use p101_mirror::plan::{PlannedDraw, SkinMatrix};
use p101_scene::stream::{NodeId, Primitive};
use std::range::Range;
use windows::Win32::Graphics::Direct3D9::{D3DPT_TRIANGLELIST, D3DPT_TRIANGLESTRIP};

/// What a [`GpuMesh`] is made from: a version of a mesh, for a shader with room for so many bones.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeshKey {
    pub mesh: NodeId,
    pub geometry_version: u64,
    pub max_bones: usize,
}

/// A mesh on the device and the commands that draw it.
pub struct GpuMesh {
    draw_calls: Vec<DrawCall>,
    declaration: SetVertexDeclaration,
    vertices: SetStreamSource,
    indices: SetIndices,
    /// Keeps the objects that the commands name.
    _resources: MeshResources,
}

/// The objects that a mesh is drawn from. Several meshes may share them.
#[derive(Clone)]
pub struct MeshResources {
    pub declaration: Resource,
    pub vertices: Resource,
    pub indices: Resource,
}

/// A draw call for one submesh or several, and the bones of the mesh that it needs.
pub struct DrawCall {
    pub bones: Range<usize>,
    pub command: DrawIndexedPrimitive,
}

/// Returns Direct3D's number of a kind of primitive.
pub fn primitive_type(primitive: Primitive) -> u32 {
    let primitive_type = match primitive {
        Primitive::TriangleList => D3DPT_TRIANGLELIST,
        Primitive::TriangleStrip => D3DPT_TRIANGLESTRIP,
    };
    primitive_type.0 as u32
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

    /// Encodes the draw calls, each with its bones. [`bind`](GpuPipelineState::bind) and
    /// [`bind_constants`](GpuPipelineState::bind_constants) must come first.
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
