use super::CommandBuffer;
use std::{
    collections::VecDeque,
    sync::mpsc::{Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

/// The frames that the game has submitted and the draw thread has not begun.
pub(super) struct FrameQueue {
    submitted: Receiver<CommandBuffer>,
    received: VecDeque<CommandBuffer>,
}

impl FrameQueue {
    pub fn new(submitted: Receiver<CommandBuffer>) -> Self {
        Self {
            submitted,
            received: VecDeque::new(),
        }
    }

    /// Waits for the next frame and takes it. Returns `None` once the loop has ended and no frame is
    /// left.
    pub fn next(&mut self) -> Option<CommandBuffer> {
        self.receive();
        self.received
            .pop_front()
            .or_else(|| self.submitted.recv().ok())
    }

    /// Returns the frame that follows, if the game had submitted it when the current one was taken.
    pub fn front(&self) -> Option<&CommandBuffer> {
        self.received.front()
    }

    /// Adds a frame after all that were submitted.
    pub fn push(&mut self, frame: CommandBuffer) {
        self.receive();
        self.received.push_back(frame);
    }

    /// Waits until this time and returns `true`, or `false` as soon as a frame comes or the loop ends.
    pub fn stays_empty_until(&mut self, until: Instant) -> bool {
        /// Windows may wake a thread that much too late.
        const SPIN: Duration = Duration::from_millis(2);
        while self.received.is_empty() {
            let left = until.saturating_duration_since(Instant::now());
            match self.submitted.recv_timeout(left.saturating_sub(SPIN)) {
                Ok(frame) => self.received.push_back(frame),
                Err(RecvTimeoutError::Disconnected) => return false,
                Err(RecvTimeoutError::Timeout) if left.is_zero() => return true,
                Err(RecvTimeoutError::Timeout) => thread::yield_now(),
            }
        }
        false
    }

    /// Takes what the game has submitted by now.
    fn receive(&mut self) {
        self.received.extend(self.submitted.try_iter());
    }
}
