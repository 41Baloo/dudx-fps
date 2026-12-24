//! Helpers of the tests.

mod test_pages;
mod test_process;

pub use test_pages::TestPages;
pub use test_process::TestProcess;

/// For a test: runs the work as the game's thread, which this one is from now on.
pub fn on_game_thread<R>(work: impl FnOnce(crate::Game<'_>) -> R) -> R {
    unsafe { crate::Game::run_as_game_thread(work) }
}
