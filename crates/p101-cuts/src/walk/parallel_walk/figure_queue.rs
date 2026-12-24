//! The figures of one walk, which the game's thread and the figure walkers take one by one.

#[cfg(test)]
pub(super) mod tests;

use super::{ParallelWalk, out_of_view::OutOfView};
use crate::{
    cut::CutError,
    engine_tree::EngineTree,
    walk::{FrameFigures, SkipGuard},
};
use p101_engine::abi::Node;
use p101_hooks::Game;
use std::{
    cell::Cell,
    mem::take,
    sync::{Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard},
};

static QUEUE: Mutex<FigureQueue> = Mutex::new(FigureQueue {
    walk: None,
    figures: Vec::new(),
});
/// The lock by which the game's thread waits for the figure walkers. Each walker holds it for
/// reading as long as it uses the figures, and the game's thread takes it for writing. A walker
/// takes it while [`QUEUE`] is still locked and open, and the game's thread only after it has
/// closed the queue, so no walker is missed.
static WALKERS_LOCK: RwLock<()> = RwLock::new(());

thread_local! {
    /// The empty list for the guards of the next queue, so that a walk allocates nothing.
    static SKIP_GUARDS: Cell<Vec<SkipGuard>> = const { Cell::new(Vec::new()) };
}

pub(super) struct FigureQueue {
    /// The walk for which the queue is open, or `None` while it is closed.
    walk: Option<ParallelWalk>,
    /// The figures that nobody has taken yet, in reverse order.
    figures: Vec<*mut Node>,
}

/// A walker uses the figures only until the [`QueueGuard`] is dropped, and they live as long. The
/// only raw pointer of the walk, that to the job list, is null.
unsafe impl Send for FigureQueue {}

impl FigureQueue {
    fn lock() -> MutexGuard<'static, Self> {
        QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the next figure in the order of the scene, or `None` if none is left.
    pub fn take_figure() -> Option<*mut Node> {
        Self::lock().figures.pop()
    }

    /// Lets a walker in with its first figure, or returns `None` if there is none for it, so that
    /// the game never waits for a walker without one.
    pub fn add_walker() -> Option<WalkerGuard> {
        let mut queue = Self::lock();
        let walk = queue.walk?;
        let first_figure = queue.figures.pop()?;
        let lock = WALKERS_LOCK.read().unwrap_or_else(PoisonError::into_inner);
        Some(WalkerGuard {
            walk,
            first_figure,
            _lock: lock,
        })
    }
}

/// Keeps the queue open, and makes the engine's walk skip its figures and those that miss the walk.
/// When dropped it closes the queue, waits for all walkers, and gives the figures their own vtables
/// back. That can delete one, so the queue is not locked then.
pub(super) struct QueueGuard {
    skip_guards: Vec<SkipGuard>,
}

impl QueueGuard {
    /// Opens the queue for a walk and puts in the children of the root whose bodies were updated in
    /// this frame. Those that miss this walk count as queued too, but are taken out at once. One
    /// whose vtable we do not know is left to the engine's walk. Returns `None` if there are none
    /// to put in, or if the queue is open already.
    pub fn open(
        game: Game<'_>,
        root: *mut Node,
        walk: ParallelWalk,
    ) -> Result<Option<Self>, CutError> {
        let mut queue = FigureQueue::lock();
        if queue.walk.is_some() {
            return Ok(None);
        }
        let figures = &mut queue.figures;
        EngineTree::read_children(game, root, figures)?;
        let mut skip_guards = SKIP_GUARDS.take();
        FrameFigures::with(|frame| {
            figures.retain(|&figure| frame.get(figure).is_updated);
            figures.retain(|&figure| {
                let guard = unsafe { SkipGuard::new(figure) };
                let is_skipped = guard.is_some();
                skip_guards.extend(guard);
                is_skipped
            });
            frame.queued.clone_from(figures);
        });
        if skip_guards.is_empty() {
            SKIP_GUARDS.set(skip_guards);
            return Ok(None);
        }
        FrameFigures::with(|frame| OutOfView::remove_from(figures, game, root, frame));
        figures.reverse();
        queue.walk = Some(walk);
        Ok(Some(Self { skip_guards }))
    }
}

impl Drop for QueueGuard {
    fn drop(&mut self) {
        let mut queue = FigureQueue::lock();
        queue.walk = None;
        queue.figures.clear();
        drop(queue);
        drop(WALKERS_LOCK.write());
        self.skip_guards.clear();
        SKIP_GUARDS.set(take(&mut self.skip_guards));
    }
}

/// Keeps the game's thread waiting for a figure walker until dropped.
pub(super) struct WalkerGuard {
    pub walk: ParallelWalk,
    pub first_figure: *mut Node,
    _lock: RwLockReadGuard<'static, ()>,
}
