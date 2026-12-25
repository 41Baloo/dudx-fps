//! The game or the draw thread draws each unit as a whole, including its subtree.

#![forbid(unsafe_code)]

use crate::stream::{Epoch, NodeId};
use p101_engine::abi::Node;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameId {
    pub epoch: Epoch,
    pub number: u64,
    pub loop_id: u32,
}

#[derive(Debug)]
pub struct WorldSplit {
    pub frame: FrameId,
    pub ours: Vec<NodeId>,
    pub game_subtrees: Vec<*mut Node>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnershipChange {
    /// Our draws of a mesh inside a unit are the same as the game's.
    MeshVerified(NodeId),
    UnitVerified(NodeId),
    /// The game has to draw this unit, or every unit below this node.
    Returned(NodeId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnershipChanges {
    pub frame: FrameId,
    /// The meshes of a unit come before the unit itself.
    pub changes: Vec<OwnershipChange>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DrawId {
    pub unit: NodeId,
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
