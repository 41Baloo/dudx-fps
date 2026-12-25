use super::{
    call_target::CallTarget, command_buffer::CommandBuffer, draw_loop::StopReason,
    draw_worker::DrawWorker, loop_control::StartError,
};
use crate::{IS_LIMITED_TO_REFRESH_RATE, SharedDevice, commands::DeviceState};
use p101_hooks::Session;
use p101_mirror::live::LiveMirror;
use p101_scene::world_split::OwnershipChanges;
use std::{
    mem::take,
    sync::{
        atomic::Ordering::Relaxed,
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The running draw thread, as the game's thread sees it.
pub(super) struct WorkerHandle {
    thread: JoinHandle<DrawWorker>,
    /// The worker has the receiver and outlives the thread, so no frame is lost.
    submitted: Sender<CommandBuffer>,
    /// The replies to played frames, each with the buffer of the frame before. That of the played one
    /// stays for extra frames.
    played: Receiver<(Reply, CommandBuffer)>,
    /// How many submitted frames have no reply yet.
    queued_frames: usize,
    /// Buffers of played frames, for later ones.
    free_buffers: Vec<CommandBuffer>,
    /// Whether the newest reply says that the mirror had a plan.
    has_plan: bool,
    ownership_changes: Vec<OwnershipChanges>,
    game_frame_start: Instant,
}

/// What the draw thread answers to a frame.
#[derive(Default)]
pub(super) struct Reply {
    /// Whether the mirror had a plan for the frame.
    pub has_plan: bool,
    pub ownership_changes: Option<OwnershipChanges>,
}

impl WorkerHandle {
    /// The mirror must have room for every queued frame and the one the game is recording.
    const MAX_QUEUED_FRAMES: usize = LiveMirror::MAX_PLANS - 1;

    /// Starts the draw thread for a device that has these settings.
    pub fn spawn(device: &SharedDevice, state: Box<DeviceState>) -> Result<Self, StartError> {
        let (submitted, frames) = mpsc::channel();
        let (replies, played) = mpsc::channel();
        let mut worker = DrawWorker::new(device.clone(), state, frames)?;
        let thread = Session::thread("draw").spawn(move || {
            CallTarget::run_direct(|| worker.run(&replies));
            worker
        })?;
        Ok(Self {
            thread,
            submitted,
            played,
            queued_frames: 0,
            free_buffers: Vec::new(),
            has_plan: false,
            ownership_changes: Vec::new(),
            game_frame_start: Instant::now(),
        })
    }

    /// Fails if the draw thread has stopped by itself, as it does when the device is lost.
    pub fn ensure_running(&self) -> Result<(), StopReason> {
        if self.thread.is_finished() {
            return Err(StopReason::WorkerStopped);
        }
        Ok(())
    }

    /// Waits while the draw thread is too far behind. Returns a buffer for the next frame, which may still
    /// hold an old one.
    pub fn wait_for_buffer(&mut self) -> Result<CommandBuffer, StopReason> {
        wait_until(|| {
            self.take_played();
            self.queued_frames < Self::MAX_QUEUED_FRAMES || self.thread.is_finished()
        });
        self.ensure_running()?;
        Ok(self.free_buffers.pop().unwrap_or_default())
    }

    pub fn submit(&mut self, mut frame: CommandBuffer) -> Result<(), StopReason> {
        let expected_present_end = IS_LIMITED_TO_REFRESH_RATE.load(Relaxed).then(|| {
            let (sender, receiver) = mpsc::channel();
            frame.expected_present_end = Some(sender);
            receiver
        });
        let sent = self.submitted.send(frame);
        sent.map_err(|_| StopReason::WorkerStopped)?;
        self.queued_frames += 1;
        if let Some(expected_present_end) = expected_present_end {
            self.wait_to_start_next_frame(expected_present_end);
            self.game_frame_start = Instant::now();
        }
        Ok(())
    }

    fn wait_to_start_next_frame(&self, present_end: Receiver<Instant>) {
        const STEP: Duration = Duration::from_millis(1);
        let time_needed = self.game_frame_start.elapsed() + super::draw_worker::SPIN;
        let mut next_start = None;
        wait_until(|| {
            if let Some(start) = next_start {
                let now = Instant::now();
                if now >= start || present_end.try_recv() == Err(TryRecvError::Disconnected) {
                    return true;
                }
                std::thread::sleep(STEP.min(start - now));
            } else {
                match present_end.recv_timeout(STEP) {
                    Ok(end) => next_start = Some(end - time_needed),
                    Err(RecvTimeoutError::Disconnected) => return true,
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
            self.thread.is_finished() || !IS_LIMITED_TO_REFRESH_RATE.load(Relaxed)
        });
    }

    /// Returns whether the mirror had a plan for the newest frame that was played.
    pub fn has_plan(&mut self) -> bool {
        self.take_played();
        self.has_plan
    }

    pub fn take_ownership_changes(&mut self) -> Vec<OwnershipChanges> {
        self.take_played();
        take(&mut self.ownership_changes)
    }

    /// Lets the draw thread finish and returns its worker, which has frames left only if the thread has
    /// stopped by itself.
    pub fn join(self) -> DrawWorker {
        let Self {
            thread, submitted, ..
        } = self;
        drop(submitted);
        wait_until(|| thread.is_finished());
        let worker = thread.join();
        worker.expect("the draw thread catches its panics")
    }

    fn take_played(&mut self) {
        for (reply, buffer) in self.played.try_iter() {
            self.queued_frames -= 1;
            self.has_plan = reply.has_plan;
            self.ownership_changes.extend(reply.ownership_changes);
            self.free_buffers.push(buffer);
        }
    }
}

/// Waits for something that the draw thread does. Logs once if that takes long.
fn wait_until(mut is_done: impl FnMut() -> bool) {
    const LONG: Duration = Duration::from_secs(1);
    let start = Instant::now();
    let mut has_warned = false;
    while !is_done() {
        if !has_warned && start.elapsed() > LONG {
            has_warned = true;
            tracing::warn!("draw thread: the game's thread has waited over 1 s for it");
        }
        CallTarget::answer_messages();
    }
}
