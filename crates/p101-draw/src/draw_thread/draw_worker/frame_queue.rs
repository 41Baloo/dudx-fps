use super::{CommandBuffer, SPIN};
use std::{
    collections::VecDeque,
    sync::mpsc::{Receiver, RecvTimeoutError},
    thread,
    time::Instant,
};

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

    pub fn next(&mut self) -> Option<CommandBuffer> {
        if self.received.is_empty() {
            self.receive();
        }
        self.received
            .pop_front()
            .or_else(|| self.submitted.recv().ok())
    }

    /// `None` also if the next frame is submitted but not received yet.
    pub fn front(&self) -> Option<&CommandBuffer> {
        self.received.front()
    }

    pub fn has_next(&mut self) -> bool {
        self.receive();
        !self.received.is_empty()
    }

    pub fn push(&mut self, frame: CommandBuffer) {
        self.receive();
        self.received.push_back(frame);
    }

    pub fn stays_empty_until(&mut self, until: Instant) -> bool {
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

    pub fn receive(&mut self) {
        self.received.extend(self.submitted.try_iter());
    }
}

#[test]
fn arrivals_during_skips_wait_for_the_next_batch() {
    let (sender, receiver) = std::sync::mpsc::channel();
    let mut frames = FrameQueue::new(receiver);
    sender.send(CommandBuffer::default()).unwrap();
    sender.send(CommandBuffer::default()).unwrap();
    frames.next().unwrap();
    sender.send(CommandBuffer::default()).unwrap();
    frames.next().unwrap();
    assert!(frames.front().is_none());
}
