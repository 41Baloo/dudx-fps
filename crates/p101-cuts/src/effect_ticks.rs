//! Except for the local player, effects tick every fourth frame or once 1/30 s has elapsed.

use crate::{address_cache::AddressCache, cut::Cut, frame_counter::FrameCounter};
use p101_engine::abi::{Behavior, TickBehavior};
use p101_hooks::{Decision, Game, hook_site};
use std::cell::RefCell;

pub(crate) static CUT: Cut = Cut::new("effect ticks").with_hooks(|hooks| {
    hooks.add(|e| &e.behavior.tick_effects, TickEffects::site())?;
    hooks.add(|e| &e.behavior.tick_states, TickStates::site())
});

thread_local! {
    static UNCOUNTED: RefCell<AddressCache<Behavior, f64>> = RefCell::default();
}

hook_site!(
    TickEffects(behavior: *mut Behavior, delta: f64),
    game before EffectTicks::before, through EffectTicks::tick
);
hook_site!(
    TickStates(behavior: *mut Behavior, delta: f64),
    game before EffectTicks::before, through EffectTicks::tick
);

struct EffectTicks;

impl EffectTicks {
    /// In seconds.
    const MAX_DELAY: f64 = 1.0 / 30.0;

    fn before(game: Game<'_>, behavior: *mut Behavior, delta: f64) -> Decision<f64, ()> {
        UNCOUNTED.with_borrow_mut(|uncounted| {
            let mut elapsed = delta;
            if let Some(seconds) = uncounted.get_mut(behavior) {
                *seconds += delta;
                elapsed = *seconds;
                if elapsed < Self::MAX_DELAY && !FrameCounter::is_due(behavior) {
                    return Decision::Replace(());
                }
            }
            let can_wait = CUT.run(|| {
                let owner = game.read_field(&game.engine().behavior.owner, behavior)?;
                Ok(!game.is_local_player(owner)?)
            });
            if can_wait {
                uncounted.insert(behavior, 0.0);
            } else {
                uncounted.remove(behavior);
            }
            Decision::Forward(elapsed)
        })
    }

    unsafe fn tick(elapsed: f64, original: TickBehavior, behavior: *mut Behavior, _: f64) {
        unsafe { original(behavior, elapsed) };
    }
}
