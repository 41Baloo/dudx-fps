//! The engine normally walks a moving figure twice, in its body's update (its *own walk*)
//! and in the *scene's walk*.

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
