//! The `d3d9.dll` that the game loads. It hands Direct3D on to the system's library and raises the game's frame rate.
//! The *client* is the game's program, and a *figure* is everything that the game animates.
//!
//! `DllMain` in `exports` runs `Startup::run`, which installs the hooks and starts the parts of the other crates.
//! `frame_hooks` and `split_hooks` run in each frame of the game. `p101-hooks` explains what all hooks use.

mod exports;
mod frame_hooks;
mod frame_log;
mod game_clock;
mod mouse_look;
mod overlay;
mod preview_speed;
mod refresh_rate_limit;
mod settings;
mod smooth_camera;
mod split_hooks;
mod startup;
#[cfg(test)]
mod tests;
mod text_speed;

use p101_hooks::PrivateHeap;

#[global_allocator]
static ALLOCATOR: PrivateHeap = PrivateHeap;
