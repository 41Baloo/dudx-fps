//! The reading of nodes that are new to the tree.

use super::{ChildScan, Place, SceneTracker, TrackedNode, Units, moving_nodes::ControllerEffects};
use crate::{
    extract::{ExtractError, context::ExtractContext, error::Interrupt},
    stream::{NodeAttached, NodeCreated, NodeId, NodeKind, StreamSender},
};
use p101_engine::abi::Node;
use thunderdome::Index;

impl SceneTracker {
    /// How many nodes an update adds to a complete scene, so few that the next split can put all new units
    /// in order.
    const NEW_NODES_PER_UPDATE: usize = Units::MAX_SORTED_PER_FRAME / 8;

    /// Adds nodes until the tree has all of them or the update has read enough.
    pub fn add_new_nodes(&mut self, context: &mut ExtractContext<'_>) -> Result<(), Interrupt> {
        let max_nodes = if self.tree.complete_root().is_some() {
            self.tree.len() + Self::NEW_NODES_PER_UPDATE
        } else {
            usize::MAX
        };
        while self.tree.len() < max_nodes
            && !context.stream.is_batch_large()
            && self.add_next_node(context)?
        {}
        Ok(())
    }

    /// Adds a node or finishes a parent. Returns whether there was anything left to do.
    fn add_next_node(&mut self, context: &mut ExtractContext<'_>) -> Result<bool, Interrupt> {
        context.budget.step()?;
        let new_parent = self.tree.new_parents.last();
        let Some(&parent) = new_parent.or(self.tree.edited_parents.front()) else {
            return Ok(false);
        };
        if self.tree.contains(parent) && self.insert_next_child(context, parent)? {
            return Ok(true);
        }
        let is_new = self.tree.new_parents.pop().is_some();
        if !is_new {
            self.tree.edited_parents.pop_front();
        }
        if !self.tree.contains(parent) {
            return Ok(true);
        }
        if is_new {
            self.complete_node(parent, context.stream);
        } else {
            self.tree.nodes[parent].child_scan = ChildScan::UpToDate;
            self.check_node(context, parent)?;
        }
        Ok(true)
    }

    /// Adds the next child that is not in the tree. Returns `false` if the tree has all of them.
    ///
    /// The search does not look at the time, so that it gets to its end even if an edit in every frame has it
    /// begin anew.
    fn insert_next_child(
        &mut self,
        context: &mut ExtractContext<'_>,
        parent: Index,
    ) -> Result<bool, ExtractError> {
        let children = self.tree.read_children(context.game, parent)?;
        while let node = &mut self.tree.nodes[parent]
            && node.child_count != children.non_null_count
            && let ChildScan::New { next_slot } | ChildScan::Edited { next_slot } =
                &mut node.child_scan
            && *next_slot < children.len
        {
            let slot = *next_slot;
            *next_slot += 1;
            let child = context.game.read_child(&children, slot)?;
            if !child.is_null() && self.tree.find(child).is_none() {
                self.insert_node(context, child, Some(Place { parent, slot }))?;
                return Ok(true);
            }
        }
        self.tree.check_child_count(parent, &children)?;
        Ok(false)
    }

    /// Adds the node to the tree and sends all that is known of it. It is attached once all below
    /// it are read.
    pub(super) fn insert_node(
        &mut self,
        context: &mut ExtractContext<'_>,
        game_node: *mut Node,
        place: Option<Place>,
    ) -> Result<Index, ExtractError> {
        let index = self.tree.insert(context.game, game_node, place)?;
        let TrackedNode {
            class,
            role,
            values,
            ..
        } = self.tree.nodes[index];
        if role.is_unit()
            && let Some(place) = place
        {
            self.units.add(&self.tree, index, place)?;
            if class.kind.has_particles() {
                self.particles.add(index);
            }
        }
        let node = NodeId::from(index);
        let kind = class.kind;
        context.stream.push(&NodeCreated { node, kind });
        values.send_changes(None, index, context.stream);
        self.tree.detect_figure(context, index)?;
        let effects = ControllerEffects::read(context.game, game_node)?;
        self.tree.nodes[index].is_moved_by_controller = effects.moves;
        if kind != NodeKind::Node {
            self.require_transform(index);
        }
        if place.is_none() || kind == NodeKind::BillboardNode || effects.changes_visibility {
            self.moving_nodes.add_permanently(&mut self.tree, index);
        }
        if kind.is_mesh() {
            self.waiting_meshes.push_back(index);
        }
        if class.can_have_children {
            self.tree.new_parents.push(index);
        } else {
            self.complete_node(index, context.stream);
        }
        Ok(index)
    }

    /// Attaches the node to its parent in the mirror, now that all below it is read.
    fn complete_node(&mut self, index: Index, stream: &mut StreamSender) {
        self.tree.nodes[index].child_scan = ChildScan::UpToDate;
        self.track_if_outside_target(index);
        let Some(Place { parent, slot }) = self.tree.nodes[index].place else {
            return;
        };
        if self.tree.nodes[parent].is_complete() {
            self.moving_nodes.add(&mut self.tree, index);
            self.poses.invalidate_skeletons(&self.tree, parent);
        }
        if self.tree.nodes[index].role.is_member() {
            self.invalidate_units(index);
        }
        stream.push(&NodeAttached {
            node: NodeId::from(index),
            parent: NodeId::from(parent),
            child_slot: slot,
        });
    }
}
