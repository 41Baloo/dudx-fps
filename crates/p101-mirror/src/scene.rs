mod geometry;
mod pipeline_states;
mod shaders;

pub(crate) use pipeline_states::PipelineStateRef;

use crate::{
    blob_queue::BlobQueue,
    frame::{Frame, FrameParticles},
    hierarchy::{Hierarchy, SkinBinding},
    plan::{CameraMatrices, FallbackReasons, FramePlan, Geometry, LightList, Resources},
};
use p101_hooks::WorkerPool;
use p101_scene::stream::{Epoch, NodeId, Record};
use pipeline_states::PipelineStateInterner;
use shaders::Shaders;
use std::{
    mem::{replace, take},
    sync::Arc,
};

/// The scene as the records describe it.
#[derive(Default)]
pub(crate) struct Scene {
    epoch: Epoch,
    hierarchy: Hierarchy,
    shaders: Shaders,
    resources: Resources,
    interner: PipelineStateInterner,
    /// The version of the newest geometry of any mesh.
    geometry_version: u64,
    /// Those that were sent for the next frame.
    particles: FrameParticles,
    /// The newest frame, until it is planned.
    frame: Option<Frame>,
}

impl Scene {
    pub fn apply(&mut self, record: Record<'_>, blobs: &mut BlobQueue) {
        match record {
            Record::SnapshotBegin(r) => self.epoch = r.epoch,
            Record::Frame(r) => {
                self.frame = Some(Frame::new(&r, take(&mut self.particles)));
            }
            Record::NodeCreated(r) => self.hierarchy.create(r.node, r.kind),
            Record::NodeDestroyed(r) => {
                let state = self.hierarchy.destroy(r.node);
                self.release_state(state);
                self.resources.geometries.set(r.node.index(), None);
            }
            Record::NodeAttached(r) => self.hierarchy.attach(r.node, r.parent, r.child_slot),
            Record::FigureVisibilitySet(r) => {
                self.hierarchy.edit_node(r.figure).figure_visibility = r.visibility;
            }
            Record::BillboardModeSet(r) => {
                self.hierarchy.edit_node(r.node).billboard = r.mode;
            }
            Record::VisibilityChanged(r) => {
                self.hierarchy.edit_node(r.node).is_hidden = r.is_hidden;
            }
            Record::TransformsChanged(r) => {
                for moved in r.transforms {
                    let local = moved.local.into();
                    self.hierarchy.set_local_transform(moved.node, local);
                }
            }
            Record::Mesh(r) => {
                self.geometry_version += 1;
                let geometry = Geometry::new(&r, self.geometry_version, blobs);
                self.set_geometry(r.mesh, geometry);
                let bound = r.bound.map(Into::into);
                self.hierarchy
                    .bind_mesh(r.mesh, bound, SkinBinding::new(&r));
            }
            Record::MeshPipelineState(r) => {
                let code = [r.vertex_shader, r.pixel_shader].map(|shader| blobs.take(shader));
                let table = &mut self.resources.pipeline_states;
                let state = self.interner.acquire(&r, code, &mut self.shaders, table);
                self.set_pipeline_state(r.mesh, state);
            }
            Record::MeshDrawnByGame(r) => {
                self.set_pipeline_state(r.mesh, Err(FallbackReasons::EXCLUDED));
                self.set_geometry(r.mesh, Err(FallbackReasons::EXCLUDED));
                self.hierarchy.bind_mesh(r.mesh, None, None);
            }
            Record::MeshInputs(r) => *self.hierarchy.inputs_mut(r.mesh) = r.into(),
            Record::LightList(r) => {
                let list = LightList::new(r.list, r.lights);
                self.resources.light_lists.set(r.list.index(), Some(list));
            }
            Record::LightListReleased(r) => self.resources.light_lists.set(r.list.index(), None),
            Record::Particles(r) => {
                self.particles.systems.insert(r.system, r.into());
            }
            Record::QuadParticles(r) => {
                self.particles.quad_systems.insert(r.system, r.into());
            }
        }
    }

    /// Plans the newest frame. Returns `None` if there is no new one.
    pub fn plan(&mut self, pool: &WorkerPool) -> Option<FramePlan> {
        let frame = self.frame.take()?;
        let lists = self
            .hierarchy
            .update_and_cull(&frame, &self.resources, pool);
        Some(FramePlan {
            epoch: self.epoch,
            number: frame.number,
            timestamp: frame.timestamp,
            time: frame.time,
            world_root: frame.world_root,
            matrices: CameraMatrices::new(&frame.camera),
            lists,
            quad_systems: Arc::new(frame.particles.quad_systems),
            resources: self.resources.clone(),
        })
    }

    fn set_pipeline_state(
        &mut self,
        mesh: NodeId,
        state: Result<PipelineStateRef, FallbackReasons>,
    ) {
        let old = replace(&mut self.hierarchy.mesh_mut(mesh).pipeline_state, state);
        self.release_state(old.ok());
    }

    fn release_state(&mut self, state: Option<PipelineStateRef>) {
        if let Some(state) = state {
            let table = &mut self.resources.pipeline_states;
            self.interner.release(state, table);
        }
    }

    fn set_geometry(&mut self, mesh: NodeId, geometry: Result<Geometry, FallbackReasons>) {
        let largest_palette = geometry.as_ref().map(Geometry::largest_palette);
        self.hierarchy.mesh_mut(mesh).largest_palette = largest_palette.map_err(|reasons| *reasons);
        self.resources.geometries.set(mesh.index(), geometry.ok());
    }
}
