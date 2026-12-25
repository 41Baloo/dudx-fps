use crate::WorkerCores;
use rayon_core::{ThreadPool, ThreadPoolBuilder};
use std::sync::{Mutex, PoisonError};

pub struct WorkerPool(Option<ThreadPool>);

impl WorkerPool {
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

    pub fn for_each<T>(&self, items: impl Iterator<Item = T> + Send, work: impl Fn(T) + Sync) {
        let items = Mutex::new(items);
        let next = || items.lock().unwrap_or_else(PoisonError::into_inner).next();
        self.run_on_all(|| {
            while let Some(item) = next() {
                work(item);
            }
        });
    }

    pub fn run_on_all(&self, work: impl Fn() + Sync) {
        self.run_beside(&work, &work);
    }

    /// Schedules one `helper_work` task per helper, waits for all and propagates panics.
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
