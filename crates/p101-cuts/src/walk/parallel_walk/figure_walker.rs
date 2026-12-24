#[cfg(test)]
mod tests;

use super::{ParallelWalk, figure_queue::FigureQueue};
use p101_engine::abi::{JobList, Node};
use p101_hooks::{Session, StopSignal, Walker};
use std::{
    arch::x86_64,
    iter::{from_fn, once},
    ptr::null_mut,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
    thread::Thread,
    time::Duration,
};

/// The threads of the figure walkers. While there are none, the game's thread walks through all
/// figures.
pub(super) static THREADS: OnceLock<Vec<Thread>> = OnceLock::new();

/// Held by the walker whose jobs the engine starts, because the engine does that for one thread at
/// a time. While figures are left, a walker goes on with them instead of waiting.
static JOBS_LOCK: Mutex<()> = Mutex::new(());

/// A thread that walks through figures for the game's thread.
pub(in crate::walk) struct FigureWalker;

impl FigureWalker {
    pub const COUNT: usize = 4;
    /// How long a thread sleeps if nothing wakes it.
    pub const MAX_SLEEP: Duration = Duration::from_secs(1);

    pub fn start_all(session: &mut Session) {
        let threads = (0..Self::COUNT).map_while(|_| {
            session
                .spawn("figure walker", Self::run)
                .inspect_err(|error| tracing::warn!("figure walker not started: {error}"))
                .ok()
        });
        let _ = THREADS.set(threads.collect());
    }

    pub fn wake_all() {
        for thread in THREADS.get().into_iter().flatten() {
            thread.unpark();
        }
    }

    /// Runs one of the threads, which joins a walk after each [`Self::wake_all`].
    pub fn run(stop: &StopSignal) {
        let mut job_list = None;
        while stop.sleep(Self::MAX_SLEEP) {
            Self::join_walk(&mut job_list);
        }
    }

    /// Walks through figures until the queue has none left. The first walk makes the thread's own
    /// job list, which collects the jobs of its figures.
    fn join_walk(job_list: &mut Option<*mut JobList>) {
        let Some(guard) = FigureQueue::add_walker() else {
            return;
        };
        let mut walk = guard.walk;
        walk.process.jobs = *job_list.get_or_insert_with(|| Self::make_job_list(&walk));
        unsafe { Walker::run_as_walker(|| Self::walk_figures(walk, guard.first_figure)) };
    }

    /// Makes an empty job list with the settings of the game's. It is never freed.
    fn make_job_list(walk: &ParallelWalk) -> *mut JobList {
        let make = walk.engine.map(|e| &e.update_process.make_job_list);
        let (make, list) = (make.function(), &walk.job_list);
        let memory = Box::leak(Box::default());
        unsafe { make(memory, list.max_concurrent, list.flag, list.bucket_count) }
    }

    /// Walks through the figures and starts their jobs.
    #[expect(deprecated, reason = "the only other way is assembly")]
    fn walk_figures(walk: ParallelWalk, first_figure: *mut Node) {
        unsafe { x86_64::_mm_setcsr(walk.mxcsr) };
        let walk_subtree = walk.engine_walk();
        let mut process = WalkerProcess(walk);
        for figure in once(first_figure).chain(from_fn(FigureQueue::take_figure)) {
            unsafe { walk_subtree(figure, &raw mut process.0.process) };
            if let Ok(lock) = JOBS_LOCK.try_lock() {
                process.start_jobs(lock);
            }
        }
    }
}

/// The walk of one walker with its own process. Dropping it starts the jobs that are left, also
/// after a panic, because the game would wait forever for one that never starts.
struct WalkerProcess(ParallelWalk);

impl WalkerProcess {
    fn start_jobs(&mut self, _lock: MutexGuard<'_, ()>) {
        let Self(walk) = self;
        let start_jobs = walk.engine.map(|e| &e.update_process.start_jobs.target);
        unsafe { start_jobs.function()(&raw mut walk.process, null_mut()) };
    }
}

impl Drop for WalkerProcess {
    fn drop(&mut self) {
        self.start_jobs(JOBS_LOCK.lock().unwrap_or_else(PoisonError::into_inner));
    }
}
