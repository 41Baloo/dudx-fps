use p101_mirror::{live::PlanQueue, plan::FramePlan};
use p101_scene::world_split::FrameId;
use std::{
    cmp::Ordering,
    thread,
    time::{Duration, Instant},
};

/// Why a split frame has no plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub(super) enum PlanError {
    #[error("the plan of a later frame came first")]
    Overtaken,
    #[error("the plan did not come in time")]
    TimedOut,
    #[error("the draw thread is stopping")]
    Stopped,
}

/// The mirror's frame plans as the draw thread takes them, in the order of the frames.
pub(super) struct Plans {
    /// `None` if there are no plans any more.
    queue: Option<PlanQueue>,
    /// The first plan that no frame has asked for yet.
    next: Option<FramePlan>,
}

impl Plans {
    /// How long a split frame waits for its plan.
    pub const TIMEOUT: Duration = Duration::from_millis(4);
    /// How long all frames together wait for their plans once the loop has ended.
    pub const LAST_TIMEOUT: Duration = Duration::from_millis(50);

    pub fn new(queue: Option<PlanQueue>) -> Self {
        Self { queue, next: None }
    }

    /// Takes no plan any more.
    pub fn stop(&mut self) {
        *self = Self::new(None);
    }

    fn pop(&mut self) -> Option<FramePlan> {
        self.next.take().or_else(|| self.queue.as_ref()?.pop())
    }

    /// Returns the plan of this frame, or the reason why there is none. Waits for it until
    /// `deadline` and drops the plans of earlier frames.
    pub fn wait_for(&mut self, frame: FrameId, deadline: Instant) -> Result<FramePlan, PlanError> {
        loop {
            while let Some(plan) = self.pop() {
                let found = (plan.epoch.number, plan.number);
                match found.cmp(&(frame.epoch.number, frame.number)) {
                    Ordering::Less => {}
                    Ordering::Equal => return Ok(plan),
                    Ordering::Greater => {
                        self.next = Some(plan);
                        return Err(PlanError::Overtaken);
                    }
                }
            }
            if self.queue.is_none() {
                return Err(PlanError::Stopped);
            }
            if Instant::now() > deadline {
                return Err(PlanError::TimedOut);
            }
            thread::yield_now();
        }
    }

    /// Returns whether there is a plan of a frame that was sent at this time or later. That plan stays for
    /// the next request, earlier ones are dropped.
    pub fn has_plan_since(&mut self, frame_start: Duration) -> bool {
        while let Some(plan) = self.pop() {
            if plan.timestamp >= frame_start {
                self.next = Some(plan);
                return true;
            }
        }
        false
    }
}
