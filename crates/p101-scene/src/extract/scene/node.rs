use super::{NodeValues, Role, classes::NodeClass, figures::FigureState};
use p101_engine::abi::{Node, Vtable};
use thunderdome::Index;

/// A node of the game as it was last read.
///
/// What every frame reads comes first, so that a prefetch gets it.
#[repr(C)]
pub(super) struct TrackedNode {
    pub game_node: *mut Node,
    pub vtable: *mut Vtable<Node>,
    pub class: NodeClass,
    /// `None` for the root, and for a node that was detached.
    pub place: Option<Place>,
    /// The last round of checks in which the place and the class were right. A new round begins whenever
    /// the game may have run.
    pub checked_round: u32,
    pub cull: CullCheck,
    pub child_scan: ChildScan,
    /// The root of the skin that has this node as a bone, or of the first if there are several.
    pub skin_root: Option<Index>,
    /// Position of its skeleton in the list of all skeletons.
    pub skeleton_position: Option<u16>,
    /// Position of the node in the list of the moving ones.
    pub moving_position: Option<u16>,
    /// The node or one below it is drawn, a bone or a skin root.
    pub needs_transform: bool,
    /// A controller of its own moved the node when it was added.
    pub is_moved_by_controller: bool,
    /// As last sent, but the skeleton keeps the transform of a node that is in one.
    pub values: NodeValues,

    /// The newest child. Siblings are not in the order of their slots.
    pub first_child: Option<Index>,
    /// Of a detached node: the one that was detached before it.
    pub next_sibling: Option<Index>,
    pub previous_sibling: Option<Index>,
    pub depth: u16,
    pub child_count: u16,

    pub role: Role,
    /// The mesh has no shader until the engine draws it. Also set on the unit of such a mesh.
    pub waits_for_shader: bool,
    /// The node is a master of a particle system or below one.
    pub is_in_particle_system: bool,

    /// The update that last checked the node for changes that nothing announced.
    pub last_check: u32,

    pub figure: Option<FigureState>,
}

/// How far the children of a node have been read. A search for new ones goes on at `next_slot`.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum ChildScan {
    /// The node is new: not all nodes below it are in the tree yet.
    New { next_slot: u16 },
    /// All children were read, but edited since.
    Edited { next_slot: u16 },
    /// All children are read, and counted since the last edit.
    UpToDate,
}

/// Whether the engine's cull goes on to the children of a node. Valid in one round of checks.
#[derive(Clone, Copy, Default)]
pub(super) struct CullCheck {
    pub round: u32,
    pub is_entered: bool,
}

/// The place of a node: its parent and its slot in the parent's list, which may have empty ones.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub parent: Index,
    pub slot: u16,
}

impl TrackedNode {
    /// Size of the fields that every frame reads.
    pub const HOT_BYTES: usize = std::mem::offset_of!(Self, first_child);

    /// Returns whether the node and all below it were read once. Later edits do not change this.
    pub fn is_complete(&self) -> bool {
        !matches!(self.child_scan, ChildScan::New { .. })
    }

    pub fn parent(&self) -> Option<Index> {
        self.place.map(|place| place.parent)
    }

    /// Returns whether the node's own transform is sent. In a skeleton the poses do that.
    pub fn sends_transform(&self) -> bool {
        self.needs_transform && self.skeleton_position.is_none()
    }

    pub fn is_our_unit(&self) -> bool {
        matches!(
            self.role,
            Role::Unit {
                our_position: Some(_),
                ..
            }
        )
    }
}
