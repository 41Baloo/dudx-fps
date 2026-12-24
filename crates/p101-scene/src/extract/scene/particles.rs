//! The particles of a system: each is a quad, or a copy of one of the system's masters at a transform of its
//! own.

mod meshes;
mod reader;

pub(crate) use meshes::ParticleMesh;

use super::{Role, SceneTracker, SceneTree, SceneView};
use crate::{
    FrustumPlanes, Simulation,
    extract::{ExtractError, clock::Budget, context::ExtractContext, error::Interrupt},
    stream::{BoundingSphere, NodeKind, Particle, Particles, QuadParticles, Transform},
    world_split::DrawId,
};
use arrayvec::ArrayVec;
use meshes::ParticleMeshes;
use p101_engine::abi::Node;
use reader::ParticleReader;
use thunderdome::Index;

type Masters = ArrayVec<Index, { ParticleSystems::MAX_MASTERS }>;

struct ParticleSystem {
    node: Index,
    state: SystemState,
}

/// How far a particle system is in this frame.
enum SystemState {
    /// The game has not been asked to finish the simulation, or there is none.
    Unfinished,
    /// Finished, but not sent.
    Ready,
    /// Sent, with the masters that the particles repeat. Quads repeat none.
    Sent(Masters),
}

impl ParticleSystem {
    /// Returns whether the system was sent in this frame and each master that its particles repeat was
    /// verified since the system last changed.
    fn can_be_ours(&self, tree: &SceneTree) -> bool {
        let SystemState::Sent(masters) = &self.state else {
            return false;
        };
        let Role::Unit { changed_frame, .. } = tree.nodes[self.node].role else {
            return false;
        };
        let is_verified = |&master| tree.is_subtree_verified(master, changed_frame);
        masters.iter().all(is_verified)
    }
}

/// The particle systems of the scene and the game's meshes for their particles.
pub(crate) struct ParticleSystems {
    systems: Vec<ParticleSystem>,
    /// How many systems were already looked at in this frame for a simulation to finish.
    checked_count: usize,
    reader: ParticleReader,
    meshes: ParticleMeshes,
}

impl ParticleSystems {
    const MAX_SYSTEMS: usize = 1 << 10;
    const MAX_MASTERS: usize = 16;

    pub(super) fn new() -> Self {
        const {
            assert!(SceneTree::MAX_NODES <= 1 << DrawId::SLOT_BITS);
            assert!(ParticleReader::MAX_PARTICLES <= 1 << (u32::BITS - DrawId::SLOT_BITS));
        }
        Self {
            systems: Vec::with_capacity(Self::MAX_SYSTEMS),
            checked_count: 0,
            reader: ParticleReader::new(),
            meshes: ParticleMeshes::new(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.systems.clear();
        self.meshes.clear();
    }

    pub fn begin_frame(&mut self) {
        self.checked_count = 0;
        self.meshes.clear();
        for system in &mut self.systems {
            system.state = SystemState::Unfinished;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.systems.is_empty()
    }

    /// Adds a system, or leaves it to the game if there is no room.
    pub(super) fn add(&mut self, node: Index) {
        if self.systems.len() == Self::MAX_SYSTEMS {
            return;
        }
        self.systems.push(ParticleSystem {
            node,
            state: SystemState::Unfinished,
        });
        if self.systems.len() == Self::MAX_SYSTEMS {
            tracing::warn!(
                "scene: particle systems after the first {} are left to the game",
                Self::MAX_SYSTEMS
            );
        }
    }

    pub(super) fn remove(&mut self, node: Index) {
        self.systems.retain(|system| system.node != node);
    }

    pub fn meshes(&self) -> &[ParticleMesh] {
        self.meshes.as_slice()
    }

    pub(super) fn draw_id(&self, mesh: *mut Node) -> Option<DrawId> {
        self.meshes.draw_id(mesh)
    }

    pub(super) fn can_be_ours(&self, tree: &SceneTree, system: Index) -> bool {
        let system = self.systems.iter().find(|it| it.node == system);
        system.is_some_and(|system| system.can_be_ours(tree))
    }

    /// Sends the particles of a system and returns their masters, or `None` if only the game can
    /// draw it.
    fn send_system(
        &mut self,
        tree: &mut SceneTree,
        context: &mut ExtractContext<'_>,
        system: Index,
    ) -> Result<Option<Masters>, Interrupt> {
        context.budget.check()?;
        let game = context.game;
        let layout = &game.engine().node;
        let game_node = tree.check_place(game, system)?;
        let arrays = game.read_field(&game.engine().particles.arrays, game_node)?;
        let bound = BoundingSphere::try_new(game.read_field(&layout.world_bound, game_node)?);
        let Some(bound) = bound.filter(|it| it.radius > 0.0 || arrays.count == 0) else {
            return Ok(None);
        };
        if arrays.count as usize > ParticleReader::MAX_PARTICLES {
            return Ok(None);
        }
        if tree.is_quad_system(system) {
            let Some(particles) = self.reader.read_quads(game, &arrays)? else {
                return Ok(None);
            };
            context.stream.push(&QuadParticles {
                system: system.into(),
                bound,
                world: Transform::from_array(game.read_field_as(&layout.world, game_node)?),
                particles,
            });
            return Ok(Some(Masters::new()));
        }
        let copies = if tree.nodes[system].is_our_unit() {
            None
        } else {
            let copies = game.read_field(&layout.children, arrays.tree_parent)?;
            if u32::from(copies.non_null_count) != arrays.count {
                return Ok(None);
            }
            Some(copies)
        };
        let master_slots = tree.read_children(game, system)?.len;
        let Some(particles) = self.reader.read_particles(game, &arrays, master_slots)? else {
            return Ok(None);
        };
        let Some(masters) = tree.find_masters(system, particles) else {
            return Ok(None);
        };
        if let Some(copies) = copies
            && !(self.meshes).add_copies(tree, game, system, particles, &copies)?
        {
            return Ok(None);
        }
        let world = game.read_field_as(&layout.world, arrays.tree_parent)?;
        context.stream.push(&Particles {
            system: system.into(),
            bound,
            world: Transform::from_array(world),
            has_rotations: arrays.has_rotations(),
            particles,
        });
        Ok(Some(masters))
    }
}

impl SceneTracker {
    /// Returns a simulation that the game still has to finish before the next system in view can be
    /// read, or `None` once none is left or the time is up.
    pub fn next_simulation(
        &mut self,
        view: SceneView<'_>,
        budget: &mut Budget,
    ) -> Result<Option<Simulation>, ExtractError> {
        let Self {
            tree, particles, ..
        } = self;
        tree.begin_check_round(view.game)?;
        while let Some(system) = particles.systems.get_mut(particles.checked_count)
            && budget.step().is_ok()
        {
            particles.checked_count += 1;
            if !tree.is_complete_and_in_view(view, system.node)? {
                continue;
            }
            let game_node = tree.check_place(view.game, system.node)?;
            if let Some(simulation) = Simulation::find(view.game, game_node)? {
                if budget.check().is_err() {
                    break;
                }
                system.state = SystemState::Ready;
                return Ok(Some(simulation));
            }
        }
        Ok(None)
    }

    /// Sends the particles of the systems in view. Gives those back to the game that are not finished, that
    /// the mirror still takes for hidden, that we cannot draw or that have an unverified master.
    pub fn send_particles(
        &mut self,
        context: &mut ExtractContext<'_>,
        frustum: &FrustumPlanes,
    ) -> Result<(), Interrupt> {
        let game = context.game;
        let view = SceneView { game, frustum };
        for position in 0..self.particles.systems.len() {
            context.budget.step()?;
            let ParticleSystem { node, ref state } = self.particles.systems[position];
            let is_finished = !matches!(state, SystemState::Unfinished);
            if !self.tree.is_complete_and_in_view(view, node)? {
                continue;
            }
            if !is_finished || !self.tree.is_shown(node) {
                self.return_to_game(node);
                continue;
            }
            let masters = (self.particles).send_system(&mut self.tree, context, node)?;
            let is_sent = masters.is_some();
            let system = &mut self.particles.systems[position];
            system.state = masters.map_or(SystemState::Ready, SystemState::Sent);
            if !is_sent {
                self.invalidate_units(node);
            } else if !system.can_be_ours(&self.tree) {
                self.return_to_game(node);
            }
        }
        self.particles.meshes.sort();
        Ok(())
    }
}

impl SceneTree {
    /// Returns whether all nodes of the subtree are read, and the engine's cull gets to its root.
    fn is_complete_and_in_view(
        &mut self,
        view: SceneView<'_>,
        root: Index,
    ) -> Result<bool, ExtractError> {
        let node = &self.nodes[root];
        Ok(node.is_complete()
            && view.visible_bound(node.game_node)?.is_some()
            && self.is_reached_by_cull(view, root)?)
    }

    /// Returns the masters that the particles repeat, or `None` if one is missing or there are too many.
    fn find_masters(&self, system: Index, particles: &[Particle]) -> Option<Masters> {
        let mut masters = Masters::new();
        for particle in particles {
            let master = self.child_at(system, particle.child_slot)?;
            if !masters.contains(&master) {
                masters.try_push(master).ok()?;
            }
        }
        Some(masters)
    }

    pub fn is_in_particle_system(&self, index: Index) -> bool {
        self.nodes[index].is_in_particle_system
    }

    pub fn is_quad_system(&self, index: Index) -> bool {
        self.nodes[index].class.kind == NodeKind::QuadParticleSystem
    }

    /// Yields the nodes of the game from a mesh in a particle system up to the root of its master.
    pub fn nodes_up_to_master(&self, mesh: Index) -> impl Iterator<Item = *mut Node> {
        let nodes = self.with_ancestors(mesh).map(|node| &self.nodes[node]);
        let nodes = nodes.take_while(|node| node.class.kind != NodeKind::ParticleSystem);
        nodes.map(|node| node.game_node)
    }
}
