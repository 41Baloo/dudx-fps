//! Defers particle tree updates until culling when only the simulation can move the trees.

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

#[derive(Clone, Copy)]
struct DelayedUpdate {
    simulation: Simulation,
    update_trees: UpdateNode,
    process: UpdateProcess,
}

struct Particles;

impl Particles {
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

    /// The update gets the flags of the scene's walk: the game's process has those of its last one.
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
        process.time = game.read_field(&engine.particles.last_update_time, system)?;
        process.runs_controllers = 1;
        process.submits_modifiers = 1;
        Ok(Some(DelayedUpdate {
            simulation,
            update_trees: engine.map(|e| &e.particles.update_trees.target).function(),
            process,
        }))
    }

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

    /// Quad systems share this updater but have no tree parent. Leave their bounds to the game.
    fn set_bound(walker: Walker<'_>, system: *mut Node) -> Result<bool, CutError> {
        let engine = walker.engine();
        if walker.read_vtable(system)? != engine.particles.update_trees.vtable() {
            return Ok(false);
        }
        let Some(simulation) = Simulation::find(*walker, system)? else {
            return Ok(false);
        };
        let particles = walker.read_field(&engine.particles.arrays, system)?;
        if particles.count == 0 {
            return Ok(false);
        }
        let [min, max] =
            Self::enclosing_box(walker, &particles, simulation.unscaled_particle_radius)?;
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

    fn enclosing_box(
        walker: Walker<'_>,
        particles: &ParticleArrays,
        unscaled_particle_radius: f32,
    ) -> Result<[Vec3; 2], MemoryError> {
        walker.batch(|memory| {
            let [mut min, mut max] = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
            for index in 0..particles.count as usize {
                let position = memory.read(particles.positions.wrapping_add(index))?;
                let size = memory.read(particles.sizes.wrapping_add(index))?;
                let scale = memory.read(particles.scales.wrapping_add(index))?;
                let radius = (size * scale).abs() * unscaled_particle_radius;
                min = from_fn(|axis| min[axis].min(position[axis] - radius));
                max = from_fn(|axis| max[axis].max(position[axis] + radius));
            }
            Ok([min, max].map(Vec3::from))
        })
    }
}
