//! Particle systems whose particles are small trees of nodes. The trees are updated only when a
//! view comes to the system, so its bound is computed from the positions of the particles.

#[cfg(test)]
mod tests;

use crate::cut::{Cut, CutError};
use glam::{Mat3, Vec3};
use p101_engine::abi::{
    BoundUpdater, CullNode, Culler, Node, UpdateNode, UpdateProcess, mesh::ParticleArrays,
};
use p101_hooks::{Address, Decision, Game, MemoryError, Walker, hook_site};
use p101_scene::Simulation;
use std::array::from_fn;

pub(crate) static CUT: Cut = Cut::new("particles").with_hooks(|hooks| {
    hooks.add(|e| &e.particles.cull, CullSystem::site())?;
    hooks.add(|e| &e.particles.update_bound, UpdateBound::site())?;
    hooks.add(|e| &e.particles.update_trees, UpdateTrees::site())
});

hook_site!(
    UpdateTrees(system: *mut Node, process: *mut UpdateProcess),
    walker before Particles::before_update_trees, through Particles::update_or_store_time
);
hook_site!(
    CullSystem(system: *mut Node, culler: *mut Culler),
    game before Particles::before_cull, through Particles::update_and_cull
);
hook_site!(
    UpdateBound(updater: *mut BoundUpdater, system: *mut Node),
    walker before Particles::before_update_bound
);

/// An update of the trees that was put off, with our copy of the game's [`UpdateProcess`].
#[derive(Clone, Copy)]
struct DelayedUpdate {
    simulation: Simulation,
    update_trees: UpdateNode,
    process: UpdateProcess,
}

struct Particles;

impl Particles {
    /// Puts the update off if we know that only the simulation affects the trees. The system then
    /// only stores the time.
    fn before_update_trees(
        walker: Walker<'_>,
        system: *mut Node,
        _: *mut UpdateProcess,
    ) -> Decision<Option<UpdateNode>, ()> {
        Decision::Forward(CUT.run(|| {
            let engine = walker.engine();
            let store_time = engine.map(|e| &e.particles.store_time);
            let simulation = Simulation::find(*walker, system)?;
            Ok(simulation.map(|_| store_time.function()))
        }))
    }

    /// # Safety
    /// Only [`UpdateTrees`] may call this, with the game's own arguments.
    unsafe fn update_or_store_time(
        store_time: Option<UpdateNode>,
        original: UpdateNode,
        system: *mut Node,
        process: *mut UpdateProcess,
    ) {
        unsafe { store_time.unwrap_or(original)(system, process) }
    }

    fn before_cull(
        game: Game<'_>,
        system: *mut Node,
        _: *mut Culler,
    ) -> Decision<Option<DelayedUpdate>, ()> {
        Decision::Forward(CUT.run(|| Self::prepare(game, system)))
    }

    /// Returns the update of the trees for the time that the system has stored, or `None` if
    /// anything but the simulation may affect them. The update gets the flags of the scene's walk,
    /// because the game's process has those of whatever it updated last.
    fn prepare(game: Game<'_>, system: *mut Node) -> Result<Option<DelayedUpdate>, CutError> {
        let engine = game.engine();
        let Some(simulation) = Simulation::find(**game, system)? else {
            return Ok(None);
        };
        let game_process = game.read_global(&engine.update_process.instance)?;
        let vtable = game.read_vtable(game_process)?;
        if vtable != engine.update_process.start_jobs.vtable() {
            return Err(CutError::UnknownVtable(Address::from_ptr(vtable)));
        }
        let mut process = game.read(game_process)?;
        process.time = game.read_field(&engine.particles.time, system)?;
        process.runs_controllers = 1;
        process.submits_modifiers = 1;
        Ok(Some(DelayedUpdate {
            simulation,
            update_trees: engine.map(|e| &e.particles.update_trees.target).function(),
            process,
        }))
    }

    /// # Safety
    /// Only [`CullSystem`] may call this, with the game's own arguments.
    unsafe fn update_and_cull(
        delayed: Option<DelayedUpdate>,
        original: CullNode,
        system: *mut Node,
        culler: *mut Culler,
    ) {
        if let Some(mut delayed) = delayed {
            let process = &raw mut delayed.process;
            unsafe {
                delayed.simulation.complete();
                (delayed.update_trees)(system, process);
            }
        }
        unsafe { original(system, culler) }
    }

    fn before_update_bound(
        walker: Walker<'_>,
        _: *mut BoundUpdater,
        system: *mut Node,
    ) -> Decision<(), ()> {
        Decision::skip_if(CUT.run(|| Self::set_bound(walker, system)))
    }

    /// Sets the bound of a system, which is that of the node that holds its trees, from the
    /// positions of the particles. Returns whether it could. Systems of quads share the updater but
    /// have no trees, so the game sets theirs.
    fn set_bound(walker: Walker<'_>, system: *mut Node) -> Result<bool, CutError> {
        let engine = walker.engine();
        if walker.read_vtable(system)? != engine.particles.update_trees.vtable() {
            return Ok(false);
        }
        let Some(Simulation { reach, .. }) = Simulation::find(*walker, system)? else {
            return Ok(false);
        };
        let particles = walker.read_field(&engine.particles.arrays, system)?;
        if particles.count == 0 {
            return Ok(false);
        }
        let [min, max] = Self::enclosing_box(walker, &particles, reach)?;
        let world = walker.read_field(&engine.node.world, particles.tree_parent)?;
        let rotation = Mat3::from_cols_array(&world.rotation).transpose();
        let center = Vec3::from(world.translation) + world.scale * (rotation * min.midpoint(max));
        let radius = min.distance(max) / 2. * world.scale.abs();
        let bound = center.extend(radius);
        if !bound.is_finite() {
            return Ok(false);
        }
        let bound = bound.to_array();
        unsafe { walker.write_field(&engine.node.world_bound, particles.tree_parent, bound)? };
        Ok(true)
    }

    /// Returns the corners of the box around all particles, in the space of the node that holds
    /// their trees. A coordinate that is not a number is ignored.
    fn enclosing_box(
        walker: Walker<'_>,
        particles: &ParticleArrays,
        reach: f32,
    ) -> Result<[Vec3; 2], MemoryError> {
        walker.batch(|memory| {
            let [mut min, mut max] = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
            for index in 0..particles.count as usize {
                let position = memory.read(particles.positions.wrapping_add(index))?;
                let size = memory.read(particles.sizes.wrapping_add(index))?;
                let scale = memory.read(particles.scales.wrapping_add(index))?;
                let radius = (size * scale).abs() * reach;
                min = from_fn(|axis| min[axis].min(position[axis] - radius));
                max = from_fn(|axis| max[axis].max(position[axis] + radius));
            }
            Ok([min, max].map(Vec3::from))
        })
    }
}
