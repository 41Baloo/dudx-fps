//! Checks that a node still has its place and its class in the game.

use super::{Place, SceneTree};
use crate::{extract::ExtractError, stream::NodeKind};
use p101_engine::abi::{ChildArray, Node};
use p101_hooks::{Address, Class, GameMemory, VtableCopy};
use thunderdome::Index;

impl SceneTree {
    /// Checks the node, then reads the masters of a particle system or the children of any other.
    pub fn read_children(
        &mut self,
        game: GameMemory<'_>,
        index: Index,
    ) -> Result<ChildArray, ExtractError> {
        let game_node = self.check_place(game, index)?;
        let list = match self.nodes[index].class.kind {
            NodeKind::ParticleSystem => &game.engine().particles.masters,
            _ => &game.engine().node.children,
        };
        Ok(game.read_field(list, game_node)?)
    }

    /// Fails if the node has another number of children than we know. Not for a particle system, whose
    /// slots may share a master.
    pub fn check_child_count(
        &self,
        index: Index,
        children: &ChildArray,
    ) -> Result<(), ExtractError> {
        let node = &self.nodes[index];
        if node.class.kind != NodeKind::ParticleSystem
            && children.non_null_count != node.child_count
        {
            return Err(ExtractError::changed_without_edit(node.game_node));
        }
        Ok(())
    }

    /// Makes [`Self::check_place`] and [`Self::is_entered_by_cull`] look again, since the game may have run.
    /// Checks the root at once, which has no place.
    pub fn begin_check_round(&mut self, game: GameMemory<'_>) -> Result<(), ExtractError> {
        self.check_round = self.check_round.wrapping_add(1);
        if let Some(root) = self.root {
            self.check_class(game, root)?;
        }
        Ok(())
    }

    /// Checks place and class of the node and of all above it that this round has not checked yet.
    /// Returns the game's node.
    #[inline]
    pub fn check_place(
        &mut self,
        game: GameMemory<'_>,
        index: Index,
    ) -> Result<*mut Node, ExtractError> {
        let node = &self.nodes[index];
        let (game_node, place) = (node.game_node, node.place);
        if node.checked_round == self.check_round {
            return Ok(game_node);
        }
        let Place { parent, slot } =
            place.ok_or_else(|| ExtractError::changed_without_edit(game_node))?;
        let siblings = self.read_children(game, parent)?;
        if game.read_child(&siblings, slot)? != game_node {
            return Err(ExtractError::changed_without_edit(
                self.nodes[parent].game_node,
            ));
        }
        self.check_class(game, index)?;
        Ok(game_node)
    }

    /// Fails if the node has the vtable of another class. A copy of a class's vtable counts as that class.
    fn check_class(&mut self, game: GameMemory<'_>, index: Index) -> Result<(), ExtractError> {
        let node = &mut self.nodes[index];
        let (old, new) = (node.vtable, game.read_vtable(node.game_node)?);
        if new != old && VtableCopy::class_vtable(new) != VtableCopy::class_vtable(old) {
            let class = Class::from_vtable(game, old).and_then(Class::name);
            return Err(ExtractError::VtableChanged {
                class: class.unwrap_or_default(),
                node: Address::from_ptr(node.game_node),
                old: Address::from_ptr(old),
                new: Address::from_ptr(new),
            });
        }
        node.vtable = new;
        node.checked_round = self.check_round;
        Ok(())
    }
}
