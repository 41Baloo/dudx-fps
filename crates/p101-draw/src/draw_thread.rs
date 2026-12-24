//! The draw loop: while the game makes a frame, its device calls are recorded, and the draw thread plays
//! those of the frame before.
//!
//! On the game's thread:
//!
//! - `LoopControl` knows when to start a loop.
//! - `device_hooks` stand between the game and Direct3D. They hand the game's calls to the running
//!   loop, or on to Direct3D if there is none.
//! - `DrawLoop` is the running loop. Its `CommandEncoder` writes the calls into a `CommandBuffer`, and
//!   its `WorkerHandle` hands each frame to the draw thread and takes the played buffers back.
//!
//! On the draw thread `DrawWorker` plays the buffers with our draws and presents. The device stays the
//! game's, and both threads call it, but while a loop runs only the draw thread draws and changes
//! settings.
//!
//! A loop starts at the end of a `Present`, once the mirror has a plan, but not within two seconds after
//! the first `Present` without a loop. It ends at a call that can neither be recorded, answered nor
//! forwarded, when the draw thread has stopped by itself, and after a shutdown. The thread that ends it
//! waits for the draw thread, takes the worker back and plays the rest itself.
//!
//! Without a loop every call on the device goes to Direct3D. While one runs, it depends on who calls:
//!
//! | Caller | What becomes of the call |
//! |---|---|
//! | the game's thread | as `device_vtable` says: recorded or answered, forwarded, or the loop ends first. A call for another device ends it too, unless it is forwarded |
//! | another thread | forwarded, or the loop ends first, after up to a second for the game to unlock its buffers. A call for a device or a buffer that the loop does not know leaves it alone |
//! | Direct3D or an add-on, inside one of our calls | goes to Direct3D |
//! | a window procedure while we wait | goes to Direct3D, but a `Reset` is refused |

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

#[cfg(feature = "testing")]
pub(crate) use call_target::CallTarget;
pub use command_buffer::Marker;
#[cfg(feature = "testing")]
pub(crate) use device_hooks::GAME_WINDOW_CLASS;
#[cfg(feature = "testing")]
pub use device_hooks::before_present;
pub use device_hooks::has_game_window_class;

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

/// What the host calls to feed the draw loop and to wait for its end. Nothing of it runs on the draw
/// thread, and what only the game's thread may call takes a [`Game`].
///
/// To split the world's view the host calls, in this order: [`begin_view`](Self::begin_view),
/// [`ready_loop_id`](Self::ready_loop_id), [`assign_units`](Self::assign_units), and
/// [`insert_marker`](Self::insert_marker) before each of the engine's draws and at the end.
pub struct DrawThread;

impl DrawThread {
    const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

    /// Hooks this `IDirect3D9`, so that the game's device gets our methods and no vsync.
    ///
    /// # Safety
    /// It must be null, or live and of a library that stays loaded.
    pub unsafe fn hook_device_creation(direct3d: *mut c_void) {
        unsafe { device_hooks::hook_device_creation(direct3d) };
    }

    /// Tells the loops where the mirror puts its frame plans. Without this call no loop starts, and only
    /// the first call counts.
    pub fn set_plan_source(plans: PlanQueue) {
        let _ = PLAN_QUEUE.set(plans);
    }

    /// Waits up to two seconds for the game's thread to end the draw loop after a shutdown. If the game
    /// ends no more frames, the draw thread sleeps until the process ends.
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

    /// Ends the loop and lets none start for an hour, or lets one start with the next `Present`.
    #[cfg(feature = "testing")]
    pub fn set_enabled(_: Game<'_>, is_enabled: bool) {
        const PAUSE: Duration = Duration::from_secs(3600);
        loop_control::LoopControl::delay_start(if is_enabled { Duration::ZERO } else { PAUSE });
        if !is_enabled && DrawLoop::is_running() {
            DrawLoop::stop("set_enabled", StopReason::Requested);
        }
    }

    /// Returns the ID of the draw loop, or the reason why the game has to draw the whole world of this
    /// frame.
    pub fn ready_loop_id(game: Game<'_>) -> Result<u32, WorldFallback> {
        DrawLoop::try_with(game, DrawLoop::ready_loop_id).unwrap_or(Err(WorldFallback::NoDrawLoop))
    }

    /// Lets the world's view begin with the game's next call.
    pub fn begin_view(game: Game<'_>) {
        DrawLoop::try_with(game, |draw_loop| draw_loop.encoder.commands.begin_view());
    }

    /// Lets the draw thread draw these units of the world's view in this frame, instead of the game.
    /// Fails if there is no loop to do it. `camera_id` is the address of the game's camera.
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

    /// Puts a marker before the game's next call. Does nothing if the frame is not split.
    pub fn insert_marker(game: Game<'_>, marker: Marker) {
        DrawLoop::try_with(game, |draw_loop| {
            draw_loop.encoder.commands.insert_marker(marker);
        });
    }

    pub fn take_ownership_changes(game: Game<'_>) -> Vec<OwnershipChanges> {
        DrawLoop::try_with(game, |draw_loop| draw_loop.worker.take_ownership_changes())
            .unwrap_or_default()
    }

    /// Returns how many comparisons of a unit with the engine's draws have failed so far.
    pub fn failed_comparisons(_: Game<'_>) -> u64 {
        FAILED_COMPARISONS.load(Relaxed)
    }

    /// Stops the loop after a shutdown, as soon as the game has unlocked its buffers.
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
