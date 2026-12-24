//! The meshes that the game draws for particles, so that its draws can be compared with ours.

use crate::{
    extract::scene::SceneTree,
    stream::{NodeId, NodeKind, Particle},
    world_split::DrawId,
};
use p101_engine::abi::{ChildArray, Node};
use p101_hooks::{GameMemory, MemoryError, VtableCopy};
use thunderdome::Index;

/// A mesh that the game draws for a particle.
#[derive(Clone, Copy)]
pub(crate) struct ParticleMesh {
    pub game_node: *mut Node,
    pub system: Index,
    particle: usize,
    /// Our node that this one repeats: the master of the particle or one below it.
    pub original: Index,
}

/// The meshes of all systems in this frame, by address once [`Self::sort`] was called.
pub(super) struct ParticleMeshes {
    meshes: Vec<ParticleMesh>,
}

impl ParticleMeshes {
    const MAX_MESHES: usize = 1 << 14;

    pub fn new() -> Self {
        Self {
            meshes: Vec::with_capacity(Self::MAX_MESHES),
        }
    }

    pub fn clear(&mut self) {
        self.meshes.clear();
    }

    pub fn as_slice(&self) -> &[ParticleMesh] {
        &self.meshes
    }

    pub fn sort(&mut self) {
        self.meshes.sort_unstable_by_key(|mesh| mesh.game_node);
    }

    pub fn draw_id(&self, mesh: *mut Node) -> Option<DrawId> {
        let position = (self.meshes).binary_search_by_key(&mesh, |mesh| mesh.game_node);
        let mesh = &self.meshes[position.ok()?];
        let [system, original] = [mesh.system, mesh.original].map(NodeId::from);
        Some(DrawId::of_particle(system, mesh.particle, original))
    }

    /// Adds the meshes of the game's copies, which are one for each particle and in their order. Returns
    /// `false` and adds none if a copy differs from its master or there is no room.
    pub fn add_copies(
        &mut self,
        tree: &SceneTree,
        game: GameMemory<'_>,
        system: Index,
        particles: &[Particle],
        copies: &ChildArray,
    ) -> Result<bool, MemoryError> {
        let first = self.meshes.len();
        for (index, particle) in particles.iter().enumerate() {
            let is_added = match tree.child_at(system, particle.child_slot) {
                Some(original) => {
                    let copy = ParticleMesh {
                        game_node: game.read_child(copies, index as u16)?,
                        system,
                        particle: index,
                        original,
                    };
                    self.add(tree, game, copy)?
                }
                None => false,
            };
            if !is_added {
                self.meshes.truncate(first);
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Adds the meshes at and below a copy. Returns `false` if it differs from its original or there is
    /// no room.
    fn add(
        &mut self,
        tree: &SceneTree,
        game: GameMemory<'_>,
        copy: ParticleMesh,
    ) -> Result<bool, MemoryError> {
        let original = &tree.nodes[copy.original];
        if copy.game_node.is_null()
            || VtableCopy::class_vtable(game.read_vtable(copy.game_node)?)
                != VtableCopy::class_vtable(original.vtable)
        {
            return Ok(false);
        }
        if original.class.kind == NodeKind::Mesh {
            let has_room = self.meshes.len() < Self::MAX_MESHES;
            if has_room {
                self.meshes.push(copy);
            }
            return Ok(has_room);
        }
        let children = game.read_field(&game.engine().node.children, copy.game_node)?;
        if children.non_null_count != original.child_count {
            return Ok(false);
        }
        for child in tree.children(copy.original) {
            let slot = tree.nodes[child].place.map_or(0, |place| place.slot);
            let child_copy = ParticleMesh {
                game_node: game.read_child(&children, slot)?,
                original: child,
                ..copy
            };
            if !self.add(tree, game, child_copy)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
