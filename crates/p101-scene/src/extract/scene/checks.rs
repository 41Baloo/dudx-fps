//! Checks of a few nodes in every update, in turn, for changes that nothing announced.

use super::{ChildScan, SceneTracker};
use crate::extract::{ExtractError, context::ExtractContext, error::Interrupt};
use thunderdome::Index;

impl SceneTracker {
    const CHECKED_UNITS_PER_UPDATE: usize = 256;
    const CHECKED_NODES_PER_UPDATE: u32 = 256;
    /// Updates between two checks of a node in one of our units.
    const CHECK_INTERVAL: u32 = 8;

    /// Checks the next nodes in turn.
    pub fn check_nodes(&mut self, context: &mut ExtractContext<'_>) -> Result<(), Interrupt> {
        for _ in 0..Self::CHECKED_NODES_PER_UPDATE.min(self.tree.nodes.slot_count()) {
            context.budget.step()?;
            if let Some(index) = self.tree.nodes.next_index() {
                self.check_node(context, index)?;
            }
        }
        Ok(())
    }

    /// Checks the next of our units in turn, each with all nodes above and below it.
    pub fn check_our_units(&mut self, context: &mut ExtractContext<'_>) -> Result<(), Interrupt> {
        for _ in 0..Self::CHECKED_UNITS_PER_UPDATE.min(self.units.ours().len()) {
            context.budget.step()?;
            let Some(unit) = self.units.next_our_unit() else {
                continue;
            };
            let mut ancestor = Some(unit);
            while let Some(index) = ancestor {
                self.check_node_if_due(context, index)?;
                ancestor = self.tree.nodes[index].parent();
            }
            let mut descendant = self.tree.next_in_subtree(unit, unit);
            while let Some(index) = descendant {
                self.check_node_if_due(context, index)?;
                descendant = self.tree.next_in_subtree(unit, index);
            }
        }
        Ok(())
    }

    fn check_node_if_due(
        &mut self,
        context: &mut ExtractContext<'_>,
        index: Index,
    ) -> Result<(), Interrupt> {
        let last_check = self.tree.nodes[index].last_check;
        if self.tree.update_count.wrapping_sub(last_check) >= Self::CHECK_INTERVAL {
            context.budget.step()?;
            self.check_node(context, index)?;
        }
        Ok(())
    }

    /// Fails if the place, the class or the number of children of the node changed without an edit. Also
    /// updates its values, except for a moving node, and adds it to the moving ones if it moved.
    pub(super) fn check_node(
        &mut self,
        context: &mut ExtractContext<'_>,
        index: Index,
    ) -> Result<(), ExtractError> {
        self.tree.check_place(context.game, index)?;
        let node = &mut self.tree.nodes[index];
        node.last_check = self.tree.update_count;
        if node.class.can_have_children && node.child_scan == ChildScan::UpToDate {
            let children = self.tree.read_children(context.game, index)?;
            self.tree.check_child_count(index, &children)?;
        }
        if self.tree.nodes[index].moving_position.is_none() && self.update_node(context, index)? {
            self.moving_nodes.add(&mut self.tree, index);
        }
        Ok(())
    }
}
