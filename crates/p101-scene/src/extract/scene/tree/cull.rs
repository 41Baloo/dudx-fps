//! What the engine's cull reaches, as hidden nodes and bounds decide.

use super::SceneTree;
use crate::{
    FrustumPlanes,
    extract::{ExtractError, scene::node::CullCheck},
    stream::NodeKind,
};
use p101_engine::abi::Node;
use p101_hooks::{GameMemory, MemoryError};
use thunderdome::Index;

/// The game's memory and the view that the engine is about to cull the scene for.
#[derive(Clone, Copy)]
pub(crate) struct SceneView<'a> {
    pub game: GameMemory<'a>,
    pub frustum: &'a FrustumPlanes,
}

impl SceneView<'_> {
    /// Returns the world bound of the node, or `None` if it is hidden or out of view. The nodes above it are
    /// not looked at.
    pub fn visible_bound(self, node: *mut Node) -> Result<Option<[f32; 4]>, MemoryError> {
        let layout = &self.game.engine().node;
        if self.game.read_field(&layout.flags, node)? & Node::HIDDEN != 0 {
            return Ok(None);
        }
        let bound = self.game.read_field(&layout.world_bound, node)?;
        Ok(Some(bound).filter(|bound| self.frustum.intersects(*bound)))
    }
}

impl SceneTree {
    /// Returns whether the cull gets to this node through its ancestors.
    pub fn is_reached_by_cull(
        &mut self,
        view: SceneView<'_>,
        index: Index,
    ) -> Result<bool, ExtractError> {
        match self.nodes[index].parent() {
            Some(parent) => self.is_entered_by_cull(view, parent),
            None => Ok(true),
        }
    }

    /// Returns whether the cull gets to this node and goes on to its children. It does not enter an
    /// empty bound.
    pub fn is_entered_by_cull(
        &mut self,
        view: SceneView<'_>,
        index: Index,
    ) -> Result<bool, ExtractError> {
        let last = self.nodes[index].cull;
        if last.round == self.check_round {
            return Ok(last.is_entered);
        }
        let is_entered = self.is_reached_by_cull(view, index)?
            && view
                .visible_bound(self.nodes[index].game_node)?
                .is_some_and(|[.., radius]| radius != 0.0);
        self.nodes[index].cull = CullCheck {
            round: self.check_round,
            is_entered,
        };
        Ok(is_entered)
    }

    /// Returns whether neither the node nor one above it is hidden. The flag of a particle system's
    /// masters does not count.
    pub fn is_shown(&self, index: Index) -> bool {
        !self.with_ancestors(index).any(|ancestor| {
            let node = &self.nodes[ancestor];
            let is_master = || {
                node.parent()
                    .is_some_and(|parent| self.nodes[parent].class.kind == NodeKind::ParticleSystem)
            };
            node.values.is_hidden && !is_master()
        })
    }

    /// Returns whether the mesh or its parent is hidden, a cheap test that finds most hidden meshes.
    /// Always `false` inside a particle system.
    pub fn is_self_or_parent_hidden(&self, mesh: Index) -> bool {
        let node = &self.nodes[mesh];
        let is_parent_hidden = || {
            node.parent()
                .is_some_and(|parent| self.nodes[parent].values.is_hidden)
        };
        (node.values.is_hidden || is_parent_hidden()) && !node.is_in_particle_system
    }
}
