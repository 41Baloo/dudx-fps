//! The frame plan: what the mirror returns for a frame, with all that we can draw in order.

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

/// All that we can draw of the world in one frame, whether it is ours already or the engine still
/// draws it. It shares what stays the same with the mirror, so it can be drawn while the mirror
/// computes the next.
///
/// It has to hold all that its draws refer to, or the methods of [`PlannedDraw`] panic.
#[derive(Clone, Debug, Default)]
pub struct FramePlan {
    pub epoch: Epoch,
    pub number: u64,
    /// The time on the [`MonotonicClock`](p101_scene::extract::MonotonicClock) at which the game's
    /// thread sent the frame.
    pub timestamp: Duration,
    /// Seconds on the game's clock.
    pub time: f64,
    pub world_root: NodeId,
    pub matrices: CameraMatrices,
    pub lists: DrawLists,
    /// By the mesh of the draw that shows them.
    pub quad_systems: Arc<HashMap<NodeId, QuadSystem>>,
    pub resources: Resources,
}

/// What there is to draw in a frame, of one group of nodes or of the whole scene.
#[derive(Clone, Debug, Default)]
pub struct DrawLists {
    /// In the order of drawing once the groups are merged.
    pub draws: Vec<Draw>,
    /// The bones of all draws. See [`Draw::matrix_range`].
    pub skin_matrices: Vec<SkinMatrix>,
    pub fallbacks: Vec<Fallback>,
    /// Units whose draws cannot be compared with the engine's, because it leaves out a mesh of theirs:
    /// one outside its view (ours is wider) or of scale 0. A particle that we leave out too does not
    /// count, and a unit without draws may be missing.
    pub partly_visible: HashSet<NodeId>,
}

/// A planned mesh instance with indices into shared resources.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    /// The mesh to draw. For a particle it lies in the *master*, the child of the system that the
    /// particle repeats.
    pub mesh: NodeId,
    /// Identifies the draw of the engine that it replaces or is compared with.
    pub id: DrawId,
    /// Whether it draws a particle's copy of a master. Not set for a system of quads.
    pub is_particle: bool,
    pub world: Transform,
    /// Center of the bounding sphere in world space.
    pub center: Vec3,
    /// The time that its shader gets, in seconds: the game's clock, or the age of a particle.
    pub time: f32,
    /// Its slot in [`Resources::pipeline_states`].
    pub pipeline_state_slot: usize,
    /// Its bones among the matrices of the plan, empty for an unskinned mesh.
    pub matrix_range: Range<usize>,
    pub inputs: MeshInputs,
    /// Sort depth of a blended draw, `None` for an opaque one.
    pub depth: Option<f32>,
}

/// A node that we cannot draw, so the game has to draw it with all below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fallback {
    pub node: NodeId,
    pub reasons: FallbackReasons,
}

bitflags! {
    /// Why the game has to draw a node.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FallbackReasons: u32 {
        /// Only the game draws nodes of its kind, or billboards of its mode.
        const UNSUPPORTED_NODE = 1;
        /// The extraction left the mesh to the game.
        const EXCLUDED = 1 << 1;
        const MISSING_FIGURE_VISIBILITY = 1 << 2;
        const MISSING_GEOMETRY = 1 << 3;
        /// A submesh has fewer vertices in one stream than in the first.
        const INVALID_GEOMETRY = 1 << 4;
        /// The scene lacks a bone of the skin, the shader takes bones but the mesh is no skin, or the
        /// skin lies inside a larger unit.
        const MISSING_BONES = 1 << 5;
        /// A submesh of a skin has no bones, or more than fit into the registers of its shader.
        const INVALID_BONE_PALETTE = 1 << 6;
        const MISSING_PIPELINE_STATE = 1 << 7;
        /// The shader has no table of constants that we can read.
        const INVALID_SHADER = 1 << 8;
        /// A shader reads a constant that we do not know, that has another size or type, or that the mesh
        /// does not set.
        const UNKNOWN_SHADER_CONSTANT = 1 << 9;
        const MISSING_TEXTURE = 1 << 10;
        /// The vertex shader reads a texture.
        const VERTEX_TEXTURE = 1 << 11;
        const MISSING_TEXTURE_TRANSFORM = 1 << 12;
        const MISSING_LIGHTS = 1 << 13;
        /// Its bounding sphere has the radius 0, so whether the engine draws it depends on the bounds
        /// above it.
        const EMPTY_BOUND = 1 << 14;
        /// A particle names no child of its system.
        const INVALID_PARTICLES = 1 << 15;
        /// The particle system lies inside another unit.
        const NESTED_PARTICLES = 1 << 16;
        /// A part of the shader runs on the processor.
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
    /// Returns all draws in order.
    pub fn draws(&self) -> impl ExactSizeIterator<Item = PlannedDraw<'_>> {
        let draws = self.lists.draws.iter();
        draws.map(|draw| PlannedDraw { plan: self, draw })
    }

    /// Returns the geometry that the scene has in this slot, in view or not.
    pub fn geometry(&self, slot: usize) -> Option<&Geometry> {
        self.resources.geometries.get(slot)
    }

    /// Returns the pipeline state that the scene has in this slot, in view or not.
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

/// A draw with access to its plan's resources.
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

    /// Returns the distance at which its fog begins and that of the far plane.
    pub fn fog_range(&self) -> (f32, f32) {
        let far = self.plan.camera().frustum.far;
        (far - self.fog_length(), far)
    }

    /// Returns the distance from where its fog begins to the far plane.
    fn fog_length(&self) -> f32 {
        let frustum = self.plan.camera().frustum;
        (frustum.far - frustum.near) * self.pipeline_state().render_state.fog.depth
    }

    /// Returns its bone matrices, none for an unskinned mesh.
    pub fn skin_matrices(&self) -> &'a [SkinMatrix] {
        &self.plan.lists.skin_matrices[self.draw.matrix_range]
    }

    /// Pairs each submesh with its bone matrices.
    pub fn submeshes(&self) -> impl Iterator<Item = (&'a Submesh, &'a [SkinMatrix])> {
        let matrices = self.skin_matrices();
        let submeshes = self.geometry().submeshes.iter();
        submeshes.map(move |submesh| (submesh, &matrices[submesh.matrix_range]))
    }
}
