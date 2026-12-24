//! The walks through a figure. A *walk* is the engine's pass through a part of the scene that works
//! out where each node is. In most frames the game walks twice through a figure that moves, in this
//! order:
//!
//! 1. **The own walk** is a part of the update of the figure's body. `figure_updates` skips it if
//!    the figure was queued in the last frame. This frame's scene walk then makes up for it, or one
//!    at most three frames later while the figure is out of view. A body that leaves the world is
//!    updated after the scene's walk, so its own walk is never left to that one. While a figure
//!    stands still, most of its updates run only the timers.
//! 2. **The scene's walk** goes through the whole world. `world_root` hooks the world's root, and
//!    `parallel_walk` takes over the figures whose bodies were updated in this frame. Such a figure
//!    is *queued*: either the game's thread or one of the figure walkers takes it and walks through
//!    it, or `out_of_view` lets it miss this walk. The engine walks through everything else, and
//!    after this walk once more through a figure that gets a new name tag.
//!
//! `frame_figures` tells the scene's walk which bodies were updated, and the updates of the next
//! frame which figures were queued. A [`SkipGuard`] gives a figure a vtable with which the engine's
//! walk skips it: during an update without the own walk, and while the queue is open.
//! `unused_skeletons` makes every walk skip the hidden skeletons that nothing uses.

mod figure_updates;
mod frame_figures;
mod parallel_walk;
mod skip_guard;
mod unused_skeletons;
mod world_root;

use crate::cut::Cut;
use frame_figures::FrameFigures;
use p101_engine::Engine;
use p101_hooks::{HookError, Live, Session};
use parallel_walk::{FigureWalker, ParallelWalk};
use skip_guard::SkipGuard;
pub(crate) use unused_skeletons::UnusedSkeletons;
use world_root::WorldRoot;

pub(crate) struct Walks;

impl Walks {
    /// Installs the hooks of both walks as one [`HookSet`](p101_hooks::HookSet), then starts the
    /// figure walkers.
    pub fn start(engine: Live<Engine>, session: &mut Session) -> Result<(), HookError> {
        SkipGuard::create_vtable(engine)?;
        WorldRoot::create_vtable(engine)?;
        Cut::install(engine, &[&world_root::CUT, &figure_updates::CUT])?;
        FigureWalker::start_all(session);
        Ok(())
    }

    pub fn on_frame_end() {
        FrameFigures::with(FrameFigures::end_frame);
    }
}
