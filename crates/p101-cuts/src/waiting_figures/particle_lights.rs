use super::queue::Queue;
use p101_engine::abi::{MakeParticleTree, Node, SimpleMethod};
use p101_hooks::{Decision, Game, hook_site};
use std::cell::Cell;

thread_local! {
    pub(super) static LAST_LIT_SYSTEM: Cell<Option<*mut Node>> = const { Cell::new(None) };
}

hook_site!(
    pub(super) MakeTree(system: *mut Node, particle: u32),
    game before ParticleLights::before_make_tree, through ParticleLights::make_tree
);

struct ParticleLights;

impl ParticleLights {
    /// New particles use the lights of their system. The game may delete some while a figure waits.
    fn before_make_tree(
        game: Game<'_>,
        system: *mut Node,
        _: u32,
    ) -> Decision<Option<SimpleMethod<Node>>, ()> {
        let needs_lights =
            Queue::is_running_step() && LAST_LIT_SYSTEM.replace(Some(system)) != Some(system);
        let update_effects = game.engine().map(|e| &e.node.update_effects);
        Decision::Forward(needs_lights.then(|| update_effects.function()))
    }

    unsafe fn make_tree(
        update_effects: Option<SimpleMethod<Node>>,
        original: MakeParticleTree,
        system: *mut Node,
        particle: u32,
    ) {
        unsafe {
            if let Some(update_effects) = update_effects {
                update_effects(system);
            }
            original(system, particle);
        }
    }
}
