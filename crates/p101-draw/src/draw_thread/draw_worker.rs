mod camera_draws;
mod extra;
mod frame_queue;
mod gpu_fence;
mod pace;
mod plans;
mod prediction;

use super::{
    FEATURE, PLAN_QUEUE,
    command_buffer::{CommandBuffer, SplitDraws},
    command_encoder::CommandEncoder,
    worker_handle::Reply,
};
use crate::{
    IS_LIMITED_TO_REFRESH_RATE, SharedDevice,
    commands::DeviceState,
    interleaver::Interleaver,
    plan_renderer::{PlanRenderer, SplitPlan},
    present_counts,
    refreshes::Refreshes,
    sprite::Sprites,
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
    collections::VecDeque,
    mem::replace,
    ptr::null,
    sync::{
        atomic::Ordering::{Relaxed, SeqCst},
        mpsc::{Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{Win32::Foundation::HWND, core::Interface};

/// Windows may wake a thread that much too late.
pub(super) const SPIN: Duration = Duration::from_millis(2);

#[derive(Debug, thiserror::Error)]
enum DrawError {
    #[error("the GPU did not finish a frame within a second")]
    GpuTimeout,
    #[error("Direct3D: {0}")]
    Direct3D(#[from] windows::core::Error),
}

pub(super) struct DrawWorker {
    device: SharedDevice,
    interleaver: Interleaver,
    renderer: PlanRenderer,
    plans: Plans,
    fence: GpuFence,
    frames: FrameQueue,
    /// When all waiting for plans is over. `None` while the loop runs.
    final_deadline: Option<Instant>,
    logged_errors: HashSet<PlanError>,
    /// The units of the last split frame that was played. Its extra frames draw them too.
    our_units: HashSet<NodeId>,
    last_frame: LastFrame,
    /// Oldest first, back to the newest one that is a refresh old.
    earlier_plans: VecDeque<FramePlan>,
    pace: FramePacing,
    camera_encoder: CameraDrawEncoder,
}

#[derive(Default)]
struct LastFrame {
    commands: CommandBuffer,
    plan: Option<FramePlan>,
}

#[derive(Default)]
struct DrawnFrame {
    is_drawn: bool,
    reply: Reply,
    plan: Option<FramePlan>,
}

impl DrawWorker {
    /// Time per frame to prepare resources for units the game still draws.
    const CREATION_BUDGET: Duration = Duration::from_millis(2);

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
            earlier_plans: VecDeque::new(),
            pace: FramePacing::new(),
            camera_encoder: CameraDrawEncoder::default(),
        })
    }

    pub fn run(&mut self, replies: &Sender<(Reply, CommandBuffer)>) {
        if let Some(Err(error)) = FEATURE.run_guarded(|| self.draw_frames(replies)) {
            tracing::warn!("draw thread failed: {error}");
        }
    }

    fn draw_frames(&mut self, replies: &Sender<(Reply, CommandBuffer)>) -> Result<(), DrawError> {
        let mut last_draw_time = Duration::ZERO;
        while let Some(mut commands) = self.frames.next() {
            let began = Instant::now();
            let expected_present_end = commands.expected_present_end.take();
            if let Some(expected_present_end) = &expected_present_end {
                let _ = expected_present_end.send(began + last_draw_time);
            }
            let refreshes = Refreshes::of_window(self.device.window());
            self.pace
                .begin_frame(began, refreshes, commands.frame_start);
            let (is_drawn, reply, buffer) = self.play_frame(commands);
            let _ = replies.send((reply, buffer));
            if is_drawn {
                self.present_game_frame(began)?;
                last_draw_time = began.elapsed();
                drop(expected_present_end);
                self.show_extra_frames()?;
                self.frames.receive();
            }
        }
        Ok(())
    }

    fn present_game_frame(&mut self, began: Instant) -> Result<(), DrawError> {
        let ready = self.finish_picture(began.elapsed())?;
        self.present_on_time()?;
        self.pace.record_cost(ready);
        present_counts::BY_DRAW_THREAD.fetch_add(1, SeqCst);
        Ok(())
    }

    fn finish_picture(&mut self, preparation: Duration) -> Result<Instant, DrawError> {
        if Sprites::are_in_use() {
            Sprites::draw(&self.device);
        }
        let is_limited = IS_LIMITED_TO_REFRESH_RATE.load(Relaxed);
        let is_behind = !self.pace.has_spare_time();
        self.fence.wait(is_limited || is_behind, |left| {
            is_behind && !is_limited && left <= preparation + SPIN && self.frames.has_next()
        })
    }

    fn present_on_time(&mut self) -> windows::core::Result<()> {
        let now = Instant::now();
        let earliest = self.pace.earliest_present(now);
        if IS_LIMITED_TO_REFRESH_RATE.load(Relaxed) {
            thread::sleep(earliest.saturating_duration_since(now));
        }
        while Instant::now() < earliest {
            thread::yield_now();
        }
        let (present, device) = (self.device.methods().Present, self.device.as_raw());
        unsafe { present(device, null(), null(), HWND::default(), null()) }.ok()
    }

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
        self.earlier_plans.extend(self.last_frame.plan.take());
        if !is_same_camera {
            self.earlier_plans.clear();
        }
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

    fn start_over(&mut self) {
        let _ = unsafe { (self.device.methods().EndScene)(self.device.as_raw()) };
        self.interleaver.rewind();
    }

    fn draw_or_skip(&mut self, commands: &CommandBuffer) -> DrawnFrame {
        if let Some(next) = self.frames.front()
            && next.starts_with_clear == Some(true)
        {
            self.interleaver
                .skip(commands.commands(), Some(next.commands()));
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

    /// After the end of the loop the frame is drawn, because the game goes on drawing into this picture.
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
            self.interleaver.skip(commands.commands(), None);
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

    /// An extra frame needs a clear at the start, because the back buffer still holds the last picture.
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

    /// Returns nothing at the end of the loop, whose last frame may lack a part of the engine's draws.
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

    /// Returns how many calls have failed.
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
