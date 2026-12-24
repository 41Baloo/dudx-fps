//! The `d3d9.dll` that the game loads. It hands Direct3D on to the system's library, and joins the other crates
//! into performance_101, which raises the game's frame rate. The *client* is the game's program, and a *figure* is
//! everything that the game animates, such as a player, a pet or a monster.
//!
//! `DllMain`, in `exports`, starts `Startup::run` on our main thread, but only in the game. In another program we just
//! hand Direct3D on. The start finds the engine in the game's memory, installs the hooks of this crate and starts the
//! other parts, each of which installs the hooks it needs:
//!
//! - `p101_cuts::Cuts` skip work of the game that nobody would miss.
//! - `SceneExtraction` in `p101-scene` sends the scene to `LiveMirror` in `p101-mirror`, which plans on other
//!   cores what we draw of it.
//! - `p101_draw::DrawThread` plays the game's Direct3D calls and draws our part of the world in between. It starts
//!   by itself in the game's `Present`, once there is a plan.
//! - `Overlay` shows the frame rates and the watermark, each in a window of its own.
//!
//! `exports` also makes Direct3D for the game and shows it to `p101_draw::DrawThread`, which finds the device
//! when the game makes it, turns vsync off and counts the presented frames. The game does not wait for our start,
//! so its device may be there before our other parts are.
//!
//! In each frame, the hooks of this crate bring the game's thread to us:
//!
//! 1. `frame_hooks` corrects the game's clock before the game updates its objects.
//! 2. `split_hooks` has the scene read before the game draws the world, and splits the drawing between
//!    the engine and our draw thread.
//! 3. `frame_hooks` ends the frame for our parts, and skips the game's frame limiter while its window is in
//!    front. `frame_log` writes a line about each minute into the log.
//!
//! Between steps 2 and 3 the game presents the frame. There `p101-draw` hands the recorded calls to the draw thread,
//! which plays them in `DrawWorker::draw_frames`.
//!
//! Steps 1 and 2 do nothing until the game has called its frame limiter once, because that call tells us which
//! thread is the game's.
//!
//! A part that cannot start stays off, and the engine draws the whole world of a frame that we cannot split. The log
//! says why. If the start itself fails, or our code panics anywhere but in the mirror, `Shutdown::request` ends all
//! this for good, and the game plays on: the hooks finish what is open and then only call the game's functions, and our
//! main thread, the `Session` in `p101-hooks`, ends the others.
//!
//! `p101-hooks` explains what all hooks use: `HookSet`, `Feature`, `Live` and `Game` in its first lines, and the steps
//! of a hook, such as `before` and `through`, at the macro `hook_site!`.

mod exports;
mod frame_hooks;
mod frame_log;
mod game_clock;
mod overlay;
mod split_hooks;
mod startup;
#[cfg(test)]
mod tests;

use p101_hooks::PrivateHeap;

#[global_allocator]
static ALLOCATOR: PrivateHeap = PrivateHeap;
