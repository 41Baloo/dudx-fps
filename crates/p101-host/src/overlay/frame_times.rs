use p101_draw::PresentCounts;
use p101_hooks::Game;
use std::{
    mem,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

static TRACKER: Mutex<FrameTracker> = Mutex::new(FrameTracker::EMPTY);

/// Some presented frames of the game: how many, and how long they took.
#[derive(Debug, Default, PartialEq)]
pub struct FrameTimes {
    pub count: u32,
    /// How often anything was presented in that time, extra frames included.
    pub presents: u32,
    pub total: Duration,
    pub longest: Duration,
}

#[cfg(test)]
impl FrameTimes {
    /// Returns a frame of this length and an extra one after it.
    pub fn with_extra_frame(frame_time: Duration) -> Self {
        Self {
            count: 1,
            presents: 2,
            total: frame_time,
            longest: frame_time,
        }
    }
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

#[test]
fn counts_presented_frames_since_restart() {
    const FRAME: Duration = Duration::from_millis(100);
    let start = Instant::now();
    let end_frame = |frame, [game_frames, extra_frames]: [u64; 2]| {
        PresentCounts::count(game_frames, extra_frames);
        let count = |game: Game<'_>| FrameTracker::on_frame_end(game, start + FRAME * frame);
        unsafe { Game::run_as_game_thread(count) };
    };
    for (frame, presents) in (0..).zip([[5, 10], [0, 2], [1, 0], [0, 0]]) {
        end_frame(frame, presents);
    }
    let lock_of_overlay = FrameTracker::lock();
    end_frame(4, [1, 2]);
    drop(lock_of_overlay);
    end_frame(5, [1, 2]);
    let expected = FrameTimes {
        count: 3,
        presents: 9,
        total: FRAME * 5,
        longest: FRAME * 2,
    };
    assert_eq!(FrameTracker::take_frame_times(), expected);
    end_frame(6, [1, 2]);
    FrameTracker::restart();
    end_frame(1000, [1, 2]);
    assert_eq!(FrameTracker::take_frame_times(), FrameTimes::default());
}
