use crate::stream::BoundingSphere;
use glam::Vec3;
use p101_engine::{
    Engine,
    abi::{ChildArray, CompleteSimulation, Node, Simulator},
};
use p101_hooks::{Class, ClassError, GameMemory, VtableCopy};
use std::{f32::consts::SQRT_2, ptr::null_mut};

/// The simulation of a particle system in this frame, which the game has to complete before its
/// particles can be read.
#[derive(Clone, Copy)]
pub struct Simulation {
    pub(crate) system: *mut Node,
    /// How far a particle reaches from its position at a scale of 1, whatever its rotation.
    pub reach: f32,
    simulator: *mut Simulator,
    complete: CompleteSimulation,
}

impl Simulation {
    const MAX_TREE_DEPTH: usize = 8;
    /// From the middle of a quad to its corners at a size of 1, which is half its side.
    const QUAD_REACH: f32 = SQRT_2;

    /// Waits for the jobs, removes the dead particles and adds the new ones, as the game does
    /// before it draws the system. The game's own call later in the frame finds nothing left to do.
    ///
    /// # Safety
    /// Only a hook on the game's thread may call this, right after it got the simulation. An
    /// exception of the game may leave through it.
    pub unsafe fn complete(self) {
        unsafe { (self.complete)(self.simulator, self.system, null_mut()) };
    }

    /// Returns the simulation of a particle system, or `None` if it has none, if something else changes its
    /// particles too, or if it is unknown how far they reach.
    pub fn find(game: GameMemory<'_>, system: *mut Node) -> Result<Option<Self>, ClassError> {
        let engine = game.engine();
        let layout = &engine.particles;
        let class = VtableCopy::class_vtable(game.read_vtable(system)?);
        let has_masters = class == layout.update_trees.vtable();
        let (mut simulator, mut has_quads) = (None, false);
        let draw_state = game.read_field(&engine.mesh.draw_state, system.cast())?;
        for modifier in draw_state.active_modifiers().into_iter().flatten() {
            let vtable = game.read_vtable(modifier)?;
            if vtable.cast() == layout.complete.vtable() && simulator.is_none() {
                simulator = Some(modifier.cast());
            } else if vtable == layout.quad_generator_vtable.address() && !has_quads {
                has_quads = true;
            } else {
                return Ok(None);
            }
        }
        let Some(simulator) = simulator else {
            return Ok(None);
        };
        let reach = match (has_masters, has_quads) {
            (true, false) => {
                let masters = game.read_field(&layout.masters, system)?;
                game.batch(|game| Self::reach_of_children(game, &masters, 0))?
            }
            (false, true) => Some(Self::QUAD_REACH),
            _ => return Ok(None),
        };
        let complete = engine.map(|e| &e.particles.complete.target).function();
        Ok(reach.map(|reach| Self {
            system,
            reach,
            simulator,
            complete,
        }))
    }

    /// Returns how far the children reach from the origin of their parent, whatever their rotation, or
    /// `None` for a tree that is animated, too deep, of an unknown class, or has a mesh with a modifier or
    /// a value that is not finite.
    ///
    /// At depth 0 the children are the masters, whose own transforms do not count, because each particle
    /// replaces them.
    fn reach_of_children(
        game: GameMemory<'_>,
        children: &ChildArray,
        depth: usize,
    ) -> Result<Option<f32>, ClassError> {
        let layout = &game.engine().node;
        let mut max_reach = 0f32;
        for slot in 0..children.len {
            let child = game.read_child(children, slot)?;
            if child.is_null() {
                continue;
            }
            let Some(mut reach) = Self::reach_of_child(game, child, depth)? else {
                return Ok(None);
            };
            if depth > 0 {
                let local = game.read_field(&layout.local, child)?;
                reach = Vec3::from(local.translation).length() + local.scale.abs() * reach;
            }
            if !reach.is_finite() {
                return Ok(None);
            }
            max_reach = max_reach.max(reach);
        }
        Ok(Some(max_reach))
    }

    /// Returns how far a child and all below it reach from its own origin, or `None` if that is unknown.
    fn reach_of_child(
        game: GameMemory<'_>,
        child: *mut Node,
        depth: usize,
    ) -> Result<Option<f32>, ClassError> {
        let Engine { node, mesh, .. } = game.engine().get();
        let has_controller = !game.read_field(&node.first_controller, child)?.is_null();
        if has_controller || depth == Self::MAX_TREE_DEPTH {
            return Ok(None);
        }
        let vtable = game.read_vtable(child)?;
        if VtableCopy::class_vtable(vtable).cast() == mesh.vtable.address() {
            let draw_state = game.read_field(&mesh.draw_state, child.cast())?;
            if draw_state.modifier_count != 0 {
                return Ok(None);
            }
            let bound = BoundingSphere::try_new(game.read_field(&mesh.local_bound, child.cast())?);
            return Ok(bound.map(|it| Vec3::from(it.center).length() + it.radius));
        }
        match Class::from_vtable(game, vtable)?.name()?.as_bytes() {
            b"NiNode" | b"NiBillboardNode" | b"BillboardNode" => {
                let children = game.read_field(&node.children, child)?;
                Self::reach_of_children(game, &children, depth + 1)
            }
            _ => Ok(None),
        }
    }
}
