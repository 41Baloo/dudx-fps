//! The lights of static objects, looked up only in every fourth frame.

#[cfg(test)]
mod tests;

use crate::{cut::Cut, frame_counter::FrameCounter};
use p101_engine::abi::{Body, BodyUpdate};
use p101_hooks::{Decision, Game, hook_site};

pub(crate) static CUT: Cut = Cut::new("static lights")
    .with_hooks(|hooks| hooks.add(|e| &e.body.update_static, UpdateStatic::site()));

hook_site!(
    UpdateStatic(body: *mut Body, delta: f64, forced: u8),
    game before StaticLights::before, through StaticLights::update
);

struct StaticLights;

impl StaticLights {
    /// Leaves three of four updates to the base class, which neither looks up the lights nor runs
    /// the controllers of the nodes. The scene's walk runs the same controllers.
    fn before(game: Game<'_>, body: *mut Body, _: f64, _: u8) -> Decision<Option<BodyUpdate>, ()> {
        let base = game.engine().map(|e| &e.body.update.target);
        Decision::Forward((!FrameCounter::is_due(body)).then(|| base.function()))
    }

    /// # Safety
    /// Only [`UpdateStatic`] may call this, with the game's own arguments.
    unsafe fn update(
        base: Option<BodyUpdate>,
        original: BodyUpdate,
        body: *mut Body,
        delta: f64,
        forced: u8,
    ) {
        unsafe { base.unwrap_or(original)(body, delta, forced) };
    }
}
