//! Records the game's device calls for playback on the draw thread.

mod call_target;
mod command_buffer;
mod command_encoder;
mod device_hooks;
mod draw_loop;
mod draw_worker;
mod loop_control;
#[cfg(test)]
mod tests;
mod worker_handle;

pub use command_buffer::DrawMarker;

use crate::plan_renderer::FAILED_COMPARISONS;
use command_buffer::SplitDraws;
use draw_loop::{DrawLoop, StopReason, Subject};
use p101_hooks::{Feature, Game};
use p101_mirror::live::PlanQueue;
use p101_scene::{
    stream::NodeId,
    world_split::{FrameId, OwnershipChanges, WorldFallback},
};
use std::{
    ffi::c_void,
    sync::{OnceLock, atomic::Ordering::Relaxed},
    thread,
    time::{Duration, Instant},
};

static FEATURE: Feature = Feature::new("draw thread");
static PLAN_QUEUE: OnceLock<PlanQueue> = OnceLock::new();

/// Call in this order: `begin_view`, `ready_loop_id`, `assign_units`, then each `insert_marker`.
pub struct DrawThread;

impl DrawThread {
    const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

    /// # Safety
    /// `direct3d` must be null or a live `IDirect3D9` whose library stays loaded.
    pub unsafe fn hook_device_creation(direct3d: *mut c_void) {
        unsafe { device_hooks::hook_device_creation(direct3d) };
    }

    /// Without this call no loop starts.
    pub fn set_plan_source(plans: PlanQueue) {
        let _ = PLAN_QUEUE.set(plans);
    }

    pub fn wait_for_loop_end() {
        let start = Instant::now();
        while DrawLoop::is_running() {
            if start.elapsed() > Self::SHUTDOWN_TIMEOUT {
                return tracing::warn!(
                    "draw thread still runs 2 s after the shutdown: the game has ended no frame since"
                );
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn ready_loop_id(game: Game<'_>) -> Result<u32, WorldFallback> {
        DrawLoop::try_with(game, DrawLoop::ready_loop_id).unwrap_or(Err(WorldFallback::NoDrawLoop))
    }

    pub fn begin_view(game: Game<'_>) {
        DrawLoop::try_with(game, |draw_loop| draw_loop.encoder.commands.begin_view());
    }

    pub fn assign_units(
        game: Game<'_>,
        frame: FrameId,
        units: Vec<NodeId>,
        camera_id: usize,
    ) -> Result<(), WorldFallback> {
        let draws = SplitDraws {
            frame,
            camera_id,
            units,
        };
        DrawLoop::try_with(game, |draw_loop| draw_loop.encoder.commands.split(draws))
            .ok_or(WorldFallback::NoDrawLoop)
    }

    pub fn insert_marker(game: Game<'_>, marker: DrawMarker) {
        DrawLoop::try_with(game, |draw_loop| {
            draw_loop.encoder.commands.insert_marker(marker);
        });
    }

    pub fn take_ownership_changes(game: Game<'_>) -> Vec<OwnershipChanges> {
        DrawLoop::try_with(game, |draw_loop| draw_loop.worker.take_ownership_changes())
            .unwrap_or_default()
    }

    pub fn failed_comparisons(_: Game<'_>) -> u64 {
        FAILED_COMPARISONS.load(Relaxed)
    }

    pub fn on_frame_end_after_shutdown(_: Game<'_>) {
        let check = |draw_loop: &mut DrawLoop| {
            if draw_loop.encoder.buffer_locks.is_empty() {
                Err(StopReason::ShuttingDown)
            } else {
                Ok(())
            }
        };
        DrawLoop::with_loop(Subject::Loop, "end of frame", check, || ());
    }
}
