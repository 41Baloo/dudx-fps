use super::{
    buffer::MeshBuffer, change_detector::ChangeDetector, geometry::Geometry,
    pipeline_state::PipelineState, shaders::ShaderCache, watched_reader::WatchedReader,
};
use crate::{
    Simulation,
    extract::{context::ExtractContext, fallback::MeshFallback, scene::SceneTracker},
    stream::{BlobId, Encode, NodeId, StreamSender},
};
use arrayvec::ArrayVec;
use hashbrown::DefaultHashBuilder;
use p101_engine::abi::{Node, mesh::Shader};
use p101_hooks::{ClassCache, ClassName};
use std::hash::{BuildHasher, Hasher};
use thunderdome::Index;

/// What was sent of a mesh, to tell whether it has changed when it is read again.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct MeshVersion {
    /// Hash of the record [`Mesh`](crate::stream::Mesh).
    geometry: u64,
    /// Hash of the record [`MeshPipelineState`](crate::stream::MeshPipelineState).
    pipeline_state: u64,
    /// Compared too, because another one may set states that the record does not hold.
    shader: *mut Shader,
}

/// Reads the meshes one by one, and holds parts of the last one.
pub(super) struct MeshReader {
    pub shaders: ShaderCache,
    geometry: Geometry,
    /// Watches what the mesh was read from, but not its shader.
    pub detector: ChangeDetector,
    class_names: ClassCache<ClassName>,
    bytes: Vec<u8>,
    hasher: DefaultHashBuilder,
}

impl MeshReader {
    pub fn new() -> Self {
        Self {
            shaders: ShaderCache::new(),
            geometry: Geometry::default(),
            detector: ChangeDetector::default(),
            class_names: ClassCache::default(),
            bytes: Vec::with_capacity(MeshBuffer::MAX_STATIC_BYTES as usize),
            hasher: DefaultHashBuilder::default(),
        }
    }

    /// Reads a mesh and returns its pipeline state; the reader has the rest until the next call. Notes in
    /// `scene` which skin its bones belong to.
    pub fn read(
        &mut self,
        node: Index,
        game_mesh: *mut Node,
        context: &ExtractContext<'_>,
        scene: &mut SceneTracker,
    ) -> Result<PipelineState, MeshFallback> {
        self.detector.clear();
        context.game.batch(|game| {
            let reader = &mut WatchedReader {
                game,
                detector: &mut self.detector,
                class_names: &mut self.class_names,
                bytes: &mut self.bytes,
            };
            let shaders = &mut self.shaders;
            let draw_state = &reader.read_at(reader.draw_state_address(game_mesh))?;
            let pipeline_state = if scene.tree.is_in_particle_system(node) {
                PipelineState::read_master_mesh(reader, shaders, scene, node, game_mesh)?
            } else {
                PipelineState::read(reader, shaders, game_mesh, draw_state)?
            };
            if scene.tree.is_quad_system(node) {
                if Simulation::find(game, game_mesh)?.is_none() {
                    return Err(MeshFallback::NotOnlyQuads);
                }
                self.geometry.read_quads(draw_state)?;
            } else {
                self.geometry.read(reader, scene, game_mesh, draw_state)?;
            }
            if shaders.info(pipeline_state.shader).takes_bones_as_colors {
                self.geometry.declare_bones_as_colors();
            }
            Ok(pipeline_state)
        })
    }

    /// Sends the records of the mesh read last that differ from the `old` version, each with the blobs that it names.
    /// Returns the new version.
    pub fn send_records(
        &self,
        mesh: NodeId,
        state: &PipelineState,
        old: Option<MeshVersion>,
        stream: &mut StreamSender,
    ) -> MeshVersion {
        let shader = self.shaders.info(state.shader);
        let buffers = &self.geometry.buffers;
        let buffer_ids = buffers.iter().map(|buffer| buffer.id);
        let buffer_ids: ArrayVec<BlobId, { Geometry::MAX_BUFFERS }> = buffer_ids.collect();
        let geometry = self.geometry.as_record(mesh, &buffer_ids);
        let [vertex_shader, pixel_shader] = &shader.programs;
        let pipeline_state = state.as_record(mesh, vertex_shader.id, pixel_shader.id);
        let version = MeshVersion {
            geometry: self.hash(&geometry),
            pipeline_state: self.hash(&pipeline_state),
            shader: shader.address,
        };
        if old.is_none_or(|old| old.geometry != version.geometry) {
            stream.push_with_blobs(&geometry, buffers);
        }
        if old.is_none_or(|old| old.pipeline_state != version.pipeline_state) {
            stream.push_with_blobs(&pipeline_state, &shader.programs);
        }
        version
    }

    fn hash(&self, record: &impl Encode) -> u64 {
        let mut hasher = self.hasher.build_hasher();
        record.encode_with_kind(&mut |bytes| hasher.write(bytes));
        hasher.finish()
    }
}
