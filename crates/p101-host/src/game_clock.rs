//! Uses the measured frame time when it differs from the game's by less than 5 ms.

use p101_hooks::{Game, MemoryError};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

pub struct GameClock;

impl GameClock {
    /// Call it once a frame, before the game updates its objects.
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
        let game_length = game.read_field(&layout.frame_seconds, client)?;
        let total = game.read_field(&layout.total_seconds, client)?;
        let Some((length, total)) = Self::correct_times(game_length, total, measured) else {
            return Ok(());
        };
        unsafe {
            game.write_field(&layout.frame_seconds, client, length)?;
            game.write_field(&layout.total_seconds, client, total)?;
            game.write(layout.engine_total_seconds.address(), &[total as f32])
        }
    }

    /// `total` already includes `game_length`.
    fn correct_times(game_length: f32, total: f64, measured: Duration) -> Option<(f32, f64)> {
        const MAX_DIFFERENCE: f64 = 0.005;
        let difference = measured.as_secs_f64() - f64::from(game_length);
        (difference.abs() < MAX_DIFFERENCE).then_some((measured.as_secs_f32(), total + difference))
    }
}
