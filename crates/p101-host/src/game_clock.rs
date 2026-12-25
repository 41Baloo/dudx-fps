//! The correction of the game's clock: each frame gets its measured length instead of whole milliseconds.

use p101_hooks::{Game, MemoryError};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

pub struct GameClock;

impl GameClock {
    /// Replaces the length of the last frame in the game's clock by the measured one, and corrects the total time by
    /// the difference, in both places where the game reads it. Changes nothing if that difference is too large. Fails
    /// if the clock cannot be read or written. Call it once a frame, before the game updates its objects.
    pub fn correct(game: Game<'_>) -> Result<(), MemoryError> {
        thread_local! {
            static LAST_UPDATE: Cell<Option<Instant>> = const { Cell::new(None) };
        }
        let now = Instant::now();
        let Some(last) = LAST_UPDATE.replace(Some(now)) else {
            return Ok(());
        };
        let measured = now - last;
        let layout = &game.engine().client;
        let client = game.client()?;
        let game_length = game.read_field(&layout.frame_length, client)?;
        let total = game.read_field(&layout.total_time, client)?;
        let Some((length, total)) = Self::correct_times(game_length, total, measured) else {
            return Ok(());
        };
        unsafe {
            game.write_field(&layout.frame_length, client, length)?;
            game.write_field(&layout.total_time, client, total)?;
            game.write(layout.global_time.address(), &[total as f32])
        }
    }

    /// Returns the measured length of the last frame and the total time corrected by it, in seconds, or `None` if
    /// the game's own length differs too much, as after a loading screen. `total` already holds the game's length.
    fn correct_times(game_length: f32, total: f64, measured: Duration) -> Option<(f32, f64)> {
        const MAX_DIFFERENCE: f64 = 0.005;
        let difference = measured.as_secs_f64() - f64::from(game_length);
        (difference.abs() < MAX_DIFFERENCE).then_some((measured.as_secs_f32(), total + difference))
    }
}
