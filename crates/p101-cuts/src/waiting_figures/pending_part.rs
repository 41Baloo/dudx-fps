//! A part of ours in the game's count of pending parts, with no real part behind it.

use super::{
    CUT,
    shared_ptr::{StrongPtr, WeakPtr},
};
use crate::cut::CutError;
use p101_engine::{Engine, abi::Body};
use p101_hooks::{Game, Live};
use std::mem;

/// Dropping it leaves the count as it is: the figure that holds the count may be gone.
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

    pub fn is_last(game: Game<'_>, body: *mut Body) -> Result<bool, CutError> {
        Ok(game.read_field(&game.engine().figure_building.pending_parts, body)? == 1)
    }

    pub fn body(&self) -> *mut Body {
        self.0.object()
    }

    pub fn is_dropped(&self) -> bool {
        self.0.is_dropped()
    }

    pub fn upgrade(self, game: Game<'_>) -> Option<StrongPart> {
        let engine = *game.engine();
        let body = self.0.upgrade()?;
        let count = engine
            .figure_building
            .pending_parts
            .address_in(body.object())?;
        Some(StrongPart {
            engine,
            count: CountedPart { count },
            body,
        })
    }
}

/// Dropping it takes the part off the count, and the game does not go on with the figure.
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

    pub fn complete(self) {
        let complete_part = self
            .engine
            .map(|e| &e.figure_building.complete_part)
            .function();
        mem::forget(self.count);
        unsafe { complete_part(self.body.object()) };
    }

    pub fn complete_if_changed(self, game: Game<'_>) {
        let needs_rebuild = &self.engine.figure_building.needs_rebuild;
        if CUT.run(|| Ok(game.read_field(needs_rebuild, self.body())? != 0)) {
            self.complete();
        }
    }

    pub fn remove(self) -> StrongPtr<Body> {
        drop(self.count);
        self.body
    }
}

struct CountedPart {
    count: *mut u32,
}

impl Drop for CountedPart {
    fn drop(&mut self) {
        unsafe { *self.count -= 1 };
    }
}
