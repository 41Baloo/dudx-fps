use super::{
    FEATURE,
    call_target::CallTarget,
    command_encoder::{CommandEncoder, EncodeError},
    device_hooks::BackBuffer,
    loop_control::StartError,
    worker_handle::WorkerHandle,
};
use crate::SharedDevice;
use p101_hooks::Game;
use p101_scene::world_split::WorldFallback;
use spin::{Mutex, MutexGuard};
use std::{
    ffi::c_void,
    time::{Duration, Instant},
};
use windows::{
    Win32::Foundation::S_OK,
    core::{HRESULT, Interface},
};

/// The running loop. A call of the game holds this lock while the loop answers it, and while it ends
/// the loop. The draw thread never waits for it.
static DRAW_LOOP: Mutex<Option<DrawLoop>> = Mutex::new(None);

/// Why the loop ended. The log puts the name of the call before it.
#[derive(Debug, thiserror::Error)]
pub(super) enum StopReason {
    #[cfg(feature = "testing")]
    #[error("requested")]
    Requested,
    #[error("performance_101 is shutting down")]
    ShuttingDown,
    #[error("the draw thread does not support this call")]
    UnsupportedCall,
    #[error(transparent)]
    Encode(#[from] EncodeError),
    #[error("a buffer is still locked")]
    BufferLocked,
    #[error("it presents only a part of the frame")]
    PartialPresent,
    #[error("the state block was made before the draw thread started")]
    OldStateBlock,
    #[error("it comes from another thread than the game's")]
    OtherThread,
    #[error("the draw thread stopped by itself")]
    WorkerStopped,
    #[error("it is for another device than the loop's")]
    OtherDevice,
    #[error("the game makes a new device")]
    NewDevice,
}

/// What a call is for.
#[derive(Clone, Copy)]
pub(super) enum Subject {
    /// The loop itself. Another thread always ends it.
    Loop,
    /// This device. If it is not the loop's, the game's thread ends the loop, and another thread leaves
    /// it alone.
    Device(*mut c_void),
    /// This buffer. If the loop does not know it, Direct3D answers and the loop goes on.
    Buffer(*mut c_void),
}

/// The game's side of a loop, which fills command buffers for the draw thread.
pub(super) struct DrawLoop {
    pub encoder: CommandEncoder,
    pub device: SharedDevice,
    pub back_buffer: BackBuffer,
    pub worker: WorkerHandle,
    started_at: Instant,
}

impl DrawLoop {
    /// Returns whether there is a loop. While another thread has the lock, the answer is `true` in any
    /// case.
    pub fn is_running() -> bool {
        DRAW_LOOP
            .try_lock()
            .is_none_or(|draw_loop| draw_loop.is_some())
    }

    /// Starts the loop and the draw thread for this device. What another thread sets on the device
    /// meanwhile may be lost.
    pub fn start(device: SharedDevice, back_buffer: BackBuffer) -> Result<(), StartError> {
        let _target = CallTarget::Direct3D.enter();
        let mut draw_loop = Self::lock();
        let encoder = CommandEncoder::new(&device, back_buffer.size())?;
        let worker = WorkerHandle::spawn(&device, encoder.state.clone())?;
        *draw_loop = Some(Self {
            encoder,
            device,
            back_buffer,
            worker,
            started_at: Instant::now(),
        });
        Ok(())
    }

    /// Takes the lock of the loop. The device calls of this thread must go to Direct3D by now, because
    /// one that asks the loop would wait for this lock forever.
    fn lock() -> MutexGuard<'static, Option<Self>> {
        loop {
            if let Some(running) = DRAW_LOOP.try_lock() {
                return running;
            }
            CallTarget::answer_messages();
        }
    }

    /// Runs `work` with the loop in place of a call of the game.
    ///
    /// Without a loop, or inside a call of ours, the call goes to Direct3D. The loop ends first if `work`
    /// fails, if the game's thread makes the call for another device, or if another thread makes it for
    /// something that the loop uses.
    ///
    /// The lock is released before `call_original` runs, because Direct3D may wait there for a thread
    /// that waits for the lock.
    #[inline(always)]
    pub fn with_loop<R>(
        subject: Subject,
        call: &'static str,
        work: impl FnOnce(&mut Self) -> Result<R, StopReason>,
        call_original: impl FnOnce() -> R,
    ) -> R {
        if CallTarget::current() != CallTarget::Loop {
            return call_original();
        }
        let _target = CallTarget::Direct3D.enter();
        let is_game_thread = Game::try_with(|_| ()).is_some();
        let answer = if is_game_thread {
            Self::answer(subject, call, work)
        } else {
            Self::end_from_other_thread(subject, call);
            None
        };
        answer.unwrap_or_else(call_original)
    }

    /// What [`with_loop`](Self::with_loop) does on the game's thread. Returns `None` if Direct3D answers.
    #[inline(always)]
    fn answer<R>(
        subject: Subject,
        call: &'static str,
        work: impl FnOnce(&mut Self) -> Result<R, StopReason>,
    ) -> Option<R> {
        let mut running = Self::lock();
        let draw_loop = running.as_mut()?;
        if matches!(subject, Subject::Device(_)) && !draw_loop.uses(subject) {
            Self::end(running, call, StopReason::OtherDevice);
            return None;
        }
        let result = FEATURE.run_guarded(|| work(draw_loop));
        match result.unwrap_or(Err(StopReason::ShuttingDown)) {
            Ok(answer) => Some(answer),
            Err(reason) => {
                Self::end(running, call, reason);
                None
            }
        }
    }

    /// Ends the loop if it uses what a thread other than the game's makes a call for, but first gives the
    /// game up to a second to unlock its buffers.
    #[cold]
    fn end_from_other_thread(subject: Subject, call: &'static str) {
        const UNLOCK_TIMEOUT: Duration = Duration::from_secs(1);
        let mut running = Self::lock();
        let deadline = Instant::now() + UNLOCK_TIMEOUT;
        while let Some(draw_loop) = running.as_ref()
            && draw_loop.uses(subject)
        {
            if draw_loop.encoder.buffer_locks.is_empty() || Instant::now() > deadline {
                return Self::end(running, call, StopReason::OtherThread);
            }
            drop(running);
            CallTarget::answer_messages();
            running = Self::lock();
        }
    }

    fn uses(&self, subject: Subject) -> bool {
        match subject {
            Subject::Loop => true,
            Subject::Device(device) => self.device.as_raw() == device,
            Subject::Buffer(buffer) => self.encoder.objects.contains(buffer),
        }
    }

    #[cold]
    fn end(mut running: MutexGuard<'static, Option<Self>>, call: &'static str, reason: StopReason) {
        if let Some(ended) = running.take() {
            FEATURE.run_guarded(|| ended.finish(call, reason));
        }
    }

    /// Runs `work` with the loop, or returns `None` if there is none. For work of the host, and for calls
    /// of the game that never end the loop.
    pub fn try_with<R>(_: Game<'_>, work: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let work = |draw_loop: &mut Self| Ok(Some(work(draw_loop)));
        Self::with_loop(Subject::Loop, "the host", work, || None)
    }

    /// Lets the encoder write a method of the device into the command buffer.
    #[inline(always)]
    pub fn encode(
        device: *mut c_void,
        call: &'static str,
        work: impl FnOnce(&mut CommandEncoder) -> Result<(), EncodeError>,
        call_original: impl FnOnce() -> HRESULT,
    ) -> HRESULT {
        let encode = |draw_loop: &mut Self| {
            work(&mut draw_loop.encoder)?;
            Ok(S_OK)
        };
        Self::with_loop(Subject::Device(device), call, encode, call_original)
    }

    pub fn stop_and_call_original<R>(
        device: *mut c_void,
        call: &'static str,
        call_original: impl FnOnce() -> R,
    ) -> R {
        let stop = |_: &mut Self| Err(StopReason::UnsupportedCall);
        Self::with_loop(Subject::Device(device), call, stop, call_original)
    }

    pub fn stop(call: &'static str, reason: StopReason) {
        Self::with_loop(Subject::Loop, call, |_| Err(reason), || ());
    }

    /// Hands the finished command buffer to the draw thread and goes on with an empty one. Waits
    /// while the draw thread is too far behind.
    pub fn submit_frame(&mut self) -> Result<(), StopReason> {
        if FEATURE.is_closed() {
            return Err(StopReason::ShuttingDown);
        }
        if !self.encoder.buffer_locks.is_empty() {
            return Err(StopReason::BufferLocked);
        }
        let next = self.worker.wait_for_buffer()?;
        let finished = self.encoder.finish_frame(next);
        self.worker.submit(finished)
    }

    pub fn ready_loop_id(&mut self) -> Result<u32, WorldFallback> {
        let CommandEncoder {
            commands, loop_id, ..
        } = &self.encoder;
        if commands.split_draws.is_some() {
            Err(WorldFallback::AlreadySplit)
        } else if !self.worker.has_plan() {
            Err(WorldFallback::NoPlan)
        } else {
            Ok(*loop_id)
        }
    }

    /// Joins the draw thread, plays what it has left and gives the device the game's settings.
    #[cold]
    fn finish(self, call: &'static str, reason: StopReason) {
        let wait_start = Instant::now();
        let failure_count = self.worker.join().finish(self.encoder);
        let run_time = self.started_at.elapsed().as_secs_f64();
        let wait_time = wait_start.elapsed().as_secs_f64() * 1000.;
        tracing::info!(
            "draw thread stopped: {call}: {reason}; it ran {run_time:.1} s, the game waited {wait_time:.2} ms for it"
        );
        if failure_count > 0 {
            tracing::warn!("draw thread: {failure_count} device calls failed while it ran");
        }
    }
}
