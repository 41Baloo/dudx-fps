use p101_hooks::Game;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

pub(crate) static BY_GAME: AtomicU64 = AtomicU64::new(0);
pub(crate) static BY_DRAW_THREAD: AtomicU64 = AtomicU64::new(0);
pub(crate) static EXTRA: AtomicU64 = AtomicU64::new(0);

pub struct PresentCounts {
    pub by_game: u64,
    pub by_draw_thread: u64,
    pub extra: u64,
}

impl PresentCounts {
    pub fn now(_: Game<'_>) -> Self {
        Self {
            by_game: BY_GAME.load(SeqCst),
            by_draw_thread: BY_DRAW_THREAD.load(SeqCst),
            extra: EXTRA.load(SeqCst),
        }
    }

    pub fn game_frames(&self) -> u64 {
        self.by_game + self.by_draw_thread
    }
}
