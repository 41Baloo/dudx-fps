//! The game's `d3d9.dll` forwards Direct3D calls to the system library and runs the add-on.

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
