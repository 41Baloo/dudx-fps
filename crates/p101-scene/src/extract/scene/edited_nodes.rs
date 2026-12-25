//! The game's edits of the scene, applied to our tree.

use super::{ChildScan, Role, SceneTracker, SceneTree};
use crate::{
    extract::{
        ExtractError,
        context::ExtractContext,
        edits::{Edit, EditQueue},
        error::Interrupt,
    },
    stream::{NodeDestroyed, NodeId},
};
use p101_engine::abi::Node;
use thunderdome::Index;

impl SceneTracker {
    /// Removes the nodes that the edits detached, or all if the world has another root, and notes where to
    /// look for new ones.
    pub fn apply_edits(
        &mut self,
        context: &mut ExtractContext<'_>,
        edits: &mut EditQueue,
        game_root: *mut Node,
    ) -> Result<(), Interrupt> {
        edits.check()?;
        self.remove_detached(context)?;
        if let Some(root) = self.tree.root
            && self.tree.nodes[root].game_node != game_root
        {
            self.tree.detach(root);
        }
        loop {
            self.remove_detached(context)?;
            context.budget.step()?;
            let Some(edit) = edits.pop()? else {
                return Ok(());
            };
            self.apply_edit(edit)?;
        }
    }

    /// Takes the child out of the tree and has the parent searched for it. An edit is recorded
    /// before the game makes it and does not tell whether the child stays. So the parent that the
    /// child had until now is searched too: it keeps the child if the game asked another one to drop it.
    fn apply_edit(&mut self, edit: Edit) -> Result<(), ExtractError> {
        let [parent, child] = [edit.parent, edit.child].map(|node| self.tree.find_address(node));
        if parent.or(child).is_none() {
            return Ok(());
        }
        if edit.is_on_other_thread {
            return Err(ExtractError::EditOnOtherThread(edit.parent));
        }
        let old_parent = child.and_then(|child| self.tree.nodes[child].parent());
        let old_parent = old_parent.filter(|_| old_parent != parent);
        if let Some(child) = child {
            self.tree.detach(child);
        }
        for parent in parent.into_iter().chain(old_parent) {
            if self.tree.nodes[parent].role != Role::AboveUnits {
                self.invalidate_units(parent);
            }
            self.tree.add_edited_parent(parent)?;
        }
        Ok(())
    }

    /// Removes the detached nodes, children before their parent. The time is checked after each
    /// step, so every update gets further.
    fn remove_detached(&mut self, context: &mut ExtractContext<'_>) -> Result<(), Interrupt> {
        while let Some(index) = self.tree.first_detached {
            if let Some(child) = self.tree.nodes[index].first_child {
                self.tree.detach(child);
            } else {
                self.tree.first_detached = self.tree.nodes[index].next_sibling;
                self.remove_node(index);
                let node = NodeId::from(index);
                context.stream.push(&NodeDestroyed { node });
            }
            context.budget.step()?;
        }
        Ok(())
    }

    fn remove_node(&mut self, index: Index) {
        let removed = self.tree.remove(index);
        self.units.remove(&mut self.tree, removed.role);
        if let Some(position) = removed.moving_position {
            self.moving_nodes.remove(&mut self.tree, position);
        }
        if removed.class.kind.has_particles() {
            self.particles.remove(index);
        }
        if let Some(skeleton) = removed.skeleton_position {
            self.remove_skeleton(skeleton);
        }
        SceneTree::count_bone_change(index, removed.skin_root);
    }
}

impl SceneTree {
    /// Has the parent searched for new children, from the first slot on.
    fn add_edited_parent(&mut self, parent: Index) -> Result<(), ExtractError> {
        let scan = &mut self.nodes[parent].child_scan;
        if let ChildScan::New { next_slot } | ChildScan::Edited { next_slot } = scan {
            *next_slot = 0;
            return Ok(());
        }
        if self.edited_parents.len() == Self::MAX_EDITED_PARENTS {
            return Err(ExtractError::TooManyEditedParents);
        }
        *scan = ChildScan::Edited { next_slot: 0 };
        self.edited_parents.push_back(parent);
        Ok(())
    }
}
