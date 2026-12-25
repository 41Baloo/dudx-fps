use super::{NodeValues, Role, classes::NodeClass, figures::FigureState};
use p101_engine::abi::{Node, Vtable};
use thunderdome::Index;

/// What every frame reads comes first, so that a prefetch gets it.
#[repr(C)]
pub(super) struct TrackedNode {
    pub game_node: *mut Node,
    pub vtable: *mut Vtable<Node>,
    pub class: NodeClass,
    pub place: Option<Place>,
    pub checked_round: u32,
    pub cull: CullCheck,
    pub child_scan: ChildScan,
    /// Of the first skin, if the node is a bone of several.
    pub skin_root: Option<Index>,
    pub skeleton_position: Option<u16>,
    pub moving_position: Option<u16>,
    pub needs_transform: bool,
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
    pub is_in_particle_system: bool,

    pub last_check: u32,

    pub figure: Option<FigureState>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ChildScan {
    New { next_slot: u16 },
    Edited { next_slot: u16 },
    UpToDate,
}

#[derive(Clone, Copy, Default)]
pub(super) struct CullCheck {
    pub round: u32,
    pub is_entered: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub parent: Index,
    pub slot: u16,
}

impl TrackedNode {
    pub const HOT_BYTES: usize = std::mem::offset_of!(Self, first_child);

    pub fn is_complete(&self) -> bool {
        !matches!(self.child_scan, ChildScan::New { .. })
    }

    pub fn parent(&self) -> Option<Index> {
        self.place.map(|place| place.parent)
    }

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
