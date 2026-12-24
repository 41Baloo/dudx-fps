use super::{
    gpu_mesh::{GpuMesh, MeshKey, MeshResources},
    mesh_packer::{MeshPacker, PackedMesh},
    resource::Resource,
    resource_cache::ResourceCache,
    slot_table::SlotTable,
};
use crate::{SharedDevice, plan_renderer::DrawFallback};
use hashbrown::HashMap;
use p101_mirror::plan::Geometry;
use p101_scene::stream::VertexElement;
use zerocopy::IntoBytes;

/// Meshes that are uploaded together into the same two buffers.
#[derive(Default)]
pub struct UploadBatch {
    vertices: Vec<u8>,
    indices: Vec<u16>,
    meshes: HashMap<MeshKey, PackedMesh>,
}

impl UploadBatch {
    const FULL_AT_BYTES: usize = 4 << 20;

    /// Returns whether the meshes of the game's units should wait for the next frame, which keeps
    /// this one short.
    pub fn is_full(&self) -> bool {
        self.vertices.len() + self.indices.as_bytes().len() >= Self::FULL_AT_BYTES
    }

    pub fn contains(&self, key: &MeshKey) -> bool {
        self.meshes.contains_key(key)
    }

    /// Adds a mesh, or nothing of it if it cannot be packed.
    pub fn add(&mut self, key: MeshKey, geometry: &Geometry) -> Result<(), DrawFallback> {
        let (vertices, indices) = (&mut self.vertices, &mut self.indices);
        let (vertices_len, indices_len) = (vertices.len(), indices.len());
        let mesh = MeshPacker::pack(geometry, key.max_bones, vertices, indices);
        let mesh = mesh.inspect_err(|_| {
            self.vertices.truncate(vertices_len);
            self.indices.truncate(indices_len);
        })?;
        self.meshes.insert(key, mesh);
        Ok(())
    }

    /// Creates the buffers and enters each mesh into `gpu_meshes`, or the reason why we cannot draw it.
    pub fn upload(
        self,
        device: &SharedDevice,
        declarations: &mut ResourceCache<Vec<VertexElement>>,
        gpu_meshes: &mut SlotTable<MeshKey, GpuMesh>,
    ) {
        if self.meshes.is_empty() {
            return;
        }
        let vertices = Resource::create_vertex_buffer(device, &self.vertices, 0);
        let indices = Resource::create_index_buffer(device, self.indices.as_bytes());
        let mut create_mesh = |mesh: PackedMesh| {
            let create = |elements: &Vec<_>| Ok(Resource::create_declaration(device, elements)?);
            let resources = MeshResources {
                declaration: declarations.get_or_try_insert_with(mesh.elements, create)?,
                vertices: vertices.clone()?,
                indices: indices.clone()?,
            };
            Ok(GpuMesh::new(mesh.stride, mesh.draw_calls, resources))
        };
        for (key, mesh) in self.meshes {
            gpu_meshes.set(key.mesh.index(), key, create_mesh(mesh));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        plan_renderer::tests::scene::{Quad, TestScene},
        testing::TestDevice,
    };

    #[test]
    fn failed_mesh_leaves_nothing_in_the_batch() {
        let mut scene = TestScene::new(&TestDevice::new().device);
        let mesh = scene.add_quad(Quad::FULL_SCREEN);
        let mut batch = UploadBatch::default();
        let mut add = |scene: &TestScene| {
            let geometry = scene.plan.geometry(mesh.index()).unwrap();
            let key = MeshKey {
                mesh,
                geometry_version: geometry.version,
                max_bones: 0,
            };
            let result = batch.add(key, geometry);
            (result, batch.vertices.len(), batch.indices.len())
        };
        let (_, vertices_len, indices_len) = add(&scene);
        scene.edit_geometry(mesh, |geometry| geometry.submeshes[0].vertex_count = 3);
        let failed = (Err(DrawFallback::OutOfBounds), vertices_len, indices_len);
        assert_eq!(add(&scene), failed);
    }
}
