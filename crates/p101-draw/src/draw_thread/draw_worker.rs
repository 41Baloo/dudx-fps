//! The work of the draw thread: it plays the command buffers, puts our draws in between and presents
//! the frames.
//!
//! | Frame of the game | What becomes of it |
//! |---|---|
//! | The next one has come already, and clears the whole target first | dropped: only its writes into buffers are played |
//! | It is not split | played as the game recorded it |
//! | It is split, and its plan comes in time | played with our draws in between, and moved on to its refresh if it can be |
//! | It is split, but has no plan | not presented, like a dropped one |
//!
//! After a split frame extra ones show it again, moved on, until the game's next frame comes. When the
//! loop ends, the thread that ended it plays what is left ([`DrawWorker::finish`]).

mod camera_draws;
mod extra;
mod frame_queue;
mod gpu_fence;
mod pace;
mod plans;
mod prediction;
#[cfg(test)]
mod tests;

use super::{
    FEATURE, PLAN_QUEUE,
    command_buffer::{CommandBuffer, SplitDraws},
    command_encoder::CommandEncoder,
    worker_handle::Reply,
};
use crate::{
    SharedDevice,
    commands::DeviceState,
    interleaver::Interleaver,
    plan_renderer::{PlanRenderer, SplitPlan},
    present_counts,
    refreshes::Refreshes,
};
use camera_draws::CameraDrawEncoder;
use frame_queue::FrameQueue;
use gpu_fence::GpuFence;
use hashbrown::HashSet;
use p101_mirror::plan::FramePlan;
use p101_scene::{stream::NodeId, world_split::OwnershipChanges};
use pace::FramePacing;
use plans::{PlanError, Plans};
use prediction::Prediction;
use std::{
    mem::replace,
    ptr::null,
    sync::{
        atomic::Ordering::SeqCst,
        mpsc::{Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{Win32::Foundation::HWND, core::Interface};

/// Why the draw thread stopped by itself.
#[derive(Debug, thiserror::Error)]
enum DrawError {
    #[error("the GPU did not finish a frame within a second")]
    GpuTimeout,
    #[error("Direct3D: {0}")]
    Direct3D(#[from] windows::core::Error),
}

/// The draw thread's side of a loop.
pub(super) struct DrawWorker {
    device: SharedDevice,
    interleaver: Interleaver,
    renderer: PlanRenderer,
    plans: Plans,
    fence: GpuFence,
    frames: FrameQueue,
    /// When all waiting for plans is over. `None` while the loop runs.
    final_deadline: Option<Instant>,
    /// Errors that the log names already.
    logged_errors: HashSet<PlanError>,
    /// The units of the last split frame that was played. Its extra frames draw them too.
    our_units: HashSet<NodeId>,
    last_frame: LastFrame,
    /// What the newest frame is moved on from: the newest plan before its own. `None` if a frame since had
    /// another camera or was not split.
    previous_plan: Option<FramePlan>,
    pace: FramePacing,
    camera_encoder: CameraDrawEncoder,
}

/// The last frame, for extra frames that show it again.
#[derive(Default)]
struct LastFrame {
    commands: CommandBuffer,
    /// For its extra frames, and what the next frame is moved on from. `None` if it may be used for neither.
    plan: Option<FramePlan>,
}

/// What came of a frame. By default its calls were skipped.
#[derive(Default)]
struct DrawnFrame {
    is_drawn: bool,
    reply: Reply,
    /// The plan for [`LastFrame`].
    plan: Option<FramePlan>,
}

impl DrawWorker {
    /// Time per frame to prepare resources for units the game still draws.
    const CREATION_BUDGET: Duration = Duration::from_millis(2);

    /// Takes the settings that the device has now.
    pub fn new(
        device: SharedDevice,
        state: Box<DeviceState>,
        submitted: Receiver<CommandBuffer>,
    ) -> windows::core::Result<Self> {
        Ok(Self {
            interleaver: Interleaver::new(device.clone(), state),
            fence: GpuFence::new(&device)?,
            renderer: PlanRenderer::new(device.clone()),
            device,
            plans: Plans::new(PLAN_QUEUE.get().cloned()),
            frames: FrameQueue::new(submitted),
            final_deadline: None,
            logged_errors: HashSet::new(),
            our_units: HashSet::new(),
            last_frame: LastFrame::default(),
            previous_plan: None,
            pace: FramePacing::new(),
            camera_encoder: CameraDrawEncoder::default(),
        })
    }

    /// Draws the submitted frames until the loop ends or the device fails. Before it waits for the GPU
    /// or a refresh, it sends the reply to the frame and gives a free buffer back.
    pub fn run(&mut self, replies: &Sender<(Reply, CommandBuffer)>) {
        if let Some(Err(error)) = FEATURE.run_guarded(|| self.draw_frames(replies)) {
            tracing::warn!("draw thread failed: {error}");
        }
    }

    fn draw_frames(&mut self, replies: &Sender<(Reply, CommandBuffer)>) -> Result<(), DrawError> {
        while let Some(commands) = self.frames.next() {
            let began = Instant::now();
            let refreshes = Refreshes::of_window(self.device.window());
            self.pace
                .begin_frame(began, refreshes, commands.frame_start);
            let (is_drawn, reply, buffer) = self.play_frame(commands);
            let _ = replies.send((reply, buffer));
            if is_drawn {
                self.present_game_frame()?;
                self.show_extra_frames()?;
            }
        }
        Ok(())
    }

    /// Presents the finished frame of the game at its refresh.
    fn present_game_frame(&mut self) -> Result<(), DrawError> {
        self.fence.wait()?;
        self.pace.record_cost(Instant::now());
        self.present_on_time()?;
        present_counts::BY_DRAW_THREAD.fetch_add(1, SeqCst);
        Ok(())
    }

    /// Waits while the compositor would show the frame a refresh too early, then presents it.
    fn present_on_time(&mut self) -> windows::core::Result<()> {
        let mut now = Instant::now();
        let earliest = self.pace.earliest_present(now);
        while now < earliest {
            thread::yield_now();
            now = Instant::now();
        }
        let (present, device) = (self.device.methods().Present, self.device.as_raw());
        unsafe { present(device, null(), null(), HWND::default(), null()) }.ok()
    }

    /// Draws a frame or skips it. Returns whether it is drawn, the reply to it and the buffer of the frame
    /// before.
    ///
    /// After a panic the frame is tried once more without plans, so that no write into a buffer is lost.
    fn play_frame(&mut self, mut commands: CommandBuffer) -> (bool, Reply, CommandBuffer) {
        for object in &self.last_frame.commands.unused_objects {
            self.camera_encoder.remove_object(*object);
            self.interleaver.objects.remove(*object);
        }
        commands.released_objects.clear();
        for object in commands.new_objects.drain(..) {
            self.interleaver.objects.insert(object);
        }
        let camera_of = |frame: &CommandBuffer| Some(frame.split_draws.as_ref()?.camera_id);
        let is_same_camera = camera_of(&self.last_frame.commands) == camera_of(&commands);
        let last_plan = self.last_frame.plan.take().or(self.previous_plan.take());
        self.previous_plan = last_plan.filter(|_| is_same_camera);
        self.interleaver.begin_frame();
        let drawn = FEATURE
            .run_guarded(|| self.draw_or_skip(&commands))
            .or_else(|| {
                self.start_over();
                self.plans.stop();
                FEATURE.run_guarded(|| self.draw_or_skip(&commands))
            });
        let DrawnFrame {
            is_drawn,
            reply,
            plan,
        } = drawn.unwrap_or_default();
        let last_frame = replace(&mut self.last_frame, LastFrame { commands, plan });
        (is_drawn, reply, last_frame.commands)
    }

    /// Returns to the start of a frame that was not finished.
    fn start_over(&mut self) {
        let _ = unsafe { (self.device.methods().EndScene)(self.device.as_raw()) };
        self.interleaver.rewind();
    }

    fn draw_or_skip(&mut self, commands: &CommandBuffer) -> DrawnFrame {
        let next = self.frames.front();
        if next.is_some_and(|next| next.starts_with_clear == Some(true)) {
            self.interleaver.skip(commands.commands());
            return DrawnFrame {
                reply: self.reply_without_split(commands),
                ..Default::default()
            };
        }
        let Some(split_draws) = &commands.split_draws else {
            self.interleaver.play_all(commands.commands());
            return DrawnFrame {
                is_drawn: true,
                reply: self.reply_without_split(commands),
                plan: None,
            };
        };
        let deadline = self.final_deadline;
        let deadline = deadline.unwrap_or_else(|| Instant::now() + Plans::TIMEOUT);
        match self.plans.wait_for(split_draws.frame, deadline) {
            Ok(plan) => self.draw_split(commands, split_draws, plan),
            Err(error) => self.draw_or_skip_without_plan(commands, error),
        }
    }

    /// Skips a split frame. Once the loop has ended, it draws the frame without our units instead, because
    /// the game goes on drawing into this picture.
    fn draw_or_skip_without_plan(
        &mut self,
        commands: &CommandBuffer,
        error: PlanError,
    ) -> DrawnFrame {
        let has_ended = self.final_deadline.is_some();
        if has_ended {
            tracing::info!("draw thread: a last frame is shown without our units: {error}");
            self.interleaver.play_all(commands.commands());
        } else {
            if self.logged_errors.insert(error) {
                tracing::info!("draw thread: frame not presented: {error}");
            }
            self.interleaver.skip(commands.commands());
        }
        DrawnFrame {
            is_drawn: has_ended,
            ..Default::default()
        }
    }

    fn reply_without_split(&mut self, commands: &CommandBuffer) -> Reply {
        Reply {
            has_plan: self.plans.has_plan_since(commands.frame_start),
            ownership_changes: None,
        }
    }

    /// Draws the frame, and moves it on to its refresh if it can.
    ///
    /// Only a frame that begins with a clear can be played again for an extra one, because the back
    /// buffer still holds the last picture. One without units of ours stays as the engine drew it. After
    /// either there are no extra frames, and the next frame is not moved on from it.
    fn draw_split(
        &mut self,
        commands: &CommandBuffer,
        split_draws: &SplitDraws,
        plan: FramePlan,
    ) -> DrawnFrame {
        let can_move_on = self.final_deadline.is_none()
            && commands.starts_with_clear == Some(true)
            && !split_draws.units.is_empty();
        let prediction = can_move_on.then(|| self.predict(commands, &plan)).flatten();
        let ownership_changes = self.play_split(commands, split_draws, &plan, prediction.as_ref());
        DrawnFrame {
            is_drawn: true,
            reply: Reply {
                has_plan: true,
                ownership_changes,
            },
            plan: can_move_on.then_some(plan),
        }
    }

    /// Plays a frame with our units in it, and returns what has changed about who draws which unit.
    /// Returns nothing at the end of the loop, whose last frame may lack a part of the engine's
    /// draws.
    fn play_split(
        &mut self,
        commands: &CommandBuffer,
        split_draws: &SplitDraws,
        plan: &FramePlan,
        prediction: Option<&Prediction>,
    ) -> Option<OwnershipChanges> {
        self.our_units.clear();
        self.our_units.extend(split_draws.units.iter().copied());
        let (shown_plan, camera_draws) = match prediction {
            Some(prediction) => (&prediction.plan, &prediction.engine_draws[..]),
            None => (plan, &[][..]),
        };
        let split = SplitPlan {
            plan: shown_plan,
            our_units: &self.our_units,
        };
        let fallbacks =
            self.renderer
                .prepare(&split, Self::CREATION_BUDGET, &self.interleaver.objects);
        let engine_plan = self.final_deadline.is_none().then_some(plan);
        let parts = commands.commands_by_marker();
        self.renderer.play(
            &split,
            parts,
            engine_plan,
            camera_draws,
            &mut self.interleaver,
        );
        engine_plan?;
        let changes = self.renderer.take_ownership_changes(&split, &fallbacks);
        let frame = split_draws.frame;
        (!changes.is_empty()).then_some(OwnershipChanges { frame, changes })
    }

    /// Ends the loop, on the thread that stopped it: plays the frames that are left and `encoder`'s
    /// unfinished one without presenting them, and gives the device the game's settings. Returns how many
    /// calls have failed.
    pub fn finish(mut self, mut encoder: CommandEncoder) -> u32 {
        self.frames
            .push(encoder.finish_frame(CommandBuffer::default()));
        self.final_deadline = Some(Instant::now() + Plans::LAST_TIMEOUT);
        while let Some(commands) = self.frames.next() {
            self.play_frame(commands);
        }
        self.interleaver.finish(&encoder.state)
    }
}
