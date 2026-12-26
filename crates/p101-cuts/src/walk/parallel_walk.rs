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
use std::ptr::null_mut;

static CUT: Cut = Cut::new("parallel walk");

hook_site!(
    WalkScene(root: *mut Node, process: *mut UpdateProcess),
    game before ParallelWalk::before, through ParallelWalk::run
);

#[derive(Clone, Copy)]
pub(super) struct ParallelWalk {
    engine: Live<Engine>,
    /// Each walker uses a copy with its own job list: the engine writes to both without a lock.
    process: UpdateProcess,
    job_list: JobList,
}

impl ParallelWalk {
    pub fn root_override(engine: Live<Engine>) -> Result<Override, HookError> {
        Override::hook(engine, |e| &e.node.update, WalkScene::site(), &CUT.feature)
    }

    fn before(_: Game<'_>, _: *mut Node, _: *mut UpdateProcess) -> Decision<(), ()> {
        Decision::Forward(())
    }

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
        if Self::root_may_move(game, root)? {
            return Ok(None);
        }
        let walk = Self::new(game, process)?;
        let queue_guard = QueueGuard::open(game, root, walk)?;
        Ok(queue_guard.map(|guard| (walk, guard)))
    }

    fn root_may_move(game: Game<'_>, root: *mut Node) -> Result<bool, MemoryError> {
        let node = &game.engine().node;
        Ok(!game.read_field(&node.first_controller, root)?.is_null()
            || game.read_field(&node.world, root)? != game.read_field(&node.local, root)?)
    }

    fn new(game: Game<'_>, process: *mut UpdateProcess) -> Result<Self, CutError> {
        let mut process = game.read(process)?;
        let job_list = game.read(process.jobs)?;
        process.jobs = null_mut();
        Ok(Self {
            engine: *game.engine(),
            process,
            job_list,
        })
    }

    /// Recompute the root's bound directly after the walkers finish. Its vtable skips this call.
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

    /// Call it directly: the vtable of a queued figure skips it.
    fn engine_walk(&self) -> UpdateNode {
        self.engine.map(|e| &e.node.update.target).function()
    }
}
