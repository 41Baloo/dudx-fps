use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

static FRAME: AtomicU64 = AtomicU64::new(0);

/// The number of the game's frame, which the figure walkers read too.
pub(crate) struct FrameCounter;

impl FrameCounter {
    pub fn advance() {
        FRAME.fetch_add(1, Relaxed);
    }

    pub fn current() -> u64 {
        FRAME.load(Relaxed)
    }

    /// Returns whether it is this object's turn. Each object has one frame in four.
    pub fn is_due<T>(object: *mut T) -> bool {
        const PERIOD: u8 = 4;
        Self::current() % u64::from(PERIOD) == u64::from(Self::phase(object, PERIOD))
    }

    /// Returns a fixed number below `period` for an object, to spread the work of many over the
    /// frames.
    pub fn phase<T>(object: *mut T, period: u8) -> u8 {
        const GOLDEN_RATIO: u64 = 0x9e37_79b9_7f4a_7c15;
        let mixed = (object.addr() as u64).wrapping_mul(GOLDEN_RATIO) >> 32;
        (mixed % u64::from(period)) as u8
    }
}
