mod gpu_mesh;
mod mesh_packer;
mod pipeline_state;
mod pipeline_state_cache;
pub mod quad_buffers;
mod resource;
mod resource_cache;
mod slot_table;
mod upload_batch;

pub use pipeline_state::GpuPipelineState;

use super::{DrawFallback, PendingDraw};
use crate::{SharedDevice, interleaver::DeviceObjects};
use gpu_mesh::{GpuMesh, MeshKey};
use p101_mirror::plan::{FramePlan, PlannedDraw};
use p101_scene::stream::VertexElement;
use pipeline_state_cache::PipelineStateCache;
use quad_buffers::QuadBuffers;
use resource_cache::ResourceCache;
use slot_table::SlotTable;
use upload_batch::UploadBatch;

pub struct DrawResources {
    device: SharedDevice,
    /// By the index of the node.
    meshes: SlotTable<MeshKey, GpuMesh>,
    pipeline_states: PipelineStateCache,
    declarations: ResourceCache<Vec<VertexElement>>,
    quads: QuadBuffers,
}

impl DrawResources {
    pub fn new(device: SharedDevice) -> Self {
        Self {
            device,
            meshes: SlotTable::default(),
            pipeline_states: PipelineStateCache::default(),
            declarations: ResourceCache::default(),
            quads: QuadBuffers::default(),
        }
    }

    pub fn forget_scene(&mut self) {
        self.meshes = SlotTable::default();
        self.pipeline_states = PipelineStateCache::default();
    }

    pub fn sweep(&mut self, plan: &FramePlan) {
        self.meshes.retain(|slot, key, gpu_mesh| {
            let geometry = plan.geometry(slot);
            geometry.is_some_and(|geometry| geometry.version == key.geometry_version)
                && !matches!(gpu_mesh, Err(DrawFallback::Direct3D(_)))
        });
        self.pipeline_states.sweep(plan);
        self.declarations.remove_unused();
    }

    pub fn find(
        &self,
        draw: &PlannedDraw<'_>,
    ) -> Result<(&GpuPipelineState, &GpuMesh), DrawFallback> {
        let pipeline_state = self.pipeline_states.get(draw)?;
        let gpu_mesh = self.find_mesh(&MeshKey::new(draw, pipeline_state))?;
        Ok((pipeline_state, gpu_mesh))
    }

    fn find_mesh(&self, key: &MeshKey) -> Result<&GpuMesh, DrawFallback> {
        self.meshes.get(key.mesh.index(), |source| source == key)
    }

    /// `false` for particle quads, which get new vertices with each plan.
    pub fn is_ready(&self, draw: &PlannedDraw<'_>) -> bool {
        !draw.geometry().submeshes.is_empty() && self.find(draw).is_ok()
    }

    /// `pending_draws` must begin with those of our units, so that their quads find room.
    pub fn create_missing(
        &mut self,
        pending_draws: &[PendingDraw<'_>],
        game_objects: &DeviceObjects,
        has_time: impl Fn() -> bool,
    ) {
        self.pipeline_states.forget_missing_textures();
        let mut batch = UploadBatch::default();
        for pending in pending_draws.iter().filter(|pending| !pending.is_ready) {
            let may_create =
                |batch: &UploadBatch| pending.is_ours || !batch.is_full() && has_time();
            self.create_for(&pending.draw, game_objects, &mut batch, may_create);
        }
        batch.upload(&self.device, &mut self.declarations, &mut self.meshes);
        self.quads.upload(&self.device, &mut self.meshes);
    }

    fn create_for(
        &mut self,
        draw: &PlannedDraw<'_>,
        game_objects: &DeviceObjects,
        batch: &mut UploadBatch,
        may_create: impl Fn(&UploadBatch) -> bool,
    ) {
        let is_missing = matches!(
            self.pipeline_states.get(draw),
            Err(DrawFallback::NotCreatedYet)
        );
        if is_missing && may_create(batch) {
            self.pipeline_states
                .create(draw, &self.device, game_objects);
        }
        let Ok(pipeline_state) = self.pipeline_states.get(draw) else {
            return;
        };
        let key = MeshKey::new(draw, pipeline_state);
        let added = if let Some(quads) = draw.quads() {
            self.quads.add(key, quads)
        } else if matches!(self.find_mesh(&key), Err(DrawFallback::NotCreatedYet))
            && !batch.contains(&key)
            && may_create(batch)
        {
            batch.add(key, draw.geometry())
        } else {
            Ok(())
        };
        if let Err(fallback) = added {
            self.meshes.set(key.mesh.index(), key, Err(fallback));
        }
    }
}
