//! The draw thread: it plays the game's Direct3D calls of a frame, draws our part of the world from the
//! mirror's frame plan in between, and presents the frame.
//!
//! [`DrawThread`] is what the host calls; its module says how the game's thread and the draw thread work
//! together. [`world_split`](p101_scene::world_split) says who draws what.

mod buffer;
mod commands;
mod device;
mod draw_thread;
mod interleaver;
mod plan_renderer;
mod player;
mod present_counts;
mod refreshes;
mod saved_state;
#[cfg(feature = "testing")]
pub mod testing;

pub use draw_thread::{DrawThread, Marker, has_game_window_class};
pub use present_counts::PresentCounts;
pub use refreshes::refresh_rate;

use device::{DeviceError, SharedDevice};
