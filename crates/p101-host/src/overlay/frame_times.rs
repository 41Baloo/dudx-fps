use p101_draw::PresentCounts;
use p101_hooks::Game;
use std::{
    mem,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

static TRACKER: Mutex<FrameTracker> = Mutex::new(FrameTracker::EMPTY);

/// Some presented frames of the game: how many, and how long they took.
#[derive(Default)]
pub struct FrameTimes {
    pub count: u32,
    /// How often anything was presented in that time, extra frames included.
    pub presents: u32,
    pub total: Duration,
    pub longest: Duration,
}

/// The end of a frame: when it was, and how much was presented since the game started.
#[derive(Clone, Copy)]
struct FrameEnd {
    time: Instant,
    presented_game_frames: u64,
    presented_extra_frames: u64,
}

/// Measures the frames on the game's thread and keeps them for the overlay.
pub struct FrameTracker {
    /// The frames that the overlay has not taken yet.
    frame_times: FrameTimes,
    /// The frame end from which the next presented frame is timed.
    last_end: Option<FrameEnd>,
}

impl FrameTracker {
    const EMPTY: Self = Self {
        frame_times: FrameTimes {
            count: 0,
            presents: 0,
            total: Duration::ZERO,
            longest: Duration::ZERO,
        },
        last_end: None,
    };

    /// Adds the frames presented since the last call. If the overlay's thread holds the lock, the next call does it.
    pub fn on_frame_end(game: Game<'_>, now: Instant) {
        if let Ok(mut tracker) = TRACKER.try_lock() {
            let presents = PresentCounts::now(game);
            tracker.add(FrameEnd {
                time: now,
                presented_game_frames: presents.game_frames(),
                presented_extra_frames: presents.extra,
            });
        }
    }

    /// Returns the frames since the last call or restart.
    pub fn take_frame_times() -> FrameTimes {
        mem::take(&mut Self::lock().frame_times)
    }

    /// Forgets everything, so that the time until the next frame belongs to no frame.
    pub fn restart() {
        *Self::lock() = Self::EMPTY;
    }

    fn lock() -> MutexGuard<'static, Self> {
        TRACKER.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Spreads the time since the last presented frame evenly over the new ones.
    fn add(&mut self, end: FrameEnd) {
        let last = *self.last_end.get_or_insert(end);
        let new_frames = (end.presented_game_frames - last.presented_game_frames) as u32;
        if new_frames > 0 {
            let extra_frames = (end.presented_extra_frames - last.presented_extra_frames) as u32;
            let elapsed = end.time - last.time;
            let frame_times = &mut self.frame_times;
            frame_times.count += new_frames;
            frame_times.presents += new_frames + extra_frames;
            frame_times.total += elapsed;
            frame_times.longest = frame_times.longest.max(elapsed / new_frames);
            self.last_end = Some(end);
        }
    }
}
