mod dll_entry;
mod shutdown;

pub use dll_entry::DllEntry;
pub use shutdown::Shutdown;

use crate::{ClientChanges, Feature, Log};
use std::{
    io,
    path::Path,
    sync::{
        Arc,
        atomic::{
            AtomicBool,
            Ordering::{Acquire, Release},
        },
    },
    thread::{self, Thread},
    time::Duration,
};

/// Tells a thread of ours to end.
#[derive(Clone, Default)]
pub struct StopSignal(Arc<AtomicBool>);

impl StopSignal {
    /// Parks the thread until it is woken or the time is over, and returns whether it may go on.
    pub fn sleep(&self, time: Duration) -> bool {
        if !self.0.load(Acquire) {
            thread::park_timeout(time);
        }
        !self.0.load(Acquire)
    }
}

/// One run of performance_101, from the start of our main thread to its end, with the steps of the
/// shutdown.
pub struct Session {
    shutdown_steps: Vec<Box<dyn FnOnce()>>,
}

impl Session {
    /// Starts our main thread, which runs a session with this `setup`.
    pub fn start(setup: impl FnOnce(&mut Self) + Send + 'static) -> io::Result<()> {
        let builder = Self::thread("main");
        builder.spawn(|| Self::run(setup)).map(drop)
    }

    /// Starts a thread that must end when its signal says so, and returns it, so that others can
    /// wake it from [`StopSignal::sleep`]. A panic in it requests shutdown.
    pub fn spawn(
        &mut self,
        name: &'static str,
        work: impl FnOnce(&StopSignal) + Send + 'static,
    ) -> io::Result<Thread> {
        let stop = StopSignal::default();
        let (signal, feature) = (stop.clone(), Feature::new(name));
        let builder = Self::thread(name);
        let handle = builder.spawn(move || {
            feature.run_guarded(|| work(&signal));
        })?;
        let thread = handle.thread().clone();
        self.on_shutdown(move || {
            stop.0.store(true, Release);
            handle.thread().unpark();
            let _ = handle.join();
        });
        Ok(thread)
    }

    pub fn thread(name: &str) -> thread::Builder {
        thread::Builder::new().name(format!("p101 {name}"))
    }

    /// Registers a step of the shutdown, which may wait for a thread. The last one registered runs
    /// first.
    pub fn on_shutdown(&mut self, step: impl FnOnce() + 'static) {
        self.shutdown_steps.push(Box::new(step))
    }

    /// Opens the log. Call this before any step is registered, because the log has to close last. If
    /// the folder cannot be written to, there is no log.
    pub fn open_log(&mut self, folder: &Path, commit: &str) {
        let Ok(file) = Log::open_file(folder) else {
            return;
        };
        let last_line = || {
            let reasons = Shutdown::reasons().join("; ");
            format!("shutdown ended, the game plays on: {reasons}")
        };
        if !Log::DETAILED {
            let repository = env!("CARGO_PKG_REPOSITORY");
            Log::write_now(format_args!("start {commit}, {repository}"));
            Log::install_release();
            self.on_shutdown(move || {
                Log::write_now(last_line());
                drop(file);
            });
        } else if let Ok(log) = Log::start_writer(file) {
            log.install_global();
            self.on_shutdown(move || log.close(last_line()));
        }
    }

    /// Publishes [`ClientChanges`] even if `setup` panics. Waits for shutdown only if there
    /// are steps to run.
    fn run(setup: impl FnOnce(&mut Self)) {
        let mut session = Self {
            shutdown_steps: Vec::new(),
        };
        let feature = Feature::new("main thread");
        feature.run_guarded(|| setup(&mut session));
        ClientChanges::publish();
        if session.shutdown_steps.is_empty() {
            return;
        }
        Shutdown::wait_for_request();
        while let Some(step) = session.shutdown_steps.pop() {
            feature.run_guarded(step);
        }
    }
}

#[cfg(test)]
mod tests;
