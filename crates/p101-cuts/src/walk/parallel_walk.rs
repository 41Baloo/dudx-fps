//! The scene's walk through the figures, shared by the game's thread and the figure walkers.

mod figure_queue;
mod figure_walker;
mod out_of_view;
#[cfg(test)]
mod tests;

use super::WorldRoot;
use crate::cut::{Cut, CutError};
use figure_queue::{FigureQueue, QueueGuard};
pub(super) use figure_walker::FigureWalker;
use p101_engine::{
    Engine,
    abi::{JobList, Node, UpdateNode, UpdateProcess},
};
use p101_hooks::{Address, Decision, Game, HookError, Live, MemoryError, Override, hook_site};
use std::{arch::x86_64, ptr::null_mut};

static CUT: Cut = Cut::new("parallel walk");

hook_site!(
    WalkScene(root: *mut Node, process: *mut UpdateProcess),
    game before ParallelWalk::before, through ParallelWalk::run
);

/// What the figure walkers need for one walk through the scene.
#[derive(Clone, Copy)]
pub(super) struct ParallelWalk {
    engine: Live<Engine>,
    /// A copy of the game's process, without the job list. Each walker uses a copy of this one with
    /// a job list of its own, because the engine writes to both without a lock.
    process: UpdateProcess,
    /// A copy of the game's, for the settings of the walkers' lists.
    job_list: JobList,
    /// The register that says how the game's thread computes with floats. The walkers copy it.
    mxcsr: u32,
}

impl ParallelWalk {
    /// Returns the override that shares the walk of the world's root.
    pub fn root_override(engine: Live<Engine>) -> Result<Override, HookError> {
        Override::hook(engine, |e| &e.node.update, WalkScene::site(), &CUT.feature)
    }

    /// Leaves all to [`Self::run`], because the open queue is not `Copy` and cannot be handed on.
    fn before(_: Game<'_>, _: *mut Node, _: *mut UpdateProcess) -> Decision<(), ()> {
        Decision::Forward(())
    }

    /// Opens the queue for a walk. Returns `None` if the game has to walk the scene alone.
    fn prepare(
        game: Game<'_>,
        root: *mut Node,
        process: *mut UpdateProcess,
    ) -> Result<Option<(Self, QueueGuard)>, CutError> {
        if !WorldRoot::is_updating(root) {
            return Ok(None);
        }
        let process_vtable = game.read_vtable(process)?;
        if process_vtable != game.engine().update_process.start_jobs.vtable() {
            return Err(CutError::UnknownVtable(Address::from_ptr(process_vtable)));
        }
        if Self::may_move(game, root)? {
            return Ok(None);
        }
        let walk = Self::new(game, process)?;
        let queue_guard = QueueGuard::open(game, root, walk)?;
        Ok(queue_guard.map(|guard| (walk, guard)))
    }

    /// Returns whether the walk may move the root, whose world transform the walkers read.
    fn may_move(game: Game<'_>, root: *mut Node) -> Result<bool, MemoryError> {
        let node = &game.engine().node;
        Ok(!game.read_field(&node.first_controller, root)?.is_null()
            || game.read_field(&node.world, root)? != game.read_field(&node.local, root)?)
    }

    #[expect(deprecated, reason = "the only other way is assembly")]
    fn new(game: Game<'_>, process: *mut UpdateProcess) -> Result<Self, CutError> {
        let mut process = game.read(process)?;
        let job_list = game.read(process.jobs)?;
        process.jobs = null_mut();
        Ok(Self {
            engine: *game.engine(),
            process,
            job_list,
            mxcsr: unsafe { x86_64::_mm_getcsr() },
        })
    }

    /// Walks through the scene while the walkers take figures, then through the figures that are
    /// left, whose jobs the engine starts afterwards, and closes the queue. The game walks alone if
    /// no queue opens. The root's bound is computed again at the end, because the engine has merged
    /// outdated bounds of the figures into it. That takes a direct call, because the root's vtable
    /// skips it.
    ///
    /// # Safety
    /// Only [`WalkScene`] may call this, with the game's own arguments.
    unsafe fn run((): (), original: UpdateNode, root: *mut Node, process: *mut UpdateProcess) {
        let prepare = |game: Game<'_>| CUT.run(|| Self::prepare(game, root, process));
        let Some((walk, queue_guard)) = CUT.feature.try_with_game(prepare).flatten() else {
            return unsafe { original(root, process) };
        };
        FigureWalker::wake_all();
        unsafe { original(root, process) };
        let walk_subtree = walk.engine_walk();
        while let Some(figure) = FigureQueue::take_figure() {
            unsafe { walk_subtree(figure, process) };
        }
        drop(queue_guard);
        let update_bounds = walk.engine.map(|e| &e.node.update_ancestor_bounds.target);
        unsafe { update_bounds.function()(root) };
    }

    /// Returns the engine's walk through a subtree. It has to be called directly, because the
    /// vtable of a figure in the queue skips it.
    fn engine_walk(&self) -> UpdateNode {
        self.engine.map(|e| &e.node.update.target).function()
    }
}
