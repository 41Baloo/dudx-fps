//! Devices without the game and pictures of what they draw, for tests.

mod offscreen_device;
mod screenshot;
mod test_device;

pub use crate::{buffer::Buffer, draw_thread::before_present};
pub use offscreen_device::OffscreenDevice;
pub use screenshot::Screenshot;
pub use test_device::TestDevice;

use crate::{
    PresentCounts,
    present_counts::{BY_DRAW_THREAD, EXTRA},
};
use std::sync::atomic::Ordering::SeqCst;

impl PresentCounts {
    /// Counts presented frames of the game and extra ones, as the draw thread does.
    pub fn count(game_frames: u64, extra_frames: u64) {
        BY_DRAW_THREAD.fetch_add(game_frames, SeqCst);
        EXTRA.fetch_add(extra_frames, SeqCst);
    }
}
