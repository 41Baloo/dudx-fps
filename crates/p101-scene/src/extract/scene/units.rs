//! Which units we draw and which the game. [`world_split`](crate::world_split) tells how one changes hands.

use super::{ChildScan, Place, SceneTracker, SceneTree, game_units::GameUnits};
use crate::{
    extract::{ExtractError, round_robin::RoundRobin},
    stream::NodeKind,
    world_split::{DrawId, FrameId, OwnershipChange, OwnershipChanges, WorldSplit},
};
use p101_engine::abi::Node;
use std::{collections::VecDeque, iter::successors};
use thunderdome::Index;

/// Where a node stands relative to the units, each of which is drawn whole by us or by the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// A plain node with units below it, or a node that draws nothing.
    AboveUnits,
    Unit {
        /// Place in the list of our units, or `None` for a unit of the game.
        our_position: Option<u16>,
        /// Draws before this frame no longer verify the unit.
        changed_frame: u64,
    },
    /// A node below a unit.
    Member {
        /// The last frame in which the draws of this mesh were verified.
        verified_frame: Option<u64>,
    },
}

impl Role {
    pub fn of_child(self, kind: NodeKind) -> Self {
        match self {
            Self::AboveUnits if kind == NodeKind::Node => Self::AboveUnits,
            Self::AboveUnits => Self::Unit {
                our_position: None,
                changed_frame: 0,
            },
            Self::Unit { .. } | Self::Member { .. } => Self::Member {
                verified_frame: None,
            },
        }
    }

    pub fn is_unit(self) -> bool {
        matches!(self, Self::Unit { .. })
    }

    pub fn is_member(self) -> bool {
        matches!(self, Self::Member { .. })
    }
}

/// Which units are ours and which the game's.
pub(crate) struct Units {
    /// The draw loop that our units were verified for.
    pub loop_id: u32,
    /// The number of the next frame, or during an update of its frame. Changes made now arrive with it.
    pub next_frame: u64,
    ours: RoundRobin<Index>,
    pub game_units: GameUnits,
}

impl Units {
    pub const MAX_UNITS: usize = 1 << 15;
    /// New units that get their place in the scene order in one frame.
    pub const MAX_SORTED_PER_FRAME: usize = 1 << 10;

    pub(super) fn new() -> Self {
        Self {
            loop_id: 0,
            next_frame: 1,
            ours: RoundRobin::with_capacity(Self::MAX_UNITS),
            game_units: GameUnits::new(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.ours.clear();
        self.game_units.clear();
    }

    /// Returns the number of the last frame that was sent.
    pub fn last_frame(&self) -> u64 {
        self.next_frame - 1
    }

    pub fn ours(&self) -> &[Index] {
        &self.ours
    }

    /// Copies our units and the game subtrees, for a frame that was just split.
    pub fn to_world_split(&self, frame: FrameId) -> WorldSplit {
        WorldSplit {
            frame,
            ours: self.ours.iter().map(|&unit| unit.into()).collect(),
            game_subtrees: self.game_units.subtrees.clone(),
        }
    }

    /// Returns the next of our units in turn, or `None` if there are none.
    pub(super) fn next_our_unit(&mut self) -> Option<Index> {
        self.ours.next_index().map(|position| self.ours[position])
    }

    /// Adds a new unit, which the game draws until it is verified.
    pub(super) fn add(
        &mut self,
        tree: &SceneTree,
        unit: Index,
        place: Place,
    ) -> Result<(), ExtractError> {
        if self.game_units.len() + self.ours.len() == Self::MAX_UNITS {
            return Err(ExtractError::TooManyUnits);
        }
        self.game_units.add(tree, unit, place);
        Ok(())
    }

    /// Forgets a node that was just removed from the tree, if it was a unit.
    pub(super) fn remove(&mut self, tree: &mut SceneTree, role: Role) {
        if let Role::Unit { our_position, .. } = role {
            match our_position {
                Some(position) => self.remove_our_unit(tree, position),
                None => self.game_units.count_stale_entry(),
            }
        }
    }

    fn remove_our_unit(&mut self, tree: &mut SceneTree, position: u16) {
        self.ours.remove(position.into());
        if let Some(&moved) = self.ours.get(usize::from(position)) {
            tree.set_our_position(moved, Some(position));
        }
    }
}

impl SceneTracker {
    /// Returns the id of a mesh that the game draws, or `None` if we cannot draw its unit.
    pub fn draw_id(&self, mesh: *mut Node) -> Option<DrawId> {
        let Some(mesh) = self.tree.find(mesh) else {
            return self.particles.draw_id(mesh);
        };
        let unit = self.tree.unit_of(mesh)?;
        self.can_be_ours(unit)
            .then(|| DrawId::of_mesh(unit.into(), mesh.into()))
    }

    fn can_be_ours(&self, unit: Index) -> bool {
        match self.tree.nodes[unit].class.kind {
            NodeKind::Mesh | NodeKind::BillboardNode | NodeKind::SortAdjustNode => true,
            NodeKind::ParticleSystem | NodeKind::QuadParticleSystem => {
                self.particles.can_be_ours(&self.tree, unit)
            }
            NodeKind::Node | NodeKind::Unsupported => false,
        }
    }

    /// Gives all units back to the game if the draw loop is another one, whose draws count from the last
    /// frame on.
    pub fn set_loop(&mut self, loop_id: u32) {
        if std::mem::replace(&mut self.units.loop_id, loop_id) != loop_id
            && let Some(root) = self.tree.root
        {
            self.invalidate_units_before(root, self.units.last_frame());
        }
    }

    /// Takes over what the draw thread found out by comparing a frame. Nodes that are gone are left out.
    pub fn apply_ownership_changes(&mut self, ownership_changes: &OwnershipChanges) {
        let frame = ownership_changes.frame.number;
        for change in &ownership_changes.changes {
            let tree = &mut self.tree;
            match *change {
                OwnershipChange::MeshVerified(mesh) => {
                    if let Some(mesh) = tree.index_of(mesh)
                        && let Role::Member { verified_frame } = &mut tree.nodes[mesh].role
                    {
                        *verified_frame = Some(frame);
                    }
                }
                OwnershipChange::UnitVerified(unit) => {
                    if let Some(unit) = tree.index_of(unit) {
                        self.take_unit(unit, frame);
                    }
                }
                OwnershipChange::Returned(node) => {
                    if let Some(node) = tree.index_of(node) {
                        self.invalidate_units_before(node, frame + 1);
                    }
                }
            }
        }
    }

    /// Makes the unit ours if it has not changed since the verified frame and we can draw all of it.
    fn take_unit(&mut self, unit: Index, verified_frame: u64) {
        let Role::Unit {
            our_position: None,
            changed_frame,
        } = self.tree.nodes[unit].role
        else {
            return;
        };
        if changed_frame <= verified_frame
            && self.can_be_ours(unit)
            && !self.tree.has_figure_fallback(unit)
            && !self.tree.has_pending_nodes(unit)
        {
            let position = self.units.ours.len() as u16;
            self.tree.set_our_position(unit, Some(position));
            self.units.ours.push(unit);
            self.units.game_units.count_stale_entry();
        }
    }

    /// Gives a unit back to the game, whose earlier draws still verify it. A detached unit stays ours until
    /// it is removed.
    pub(super) fn return_to_game(&mut self, unit: Index) {
        let node = &self.tree.nodes[unit];
        if let Role::Unit {
            our_position: Some(position),
            ..
        } = node.role
            && let Some(place) = node.place
        {
            self.units.game_units.drop_stale_entries(&self.tree);
            self.tree.set_our_position(unit, None);
            self.units.remove_our_unit(&mut self.tree, position);
            (self.units.game_units).add(&self.tree, unit, place);
        }
    }

    /// Gives the unit that the node is in, or all units below it, back to the game. Draws before the next
    /// frame no longer verify them.
    pub fn invalidate_units(&mut self, node: Index) {
        self.invalidate_units_before(node, self.units.next_frame);
    }

    fn invalidate_units_before(&mut self, node: Index, frame_number: u64) {
        let root = self.tree.unit_of(node).unwrap_or(node);
        let mut next = Some(root);
        while let Some(index) = next {
            next = if let Role::Unit { changed_frame, .. } = &mut self.tree.nodes[index].role {
                *changed_frame = frame_number.max(*changed_frame);
                self.return_to_game(index);
                self.tree.next_after_subtree(root, index)
            } else {
                self.tree.next_in_subtree(root, index)
            };
        }
    }

    #[cfg(test)]
    pub fn waits_for_shader(&self, mesh: *mut Node) -> bool {
        let mesh = self.tree.find(mesh);
        mesh.is_some_and(|mesh| self.tree.nodes[mesh].waits_for_shader)
    }

    #[cfg(test)]
    pub fn is_drawn_by_us(&self, mesh: *mut Node) -> bool {
        let unit = self
            .tree
            .find(mesh)
            .and_then(|mesh| self.tree.unit_of(mesh));
        unit.is_some_and(|unit| self.tree.nodes[unit].is_our_unit())
    }
}

impl SceneTree {
    fn set_our_position(&mut self, unit: Index, position: Option<u16>) {
        if let Role::Unit { our_position, .. } = &mut self.nodes[unit].role {
            *our_position = position;
        }
    }

    /// Returns the unit that the node is in or is itself, or `None` for a node above the units.
    fn unit_of(&self, index: Index) -> Option<Index> {
        self.with_ancestors(index)
            .find(|&ancestor| self.nodes[ancestor].role.is_unit())
    }

    /// Returns whether some children of the unit or below are not read or not counted yet.
    fn has_pending_nodes(&self, unit: Index) -> bool {
        let mut parts = successors(Some(unit), |&index| self.next_in_subtree(unit, index));
        parts.any(|index| self.nodes[index].child_scan != ChildScan::UpToDate)
    }

    /// Returns whether every shown mesh of the subtree was verified in the frame `since` or later.
    pub(super) fn is_subtree_verified(&self, root: Index, since: u64) -> bool {
        let Some(node) = self.nodes.get(root) else {
            return false;
        };
        let is_verified = node.class.kind != NodeKind::Mesh
            || matches!(node.role, Role::Member { verified_frame: Some(frame) } if frame >= since);
        is_verified
            && self.children(root).all(|child| {
                self.nodes[child].values.is_hidden || self.is_subtree_verified(child, since)
            })
    }

    /// Leaves the mesh alone until its unit goes to the engine, which picks a shader when it draws.
    pub fn wait_for_shader(&mut self, mesh: Index) {
        let unit = self.unit_of(mesh);
        for index in unit.into_iter().chain([mesh]) {
            self.nodes[index].waits_for_shader = true;
        }
    }

    /// Queues the meshes of a unit that wait for a shader, since the engine is about to pick one.
    pub(super) fn queue_waiting_for_shader(&mut self, unit: Index, queue: &mut VecDeque<Index>) {
        let mut next = Some(unit).filter(|unit| self.nodes[*unit].waits_for_shader);
        while let Some(index) = next {
            let node = &mut self.nodes[index];
            if std::mem::take(&mut node.waits_for_shader) && node.class.kind.is_mesh() {
                queue.push_back(index);
            }
            next = self.next_in_subtree(unit, index);
        }
    }
}
