//! A line in the log for each minute, which tells a fault from a healthy run.

use p101_draw::{DrawThread, PresentCounts};
use p101_hooks::Game;
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

thread_local! {
    static MINUTE: RefCell<Option<FrameLog>> = const { RefCell::new(None) };
}

/// The current minute.
pub struct FrameLog {
    start: Instant,
    /// The frames presented and the comparisons failed before it.
    presented_before: u64,
    failed_before: u64,
    /// Frames of the game, also those that are never presented.
    frames: usize,
    our_units: usize,
    game_units: usize,
}

impl FrameLog {
    const LENGTH: Duration = Duration::from_secs(60);

    fn start(game: Game<'_>, now: Instant) -> Self {
        Self {
            start: now,
            presented_before: PresentCounts::now(game).game_frames(),
            failed_before: DrawThread::failed_comparisons(game),
            frames: 0,
            our_units: 0,
            game_units: 0,
        }
    }

    pub fn count_split(_: Game<'_>, our_units: usize, game_units: usize) {
        MINUTE.with_borrow_mut(|minute| {
            if let Some(minute) = minute {
                minute.our_units += our_units;
                minute.game_units += game_units;
            }
        });
    }

    pub fn on_frame_end(game: Game<'_>, now: Instant) {
        MINUTE.with_borrow_mut(|minute| {
            let Some(minute) = minute else {
                *minute = Some(Self::start(game, now));
                return;
            };
            minute.frames += 1;
            if now - minute.start >= Self::LENGTH {
                let next = Self::start(game, now);
                minute.log(&next);
                *minute = next;
            }
        });
    }

    fn log(&self, next: &Self) {
        let presented = next.presented_before - self.presented_before;
        let fps = presented as f64 / (next.start - self.start).as_secs_f64();
        let [ours, of_game] =
            [self.our_units, self.game_units].map(|count| count as f64 / self.frames as f64);
        let failed = next.failed_before - self.failed_before;
        tracing::info!(
            "last minute: {fps:.0} fps, on average {ours:.0} units for us and {of_game:.0} left to the game, {failed} comparisons failed"
        );
    }
}
