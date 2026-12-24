use crate::WorkerCores;
use rayon_core::{ThreadPool, ThreadPoolBuilder};
use std::sync::{Mutex, PoisonError};

/// Helper threads for the thread that owns this. Without any, that thread works alone.
pub struct WorkerPool(Option<ThreadPool>);

impl WorkerPool {
    /// Starts at most `max_helpers` threads, and no more than there are [`WorkerCores`].
    #[inline]
    pub fn new(name: &'static str, max_helpers: usize) -> Self {
        let cores = WorkerCores::get();
        let helper_count = cores.count().min(max_helpers);
        if helper_count == 0 {
            return Self(None);
        }
        let pool = ThreadPoolBuilder::new()
            .thread_name(move |_| format!("p101 {name}"))
            .num_threads(helper_count)
            .start_handler(move |_| cores.assign_current_thread())
            .build();
        let log = |error: &_| tracing::warn!("{name} threads not started: {error}");
        Self(pool.inspect_err(log).ok())
    }

    /// Runs the work for every item, here and on the helpers, each of which takes the next item when
    /// it is free. Waits until all are done.
    pub fn for_each<T>(&self, items: impl Iterator<Item = T> + Send, work: impl Fn(T) + Sync) {
        let items = Mutex::new(items);
        let next = || items.lock().unwrap_or_else(PoisonError::into_inner).next();
        self.run_on_all(|| {
            while let Some(item) = next() {
                work(item);
            }
        });
    }

    /// Runs the work here, and on the helpers as often as there are helpers. Waits until all are done.
    pub fn run_on_all(&self, work: impl Fn() + Sync) {
        self.run_beside(&work, &work);
    }

    /// Runs `helper_work` as often as there are helpers, each time on one that is free, and `own_work`
    /// here. Waits until all are done, and passes a panic on after that.
    pub fn run_beside(&self, helper_work: impl Fn() + Sync, own_work: impl FnOnce()) {
        let Some(pool) = &self.0 else {
            return own_work();
        };
        let helper_work = &helper_work;
        pool.in_place_scope(|scope| {
            for _ in 0..pool.current_num_threads() {
                scope.spawn(move |_| helper_work());
            }
            own_work();
        });
    }
}
