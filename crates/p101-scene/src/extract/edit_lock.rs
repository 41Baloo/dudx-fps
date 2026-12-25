use super::{edits::SCENE_EDITS_FEATURE, error::FrameError};
use crate::world_split::WorldFallback;
use p101_hooks::{Game, GameMemory};
use std::{
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
    thread,
};

static ACTIVE_EDITS: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct EditLock(());

impl EditLock {
    const READING: usize = usize::MAX;

    /// Fails during an edit on another thread, and once the hooks are closed.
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

    /// Only for a thread that the game's thread does not wait for.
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
