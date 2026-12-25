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
/// Walkers take the read lock while [`QUEUE`] is locked and open. Close and unlock the queue
/// before waiting for the write lock.
static WALKERS_LOCK: RwLock<()> = RwLock::new(());

thread_local! {
    static SKIP_GUARDS: Cell<Vec<SkipGuard>> = const { Cell::new(Vec::new()) };
}

pub(super) struct FigureQueue {
    walk: Option<ParallelWalk>,
    figures: Vec<*mut Node>,
}

/// The [`QueueGuard`] keeps the figures alive. The queued process has a null `jobs` pointer.
unsafe impl Send for FigureQueue {}

impl FigureQueue {
    fn lock() -> MutexGuard<'static, Self> {
        QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn take_figure() -> Option<*mut Node> {
        Self::lock().figures.pop()
    }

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

/// Dropping it can delete a figure, so the queue is not locked then.
pub(super) struct QueueGuard {
    skip_guards: Vec<SkipGuard>,
}

impl QueueGuard {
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

pub(super) struct WalkerGuard {
    pub walk: ParallelWalk,
    pub first_figure: *mut Node,
    _lock: RwLockReadGuard<'static, ()>,
}
