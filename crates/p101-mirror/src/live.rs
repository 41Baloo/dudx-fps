use crate::{Mirror, plan::FramePlan};
use crossbeam_queue::ArrayQueue;
use p101_hooks::{Session, WorkerCores};
use p101_scene::stream::{Blob, MirrorFailed, ParseError, StreamReceiver};
use std::{
    io,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
    thread::Thread,
    time::Duration,
};

/// When it is full, a new plan replaces the oldest.
pub type PlanQueue = Arc<ArrayQueue<FramePlan>>;

/// After an error or a panic it needs a new snapshot.
pub struct LiveMirror {
    mirror: Mirror,
    plans: PlanQueue,
}

impl LiveMirror {
    pub const MAX_PLANS: usize = 16;
    const POLL_INTERVAL: Duration = Duration::from_millis(4);

    pub fn start(
        mut stream: StreamReceiver,
        session: &mut Session,
    ) -> io::Result<(Thread, PlanQueue)> {
        let plans = Self::plan_queue();
        let mirror_plans = plans.clone();
        let thread = session.spawn("mirror", move |stop| {
            let cores = WorkerCores::get();
            cores.assign_current_thread();
            let mut mirror = Self::new(mirror_plans, cores.count());
            while stop.sleep_unless_stopped(Self::POLL_INTERVAL) {
                stream.drain_into(|records, blobs| mirror.process(records, blobs));
            }
        })?;
        Ok((thread, plans))
    }

    pub fn plan_queue() -> PlanQueue {
        PlanQueue::new(ArrayQueue::new(Self::MAX_PLANS))
    }

    pub fn new(plans: PlanQueue, thread_count: usize) -> Self {
        Self {
            mirror: Mirror::new(thread_count),
            plans,
        }
    }

    /// `records` is one run of bytes in two parts.
    pub fn process(
        &mut self,
        records: [&[u8]; 2],
        blobs: impl IntoIterator<Item = Arc<Blob>>,
    ) -> Result<(), MirrorFailed> {
        self.mirror.receive_blobs(blobs);
        for part in records {
            self.mirror.receive(part);
        }
        let advance = || -> Result<(), ParseError> {
            while let Some(plan) = self.mirror.advance()? {
                self.plans.force_push(plan);
            }
            Ok(())
        };
        match catch_unwind(AssertUnwindSafe(advance)) {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(error)) => tracing::warn!("mirror failed: {error}"),
            Err(_) => tracing::warn!("mirror failed: it panicked"),
        }
        self.mirror.reset();
        self.clear_plans();
        Err(MirrorFailed)
    }

    fn clear_plans(&self) {
        while self.plans.pop().is_some() {}
    }
}

impl Drop for LiveMirror {
    fn drop(&mut self) {
        self.clear_plans();
    }
}
