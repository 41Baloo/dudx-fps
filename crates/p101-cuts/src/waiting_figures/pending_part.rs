//! A part of ours in the game's count of pending parts, with no real part behind it.

use super::{
    CUT,
    shared_ptr::{StrongPtr, WeakPtr},
};
use crate::cut::CutError;
use p101_engine::{Engine, abi::Body};
use p101_hooks::{Game, Live};
use std::mem;

/// Our part on a figure that the game may drop while we wait. Dropping this leaves the count as it
/// is, because the figure that holds it may be gone. Only a [`StrongPart`] can be taken off.
pub(super) struct PendingPart(WeakPtr<Body>);

impl PendingPart {
    pub fn add(game: Game<'_>, body: *mut Body) -> Result<Self, CutError> {
        let layout = &game.engine().figure_building;
        let weak_self = game.read_field(&layout.weak_self, body)?;
        let weak_body = unsafe { WeakPtr::new(game, &weak_self) }?
            .filter(|weak_body| weak_body.object() == body)
            .ok_or(CutError::NoWeakSelf)?;
        let count = game.read_field(&layout.pending_parts, body)?;
        unsafe { game.write_field(&layout.pending_parts, body, count + 1) }?;
        Ok(Self(weak_body))
    }

    /// Returns whether our part is the only pending one of a figure to which we have added one.
    pub fn is_last(game: Game<'_>, body: *mut Body) -> Result<bool, CutError> {
        Ok(game.read_field(&game.engine().figure_building.pending_parts, body)? == 1)
    }

    /// Returns the figure, which may be gone.
    pub fn body(&self) -> *mut Body {
        self.0.object()
    }

    pub fn is_dropped(&self) -> bool {
        self.0.is_dropped()
    }

    /// Returns our part with the figure kept alive, or `None` if the game has dropped the figure.
    pub fn upgrade(self, game: Game<'_>) -> Option<StrongPart> {
        let engine = *game.engine();
        let body = self.0.upgrade()?;
        let count = engine
            .figure_building
            .pending_parts
            .address_in(body.object())?;
        Some(StrongPart {
            engine,
            count: CountedPart(count),
            body,
        })
    }
}

/// Our part on a figure that we keep alive. Dropping it takes the part off the count, and the game
/// does not go on with the figure.
pub(super) struct StrongPart {
    pub engine: Live<Engine>,
    /// Dropped before the figure, which holds the count.
    count: CountedPart,
    body: StrongPtr<Body>,
}

impl StrongPart {
    pub fn body(&self) -> *mut Body {
        self.body.object()
    }

    /// Completes the part through the game's own function, which takes it off the count itself and
    /// goes on with the figure.
    pub fn complete(self) {
        let complete_part = self
            .engine
            .map(|e| &e.figure_building.complete_part)
            .function();
        mem::forget(self.count);
        unsafe { complete_part(self.body.object()) };
    }

    /// Completes the part if the figure has changed meanwhile, so that the game rebuilds it.
    /// Otherwise only takes it off the count.
    pub fn complete_if_changed(self, game: Game<'_>) {
        let needs_rebuild = &self.engine.figure_building.needs_rebuild;
        if CUT.run(|| Ok(game.read_field(needs_rebuild, self.body())? != 0)) {
            self.complete();
        }
    }

    /// Takes the part off the count and returns the figure.
    pub fn remove(self) -> StrongPtr<Body> {
        drop(self.count);
        self.body
    }
}

/// One of the pending parts of a living figure, by the address of their count. Dropping it takes it
/// off.
struct CountedPart(*mut u32);

impl Drop for CountedPart {
    fn drop(&mut self) {
        unsafe { *self.0 -= 1 };
    }
}
