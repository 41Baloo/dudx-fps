use p101_mirror::{live::PlanQueue, plan::FramePlan};
use p101_scene::world_split::FrameId;
use std::{
    cmp::Ordering,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub(super) enum PlanError {
    #[error("the plan of a later frame came first")]
    Overtaken,
    #[error("the plan did not come in time")]
    TimedOut,
    #[error("the draw thread is stopping")]
    Stopped,
}

pub(super) struct Plans {
    queue: Option<PlanQueue>,
    pending: Option<FramePlan>,
}

impl Plans {
    pub const TIMEOUT: Duration = Duration::from_millis(4);
    pub const LAST_TIMEOUT: Duration = Duration::from_millis(50);

    pub fn new(queue: Option<PlanQueue>) -> Self {
        Self {
            queue,
            pending: None,
        }
    }

    pub fn stop(&mut self) {
        *self = Self::new(None);
    }

    fn pop(&mut self) -> Option<FramePlan> {
        self.pending.take().or_else(|| self.queue.as_ref()?.pop())
    }

    pub fn wait_for(&mut self, frame: FrameId, deadline: Instant) -> Result<FramePlan, PlanError> {
        loop {
            while let Some(plan) = self.pop() {
                let found = (plan.epoch.number, plan.number);
                match found.cmp(&(frame.epoch.number, frame.number)) {
                    Ordering::Less => {}
                    Ordering::Equal => return Ok(plan),
                    Ordering::Greater => {
                        self.pending = Some(plan);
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

    pub fn has_plan_since(&mut self, frame_start: Duration) -> bool {
        while let Some(plan) = self.pop() {
            if plan.timestamp >= frame_start {
                self.pending = Some(plan);
                return true;
            }
        }
        false
    }
}
