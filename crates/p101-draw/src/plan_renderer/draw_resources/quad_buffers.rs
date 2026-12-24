use super::{
    gpu_mesh::{DrawCall, GpuMesh, MeshKey, MeshResources, primitive_type},
    resource::Resource,
    slot_table::SlotTable,
};
use crate::{SharedDevice, commands::DrawIndexedPrimitive, plan_renderer::DrawFallback};
use p101_mirror::plan::QuadVertex;
use p101_scene::stream::{Primitive, Semantic, VertexElement, VertexFormat};
use std::mem::offset_of;
use windows::Win32::Graphics::Direct3D9::{
    D3DLOCK_DISCARD, D3DUSAGE_DYNAMIC, IDirect3DVertexBuffer9,
};
use zerocopy::IntoBytes;

/// The particle quads of a plan and the buffers that they are drawn from.
#[derive(Default)]
pub struct QuadBuffers {
    quads: Vec<[QuadVertex; 4]>,
    /// The meshes that `quads` belong to.
    meshes: Vec<(MeshKey, DrawCall)>,
    /// Created with the first quads.
    resources: Option<MeshResources>,
}

impl QuadBuffers {
    /// Each quad is two triangles of a list.
    pub const PRIMITIVE: Primitive = Primitive::TriangleList;
    /// The most that 16-bit indices can reach.
    pub const MAX_QUADS: usize = 1 << 14;

    /// Adds the quads of a mesh to the next [`upload`](Self::upload), unless there are too many.
    pub fn add(
        &mut self,
        key: MeshKey,
        quads: impl ExactSizeIterator<Item = [QuadVertex; 4]>,
    ) -> Result<(), DrawFallback> {
        let (first, count) = (self.quads.len(), quads.len());
        if first + count > Self::MAX_QUADS {
            return Err(DrawFallback::TooManyQuads);
        }
        self.quads.extend(quads);
        let draw_call = DrawCall {
            bones: (0..0).into(),
            command: DrawIndexedPrimitive {
                primitive_type: primitive_type(Self::PRIMITIVE),
                base_vertex: 4 * first as i32,
                min_vertex: 0,
                vertex_count: 4 * count as u32,
                start_index: 0,
                primitive_count: 2 * count as u32,
            },
        };
        self.meshes.push((key, draw_call));
        Ok(())
    }

    /// Replaces the quads of the previous plan by those that were added, and enters their meshes into
    /// `gpu_meshes`, or the reason why we cannot draw them.
    pub fn upload(&mut self, device: &SharedDevice, gpu_meshes: &mut SlotTable<MeshKey, GpuMesh>) {
        if self.meshes.is_empty() {
            return;
        }
        let resources = self.write_quads(device);
        self.quads.clear();
        for (key, draw_call) in self.meshes.drain(..) {
            let new_mesh =
                |resources| GpuMesh::new(size_of::<QuadVertex>(), vec![draw_call], resources);
            gpu_meshes.set(key.mesh.index(), key, resources.clone().map(new_mesh));
        }
    }

    /// Writes the quads into the buffers, creating these if there are none, and returns the buffers.
    /// After an error the next plan gets new ones.
    fn write_quads(&mut self, device: &SharedDevice) -> Result<MeshResources, DrawFallback> {
        let resources = match self.resources.take() {
            Some(resources) => resources,
            None => Self::create_buffers(device)?,
        };
        let vertices = &resources.vertices;
        vertices.write::<IDirect3DVertexBuffer9>(D3DLOCK_DISCARD, self.quads.as_bytes())?;
        Ok(self.resources.insert(resources).clone())
    }

    /// Creates the buffers for [`Self::MAX_QUADS`] quads. Their indices never change.
    fn create_buffers(device: &SharedDevice) -> windows::core::Result<MeshResources> {
        use Semantic::{Color, Normal, Position, TexCoord};
        use VertexFormat::{D3dColor, Float2, Float3};
        let elements = [
            (Position, Float3, offset_of!(QuadVertex, position)),
            (Normal, Float3, offset_of!(QuadVertex, normal)),
            (
                TexCoord,
                Float2,
                offset_of!(QuadVertex, texture_coordinates),
            ),
            (Color, D3dColor, offset_of!(QuadVertex, color)),
        ];
        let elements = elements.map(|(semantic, format, offset)| VertexElement {
            stream: 0,
            semantic,
            semantic_index: 0,
            is_bind_pose: false,
            format,
            offset: offset as u16,
        });
        let vertices = vec![0; Self::MAX_QUADS * size_of::<[QuadVertex; 4]>()];
        let quads = 0..Self::MAX_QUADS as u16;
        let indices = quads.flat_map(|quad| [0, 1, 2, 2, 3, 0].map(|corner| 4 * quad + corner));
        Ok(MeshResources {
            declaration: Resource::create_declaration(device, &elements)?,
            vertices: Resource::create_vertex_buffer(device, &vertices, D3DUSAGE_DYNAMIC)?,
            indices: Resource::create_index_buffer(device, indices.collect::<Vec<_>>().as_bytes())?,
        })
    }
}
