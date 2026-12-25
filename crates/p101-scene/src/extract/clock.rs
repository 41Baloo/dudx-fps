use super::error::Interrupt;
use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};

pub(crate) type Clock = fn() -> Duration;

pub struct MonotonicClock;

impl MonotonicClock {
    pub fn now() -> Duration {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        START.elapsed()
    }
}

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

    pub fn budget(&self, duration: Duration) -> Budget {
        Budget {
            clock: self.clock,
            deadline: self.start + duration,
            steps_until_check: 0,
        }
    }

    pub fn budget_with_min(&self, duration: Duration, min: Duration) -> Budget {
        self.budget(duration.max(self.elapsed() + min))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Budget {
    clock: Clock,
    deadline: Duration,
    steps_until_check: u32,
}

impl Budget {
    const STEPS_PER_CHECK: u32 = 8;

    pub fn step(&mut self) -> Result<(), Interrupt> {
        if self.steps_until_check == 0 {
            self.check()?;
            self.steps_until_check = Self::STEPS_PER_CHECK;
        }
        self.steps_until_check -= 1;
        Ok(())
    }

    pub fn check(&mut self) -> Result<(), Interrupt> {
        self.steps_until_check = 0;
        if (self.clock)() >= self.deadline {
            return Err(Interrupt::OutOfTime);
        }
        Ok(())
    }
}
