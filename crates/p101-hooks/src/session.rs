mod dll_entry;
mod shutdown;

pub use dll_entry::DllEntry;
pub use shutdown::Shutdown;

use crate::{ClientChanges, Feature, Log};
use std::{
    fmt::Display,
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

#[derive(Clone, Default)]
pub struct StopSignal(Arc<AtomicBool>);

impl StopSignal {
    /// Returns whether the thread may go on.
    pub fn sleep_unless_stopped(&self, time: Duration) -> bool {
        if !self.0.load(Acquire) {
            thread::park_timeout(time);
        }
        !self.0.load(Acquire)
    }
}

pub struct Session {
    shutdown_steps: Vec<Box<dyn FnOnce()>>,
}

impl Session {
    pub fn start(setup: impl FnOnce(&mut Self) + Send + 'static) -> io::Result<()> {
        let builder = Self::thread("main");
        builder.spawn(|| Self::run(setup)).map(drop)
    }

    /// The thread must end when its signal says so. A panic in it requests shutdown.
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

    /// The last one registered runs first.
    pub fn on_shutdown(&mut self, step: impl FnOnce() + 'static) {
        self.shutdown_steps.push(Box::new(step))
    }

    /// Call this before any step is registered, because the log has to close last.
    pub fn open_log(&mut self, folder: &Path, release_start: impl Display) {
        let Ok(file) = Log::open_file(folder) else {
            return;
        };
        let last_line = || {
            let reasons = Shutdown::reasons().join("; ");
            format!("shutdown ended, the game plays on: {reasons}")
        };
        if !Log::DETAILED {
            Log::write_now(release_start);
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
