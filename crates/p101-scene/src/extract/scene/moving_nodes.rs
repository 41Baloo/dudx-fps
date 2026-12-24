//! The nodes that every update reads, since nothing announces that they move.

use super::{NodeValues, SceneTracker, SceneTree, TrackedNode};
use crate::{
    extract::{ExtractError, context::ExtractContext, error::Interrupt},
    stream::NodeKind,
};
use p101_engine::abi::{Controller, Node};
use p101_hooks::{GameMemory, MemoryError};
use thunderdome::Index;

/// The root of the world, the billboards, the nodes that a controller or the animation of another figure
/// changes, and those that are new or changed not long ago.
pub(super) struct MovingNodes {
    nodes: Vec<MovingNode>,
    /// A node had no room.
    is_overfull: bool,
}

struct MovingNode {
    index: Index,
    game_node: *mut Node,
    kind: NodeKind,
    /// What the next read is compared with, kept here to find idle nodes without a look at the tree.
    values: NodeValues,
    idle_updates: u8,
    /// Stays in the list however long it is idle.
    is_permanent: bool,
}

#[derive(Default)]
pub(super) struct ControllerEffects {
    /// A controller that no manager updates moves the node.
    pub moves: bool,
    /// One shows and hides the node, or it has too many to tell.
    pub changes_visibility: bool,
}

impl ControllerEffects {
    const MAX_CONTROLLERS: usize = 64;

    pub fn read(game: GameMemory<'_>, node: *mut Node) -> Result<Self, MemoryError> {
        let layout = &game.engine().controller;
        let mut effects = Self::default();
        let mut controller = game.read_field(&game.engine().node.first_controller, node)?;
        for _ in 0..Self::MAX_CONTROLLERS {
            if controller.is_null() {
                return Ok(effects);
            }
            let vtable = game.read_vtable(controller)?;
            effects.changes_visibility |= vtable == layout.visibility_vtable.address();
            effects.moves |= vtable == layout.transform_vtable.address()
                && game.read_field(&layout.flags, controller)? & Controller::MANAGED == 0;
            controller = game.read_field(&layout.next, controller)?;
        }
        effects.changes_visibility = true;
        Ok(effects)
    }
}

impl MovingNodes {
    const MAX_NODES: usize = 1 << 15;
    const MAX_IDLE_UPDATES: u8 = u8::MAX;
    const PREFETCH_DISTANCE: usize = 16;

    pub(super) fn new() -> Self {
        Self {
            nodes: Vec::with_capacity(Self::MAX_NODES),
            is_overfull: false,
        }
    }

    pub(super) fn clear(&mut self) {
        self.nodes.clear();
        self.is_overfull = false;
    }

    /// Has every update read the node until it was idle for long, and compare it with what was last
    /// sent. A node in a skeleton is left to the poses.
    pub(super) fn add(&mut self, tree: &mut SceneTree, index: Index) {
        if tree.nodes[index].skeleton_position.is_none() {
            self.insert(tree, index, false);
        }
    }

    /// Has every update read the node from now on, also in a skeleton.
    pub(super) fn add_permanently(&mut self, tree: &mut SceneTree, index: Index) {
        self.insert(tree, index, true);
    }

    /// Has the next update compare the node with what was last sent, if it is in the list.
    pub(super) fn compare_anew(&mut self, node: &TrackedNode) {
        if let Some(position) = node.moving_position {
            self.nodes[usize::from(position)].values = node.values;
        }
    }

    fn insert(&mut self, tree: &mut SceneTree, index: Index, is_permanent: bool) {
        let node = &mut tree.nodes[index];
        self.compare_anew(node);
        if let Some(position) = node.moving_position {
            self.nodes[usize::from(position)].is_permanent |= is_permanent;
        } else if self.nodes.len() == Self::MAX_NODES {
            self.is_overfull = true;
        } else {
            node.moving_position = Some(self.nodes.len() as u16);
            self.nodes.push(MovingNode {
                index,
                game_node: node.game_node,
                kind: node.class.kind,
                values: node.values,
                idle_updates: 0,
                is_permanent,
            });
        }
    }

    pub(super) fn remove(&mut self, tree: &mut SceneTree, position: u16) {
        let removed = self.nodes.swap_remove(position.into());
        if let Some(node) = tree.nodes.get_mut(removed.index) {
            node.moving_position = None;
        }
        if let Some(moved) = self.nodes.get(usize::from(position)) {
            tree.nodes[moved.index].moving_position = Some(position);
        }
    }
}

impl SceneTracker {
    /// Reads the nodes that can move and sends what has changed. Fails if one of them has no place in
    /// the list.
    pub fn update_moving_nodes(
        &mut self,
        context: &mut ExtractContext<'_>,
    ) -> Result<(), Interrupt> {
        if self.moving_nodes.is_overfull {
            return Err(ExtractError::TooManyMovingNodes.into());
        }
        let mut position = 0;
        while position < self.moving_nodes.nodes.len() {
            context.budget.step()?;
            let ahead = position + MovingNodes::PREFETCH_DISTANCE;
            if let Some(ahead) = self.moving_nodes.nodes.get(ahead) {
                NodeValues::prefetch(context.game, ahead.game_node);
                if ahead.idle_updates == 0 {
                    self.tree.prefetch_tracked_node(context.game, ahead.index);
                }
            }
            if self.update_moving_node(context, position)? {
                position += 1;
            } else {
                self.moving_nodes.remove(&mut self.tree, position as u16);
            }
        }
        Ok(())
    }

    /// Reads a node and sends what has changed. Returns whether it stays in the list, as a permanent one
    /// always does. Another leaves if it was idle for long, unless a controller moves it and its transform
    /// is needed, or if it changes while it is in a skeleton.
    fn update_moving_node(
        &mut self,
        context: &mut ExtractContext<'_>,
        position: usize,
    ) -> Result<bool, ExtractError> {
        let node = &mut self.moving_nodes.nodes[position];
        let (index, game_node) = (node.index, node.game_node);
        let values = NodeValues::read(context.game, game_node, node.kind)?;
        let was_idle_long =
            !node.is_permanent && node.idle_updates == MovingNodes::MAX_IDLE_UPDATES;
        node.idle_updates = node.idle_updates.saturating_add(1);
        if values == node.values && !was_idle_long {
            return Ok(true);
        }
        node.values = values;
        if !node.is_permanent && self.tree.nodes[index].skeleton_position.is_some() {
            return Ok(false);
        }
        if self.set_node_values(context, index, values)?
            || was_idle_long
                && self.tree.nodes[index].needs_transform
                && ControllerEffects::read(context.game, game_node)?.moves
        {
            self.moving_nodes.nodes[position].idle_updates = 0;
            return Ok(true);
        }
        Ok(!was_idle_long)
    }
}
