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
mod sprite;
#[cfg(test)]
mod testing;
mod window;

pub use draw_thread::{DrawMarker, DrawThread};
pub use present_counts::PresentCounts;
pub use sprite::SpriteSlot;
pub use window::HwndExt;

use device::{DeviceError, SharedDevice};
use std::sync::atomic::AtomicBool;

pub static IS_LIMITED_TO_REFRESH_RATE: AtomicBool = AtomicBool::new(false);
pub static SHOWS_NOTICE_IN_GAME: AtomicBool = AtomicBool::new(false);
