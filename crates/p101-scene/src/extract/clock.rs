use super::error::Interrupt;
use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

/// Returns the time since a fixed moment. The tests bring a clock of their own.
pub(crate) type Clock = fn() -> Duration;

/// The clock that the extraction and the draw thread share.
pub struct MonotonicClock;

impl MonotonicClock {
    /// Returns the time since the first call.
    pub fn now() -> Duration {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        START.elapsed()
    }
}

/// The time at which a piece of work began, from which its duration and its budgets count.
#[derive(Clone, Copy)]
pub(crate) struct WorkTimer {
    clock: Clock,
    start: Duration,
}

impl WorkTimer {
    pub fn start(clock: Clock) -> Self {
        let start = clock();
        Self { clock, start }
    }

    pub fn now(&self) -> Duration {
        (self.clock)()
    }

    pub fn elapsed(&self) -> Duration {
        self.now().saturating_sub(self.start)
    }

    /// Returns a budget that ends this long after the start.
    pub fn budget(&self, duration: Duration) -> Budget {
        Budget {
            clock: self.clock,
            deadline: self.start + duration,
            steps_until_check: 0,
        }
    }

    /// Returns a budget that ends `duration` after the start, but not before `min` from now.
    pub fn budget_with_min(&self, duration: Duration, min: Duration) -> Budget {
        self.budget(duration.max(self.elapsed() + min))
    }
}

/// A deadline for work in small steps, of which only every eighth reads the clock.
#[derive(Clone, Copy)]
pub(crate) struct Budget {
    clock: Clock,
    deadline: Duration,
    steps_until_check: u32,
}

impl Budget {
    pub const STEPS_PER_CHECK: u32 = 8;

    /// Counts a step. Fails with [`Interrupt::OutOfTime`] if the deadline has passed.
    pub fn step(&mut self) -> Result<(), Interrupt> {
        if self.steps_until_check == 0 {
            self.check()?;
            self.steps_until_check = Self::STEPS_PER_CHECK;
        }
        self.steps_until_check -= 1;
        Ok(())
    }

    /// Like [`Self::step`], but always reads the clock, and has the next step read it too. For use before
    /// or after expensive work.
    pub fn check(&mut self) -> Result<(), Interrupt> {
        self.steps_until_check = 0;
        if (self.clock)() >= self.deadline {
            return Err(Interrupt::OutOfTime);
        }
        Ok(())
    }
}
