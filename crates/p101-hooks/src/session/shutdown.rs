use std::fmt::Display;
use std::sync::{
    Condvar, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicBool, Ordering::SeqCst},
};

/// The gate that every hook passes.
static IS_REQUESTED: AtomicBool = AtomicBool::new(false);
static REASONS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static REASON_ADDED: Condvar = Condvar::new();

/// The shutdown of performance_101 while the game plays on. It cannot be undone.
pub struct Shutdown;

impl Shutdown {
    /// Makes the hooks only call the game's functions, except those that still have to finish
    /// something, and wakes our main thread, which stops our other threads.
    pub fn request(reason: impl Display) {
        IS_REQUESTED.store(true, SeqCst);
        tracing::error!("shutting down: {reason}");
        Self::reasons().push(reason.to_string());
        REASON_ADDED.notify_all();
    }

    pub fn is_requested() -> bool {
        IS_REQUESTED.load(SeqCst)
    }

    pub(crate) fn wait_for_request() {
        let _reasons = REASON_ADDED.wait_while(Self::reasons(), |reasons| reasons.is_empty());
    }

    /// Returns why performance_101 shuts down, the first reason first.
    pub(crate) fn reasons() -> MutexGuard<'static, Vec<String>> {
        REASONS.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
