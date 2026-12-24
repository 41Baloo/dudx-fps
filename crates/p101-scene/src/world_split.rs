//! The split of the world between the draw thread and the game. Each unit is drawn whole by one of them:
//! a mesh, a billboard or sort-adjusting node with its meshes, or a particle system.
//!
//! 1. The game draws a new unit. It is in our plan too, and the draw thread compares the two.
//! 2. If all draws of the unit are right, it is reported as [`OwnershipChange::UnitVerified`].
//! 3. The extraction makes it ours if nothing in it has changed since that frame and we can draw all of it. The
//!    next split has it in [`WorldSplit::ours`].
//! 4. A change that needs a new comparison or an [`OwnershipChange::Returned`] gives it back to the game,
//!    and all begins again.

#![forbid(unsafe_code)]

use crate::stream::{Epoch, NodeId};
use p101_engine::abi::Node;

/// The id of a frame of the scene and of the draw loop that draws our part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameId {
    pub epoch: Epoch,
    pub number: u64,
    /// The number of the draw loop, a new one after each start.
    pub loop_id: u32,
}

/// Who draws what of the world in one frame.
#[derive(Debug)]
pub struct WorldSplit {
    pub frame: FrameId,
    /// The units that the draw thread draws.
    pub ours: Vec<NodeId>,
    /// Roots of the visible subtrees that the game draws, in scene order.
    pub game_subtrees: Vec<*mut Node>,
}

/// What the draw thread found out about who can draw a unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnershipChange {
    /// Our draws of a mesh inside a unit are the same as the game's. A particle system becomes ours only
    /// once this is known of every mesh that its particles repeat.
    MeshVerified(NodeId),
    /// Our draws of a unit are the same as the game's.
    UnitVerified(NodeId),
    /// The game has to draw this unit, or every unit below this node.
    Returned(NodeId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnershipChanges {
    /// The frame whose draws were compared with the game's.
    pub frame: FrameId,
    /// The meshes of a unit come before the unit itself.
    pub changes: Vec<OwnershipChange>,
}

/// The key by which a draw of the game is matched with the same one of ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DrawId {
    pub unit: NodeId,
    /// Mesh slot, combined with the index of the particle that draws the mesh.
    pub member: u32,
}

impl DrawId {
    pub(crate) const SLOT_BITS: u32 = 20;

    pub fn of_mesh(unit: NodeId, mesh: NodeId) -> Self {
        let member = mesh.slot;
        Self { unit, member }
    }

    pub fn of_particle(system: NodeId, particle: usize, mesh: NodeId) -> Self {
        Self {
            unit: system,
            member: (particle as u32) << Self::SLOT_BITS | mesh.slot,
        }
    }
}

/// A part of the update that can run out of time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum UpdatePart {
    #[error("the edits")]
    Edits,
    #[error("the nodes that move")]
    Nodes,
    #[error("the poses")]
    Poses,
    #[error("the figures")]
    Figures,
    #[error("the meshes")]
    Meshes,
    #[error("the particles")]
    Particles,
}

/// The reason why the game draws the whole world of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum WorldFallback {
    #[error("the draw thread is not running")]
    NoDrawLoop,
    #[error("the last frame had no plan")]
    NoPlan,
    #[error("the frame already has a split view")]
    AlreadySplit,
    #[error("the scene has no complete snapshot")]
    NoSnapshot,
    #[error("the view has no render target")]
    NoRenderTarget,
    #[error("the view has no volume")]
    NoVolume,
    #[error("the time of the game is not finite")]
    InvalidTime,
    #[error("the scene update ran out of time at {0}")]
    OutOfTime(UpdatePart),
    #[error("too many nodes of the scene are not read yet")]
    TooManyUnreadNodes,
    #[error("too many units are new or back with the game")]
    TooManyNewUnits,
    #[error("the mirror has too much of the scene still to read")]
    MirrorBehind,
    #[error("another thread was editing nodes")]
    EditRunning,
    #[error("performance_101 is shutting down")]
    ShuttingDown,
    #[error("the scene was edited after its update")]
    EditPending,
    #[error("the scene snapshot was lost while the world was split")]
    SnapshotLost,
    #[error("the game's cull of the world was not seen")]
    CullNotSeen,
}
