mod checks;
mod classes;
mod edited_nodes;
mod figures;
mod game_units;
mod moving_nodes;
mod new_nodes;
mod node;
mod node_values;
mod particles;
mod poses;
mod tree;
mod units;

pub(crate) use figures::FigureTracker;
pub(crate) use particles::{ParticleMesh, ParticleSystems};
pub(crate) use poses::PoseTracker;
pub(crate) use tree::{SceneTree, SceneView};
pub(crate) use units::Units;

use crate::extract::{ExtractError, context::ExtractContext, edits::EditQueue, error::Interrupt};
use moving_nodes::MovingNodes;
use node::{ChildScan, Place, TrackedNode};
use node_values::{NodeValues, TransformBits};
use p101_engine::abi::Node;
use std::collections::VecDeque;
use thunderdome::Index;
use units::Role;

/// The scene as it was last read: the tree of nodes and what is kept about parts of it.
///
/// Methods that need several parts stand in the file of the part they are about.
pub(crate) struct SceneTracker {
    pub tree: SceneTree,
    /// Meshes to read and send, in this order. Some may have left the tree.
    pub waiting_meshes: VecDeque<Index>,
    moving_nodes: MovingNodes,
    pub poses: PoseTracker,
    pub units: Units,
    pub particles: ParticleSystems,
}

impl SceneTracker {
    pub fn new() -> Self {
        Self {
            tree: SceneTree::new(),
            waiting_meshes: VecDeque::with_capacity(SceneTree::MAX_NODES),
            moving_nodes: MovingNodes::new(),
            poses: PoseTracker::new(),
            units: Units::new(),
            particles: ParticleSystems::new(),
        }
    }

    pub fn clear(&mut self) {
        self.tree.clear();
        self.units.clear();
        self.moving_nodes.clear();
        self.waiting_meshes.clear();
        self.poses.clear();
        self.particles.clear();
    }

    /// Applies the edits, and adds the root of the world if it is new.
    pub fn begin_update(
        &mut self,
        context: &mut ExtractContext<'_>,
        edits: &mut EditQueue,
        game_root: *mut Node,
    ) -> Result<(), Interrupt> {
        self.tree.update_count = self.tree.update_count.wrapping_add(1);
        self.apply_edits(context, edits, game_root)?;
        if self.waiting_meshes.len() > self.tree.len() {
            (self.waiting_meshes).retain(|&mesh| self.tree.contains(mesh));
        }
        self.tree.begin_check_round(context.game)?;
        if self.tree.root.is_none() {
            self.tree.root = Some(self.insert_node(context, game_root, None)?);
        }
        Ok(())
    }

    /// Reads the node and sends what has changed. Returns whether a transform or a visibility was sent.
    fn update_node(
        &mut self,
        context: &mut ExtractContext<'_>,
        index: Index,
    ) -> Result<bool, ExtractError> {
        let node = &self.tree.nodes[index];
        let values = NodeValues::read(context.game, node.game_node, node.class.kind)?;
        self.set_node_values(context, index, values)
    }

    /// Takes over values that were just read. Does the same as [`Self::update_node`] with them.
    fn set_node_values(
        &mut self,
        context: &mut ExtractContext<'_>,
        index: Index,
        mut values: NodeValues,
    ) -> Result<bool, ExtractError> {
        let node = &mut self.tree.nodes[index];
        if !node.sends_transform() {
            values.local = node.values.local;
        }
        let old = std::mem::replace(&mut node.values, values);
        let (role, skin_root) = (node.role, node.skin_root);
        values.send_changes(Some(&old), index, context.stream);
        if values.name != old.name {
            self.tree.detect_figure(context, index)?;
        }
        if values.is_in_skin_bounds != old.is_in_skin_bounds {
            SceneTree::count_bone_change(index, skin_root);
        }
        let is_shown_again = old.is_hidden && !values.is_hidden;
        if values.billboard_mode != old.billboard_mode || is_shown_again && role.is_member() {
            self.invalidate_units(index);
        }
        Ok(values.local != old.local || values.is_hidden != old.is_hidden)
    }

    /// Has the transforms of the bone and of its skin root sent, and notes the root at the bone unless the
    /// bone has another one. Returns whether this root is the noted one: its
    /// [`SceneTree::bone_change_counter`] then counts the changes of the bone too.
    pub fn assign_skin_root(&mut self, bone: Index, skin_root: Index) -> bool {
        self.require_transform(bone);
        self.require_transform(skin_root);
        if let Some(current) = self.tree.nodes[bone].skin_root
            && self.tree.contains(current)
        {
            return current == skin_root;
        }
        self.tree.nodes[bone].skin_root = Some(skin_root);
        true
    }

    /// Has the transforms of the node and of all above it sent from now on. Those that may have changed
    /// since they were read join the moving nodes.
    fn require_transform(&mut self, start: Index) {
        if self.tree.nodes[start].needs_transform {
            return;
        }
        let mut next = Some(start);
        while let Some(index) = next
            && let node = &mut self.tree.nodes[index]
            && !node.needs_transform
        {
            node.needs_transform = true;
            next = node.parent();
            if node.is_complete() || node.moving_position.is_some() || node.is_moved_by_controller {
                self.moving_nodes.add(&mut self.tree, index);
            }
        }
        self.poses.invalidate_skeletons(&self.tree, start);
    }
}
