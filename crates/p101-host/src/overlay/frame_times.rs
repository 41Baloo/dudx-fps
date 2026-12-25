use p101_draw::PresentCounts;
use p101_hooks::Game;
use std::{
    mem,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

static TRACKER: Mutex<FrameTracker> = Mutex::new(FrameTracker::EMPTY);

#[derive(Default)]
pub struct FrameTimes {
    pub count: u32,
    pub presents: u32,
    pub total: Duration,
    pub longest: Duration,
}

#[derive(Clone, Copy)]
struct FrameEnd {
    time: Instant,
    presented_game_frames: u64,
    presented_extra_frames: u64,
}

pub struct FrameTracker {
    frame_times: FrameTimes,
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

    pub fn take_frame_times() -> FrameTimes {
        mem::take(&mut Self::lock().frame_times)
    }

    pub fn restart() {
        *Self::lock() = Self::EMPTY;
    }

    fn lock() -> MutexGuard<'static, Self> {
        TRACKER.lock().unwrap_or_else(PoisonError::into_inner)
    }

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
