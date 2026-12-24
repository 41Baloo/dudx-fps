use super::{edits::SCENE_EDITS_FEATURE, error::FrameError};
use crate::world_split::WorldFallback;
use p101_hooks::{Game, GameMemory};
use std::{
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
    thread,
};

/// How many edits run on other threads, or [`EditLock::READING`] while the game's thread reads the scene.
static ACTIVE_EDITS: AtomicUsize = AtomicUsize::new(0);

/// Keeps our reading of the scene and the edits of other threads apart. While a value lives, other
/// threads wait before they edit.
pub(crate) struct EditLock(());

impl EditLock {
    const READING: usize = usize::MAX;

    /// Runs `read` in one [`GameMemory::batch`] while no other thread can edit the scene. Fails during such
    /// an edit, and once the hooks are closed, because they no longer count the edits then.
    #[track_caller]
    pub fn read<T>(
        game: Game<'_>,
        read: impl FnMut(GameMemory<'_>) -> Result<T, FrameError>,
    ) -> Result<T, FrameError> {
        ACTIVE_EDITS
            .compare_exchange(0, Self::READING, SeqCst, SeqCst)
            .map_err(|_| WorldFallback::EditRunning)?;
        let _lock = Self(());
        if SCENE_EDITS_FEATURE.is_closed() {
            return Err(WorldFallback::ShuttingDown.into());
        }
        game.batch(read)
    }

    /// Waits until nothing is read and begins an edit, which [`Self::end_edit`] ends. Only for a thread that
    /// the game's thread does not wait for.
    pub fn begin_edit() {
        let add_edit = |edits| (edits != Self::READING).then(|| edits + 1);
        while ACTIVE_EDITS.try_update(SeqCst, SeqCst, add_edit).is_err() {
            thread::yield_now();
        }
    }

    pub fn end_edit() {
        ACTIVE_EDITS.fetch_sub(1, SeqCst);
    }
}

impl Drop for EditLock {
    fn drop(&mut self) {
        ACTIVE_EDITS.store(0, SeqCst);
    }
}
