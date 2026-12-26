mod camera;
mod camera_registers;
mod constant_table;
mod constants;
mod extrapolate;
mod inputs;
mod lights;
mod mesh;
mod quads;
mod resources;
mod shader;

pub use crate::transform::{SkinMatrix, Transform};
pub use camera::{Camera, CameraMatrices};
pub use camera_registers::CameraRegisters;
pub use constants::{Quantity, ShaderConstant};
pub use inputs::MeshInputs;
pub(crate) use lights::LightList;
pub use mesh::{Geometry, PipelineState, Submesh, VertexStream};
pub use quads::{QuadSystem, QuadVertex};
pub use resources::{PersistentTable, Resources};
pub use shader::Shader;

use bitflags::bitflags;
use glam::Vec3;
use hashbrown::{HashMap, HashSet};
use p101_scene::{
    stream::{Epoch, NodeId},
    world_split::DrawId,
};
use std::{fmt, ops::Deref, range::Range, sync::Arc, time::Duration};

/// Has to hold all that its draws refer to, or the methods of [`PlannedDraw`] panic.
#[derive(Clone, Debug, Default)]
pub struct FramePlan {
    pub epoch: Epoch,
    pub number: u64,
    /// When the game's thread sent the frame, on the `MonotonicClock` of `p101_scene::extract`.
    pub timestamp: Duration,
    /// Seconds on the game's clock.
    pub time: f64,
    pub world_root: NodeId,
    pub matrices: CameraMatrices,
    pub lists: DrawLists,
    pub quad_systems: Arc<HashMap<NodeId, QuadSystem>>,
    pub resources: Resources,
}

#[derive(Clone, Debug, Default)]
pub struct DrawLists {
    pub draws: Vec<Draw>,
    pub skin_matrices: Vec<SkinMatrix>,
    pub fallbacks: Vec<Fallback>,
    /// Units whose draws cannot be compared with the engine's, which leaves out a mesh of theirs:
    /// one outside its view (ours is wider) or of scale 0. A unit without draws may be missing.
    pub partly_visible: HashSet<NodeId>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    /// For a particle, a mesh of its *master*: the child of the system that the particle repeats.
    pub mesh: NodeId,
    pub id: DrawId,
    /// Not set for a system of quads.
    pub is_particle: bool,
    pub world: Transform,
    pub center: Vec3,
    /// In seconds: the game's clock, or the age of a particle.
    pub shader_time: f32,
    pub pipeline_state_slot: usize,
    /// Its bones among the matrices of the plan, empty for an unskinned mesh.
    pub matrix_range: Range<usize>,
    pub inputs: MeshInputs,
    pub depth: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fallback {
    pub node: NodeId,
    pub reasons: FallbackReasons,
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FallbackReasons: u32 {
        const UNSUPPORTED_NODE = 1;
        /// The extraction left the mesh to the game.
        const EXCLUDED = 1 << 1;
        const MISSING_FIGURE_VISIBILITY = 1 << 2;
        const MISSING_GEOMETRY = 1 << 3;
        /// A submesh has fewer vertices in one stream than in the first.
        const INVALID_GEOMETRY = 1 << 4;
        /// The scene lacks a bone of the skin, the shader takes bones but the mesh is no skin, or
        /// the skin lies inside a larger unit.
        const MISSING_BONES = 1 << 5;
        /// A submesh of a skin has no bones, or more than fit into the registers of its shader.
        const INVALID_BONE_PALETTE = 1 << 6;
        const MISSING_PIPELINE_STATE = 1 << 7;
        /// The shader has no table of constants that we can read.
        const INVALID_SHADER = 1 << 8;
        /// A shader reads a constant we do not know, of another size or type, or unset by the mesh.
        const UNKNOWN_SHADER_CONSTANT = 1 << 9;
        const MISSING_TEXTURE = 1 << 10;
        const VERTEX_TEXTURE = 1 << 11;
        const MISSING_TEXTURE_TRANSFORM = 1 << 12;
        const MISSING_LIGHTS = 1 << 13;
        /// A radius of 0: whether the engine draws it depends on the bounds above it.
        const EMPTY_BOUND = 1 << 14;
        /// A particle names no child of its system.
        const INVALID_PARTICLES = 1 << 15;
        const NESTED_PARTICLES = 1 << 16;
        const PRESHADER = 1 << 17;
        const NON_FINITE_TRANSFORM = 1 << 18;
        const MISSING_ENVIRONMENT = 1 << 19;
    }
}

impl fmt::Display for FallbackReasons {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        bitflags::parser::to_writer(self, f)
    }
}

impl FramePlan {
    pub fn draws(&self) -> impl ExactSizeIterator<Item = PlannedDraw<'_>> {
        let draws = self.lists.draws.iter();
        draws.map(|draw| PlannedDraw { plan: self, draw })
    }

    pub fn geometry(&self, slot: usize) -> Option<&Geometry> {
        self.resources.geometries.get(slot)
    }

    pub fn pipeline_state(&self, slot: usize) -> Option<&Arc<PipelineState>> {
        self.resources.pipeline_states.get(slot)
    }

    pub fn draw(&self, index: usize) -> Option<PlannedDraw<'_>> {
        let draw = self.lists.draws.get(index)?;
        Some(PlannedDraw { plan: self, draw })
    }

    pub fn camera(&self) -> Camera {
        self.matrices.camera
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PlannedDraw<'a> {
    plan: &'a FramePlan,
    draw: &'a Draw,
}

impl Deref for PlannedDraw<'_> {
    type Target = Draw;

    fn deref(&self) -> &Draw {
        self.draw
    }
}

impl<'a> PlannedDraw<'a> {
    pub fn geometry(&self) -> &'a Geometry {
        self.plan.geometry(self.draw.mesh.index()).unwrap()
    }

    pub fn pipeline_state(&self) -> &'a Arc<PipelineState> {
        let slot = self.draw.pipeline_state_slot;
        self.plan.pipeline_state(slot).unwrap()
    }

    pub fn fog_range(&self) -> (f32, f32) {
        let far = self.plan.camera().frustum.far;
        (far - self.fog_length(), far)
    }

    fn fog_length(&self) -> f32 {
        let frustum = self.plan.camera().frustum;
        (frustum.far - frustum.near) * self.pipeline_state().render_state.fog.depth
    }

    pub fn skin_matrices(&self) -> &'a [SkinMatrix] {
        &self.plan.lists.skin_matrices[self.draw.matrix_range]
    }

    pub fn submeshes(&self) -> impl Iterator<Item = (&'a Submesh, &'a [SkinMatrix])> {
        let matrices = self.skin_matrices();
        let submeshes = self.geometry().submeshes.iter();
        submeshes.map(move |submesh| (submesh, &matrices[submesh.matrix_range]))
    }
}
