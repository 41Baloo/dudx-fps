use crate::{GameMemory, MemoryError, Scope};
use p101_engine::abi::{Body, Client, ClientObject, Node};
use std::{cell::Cell, ops::Deref};

thread_local! {
    static IS_GAME_THREAD: Cell<bool> = const { Cell::new(false) };
    static IS_WALKER: Cell<bool> = const { Cell::new(false) };
}

/// Proof that the caller is on the game's thread.
#[derive(Clone, Copy)]
pub struct Game<'a>(Walker<'a>);

impl Game<'_> {
    /// # Safety
    /// Only the one thread that runs the game may call this.
    pub unsafe fn run_as_game_thread<R>(work: impl FnOnce(Game<'_>) -> R) -> R {
        IS_GAME_THREAD.set(true);
        work(Game(unsafe { Walker::new() }))
    }

    /// Returns `None` on other threads, and on the game's until the end of our first frame.
    pub fn try_with<R>(work: impl FnOnce(Game<'_>) -> R) -> Option<R> {
        let work = || work(Game(unsafe { Walker::new() }));
        IS_GAME_THREAD.get().then(work)
    }

    pub fn is_local_player(self, object: *mut ClientObject) -> Result<bool, MemoryError> {
        let engine = self.engine();
        let id = self.read_field(&engine.object.id, object)?;
        Ok(id == self.read_field(&engine.client.player_id, self.client()?)?)
    }
}

impl<'a> Deref for Game<'a> {
    type Target = Walker<'a>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Proof that the caller is on the game's thread, or on a figure walker that it waits for.
#[derive(Clone, Copy)]
pub struct Walker<'a>(GameMemory<'a>);

impl Walker<'_> {
    /// # Safety
    /// The game's thread must wait until this returns, and no other thread may walk the same part.
    pub unsafe fn run_as_walker<R>(walk: impl FnOnce() -> R) -> R {
        let _walking = Scope::enter(&IS_WALKER, true);
        walk()
    }

    pub fn try_with<R>(work: impl FnOnce(Walker<'_>) -> R) -> Option<R> {
        (IS_GAME_THREAD.get() || IS_WALKER.get()).then(|| work(unsafe { Self::new() }))
    }

    unsafe fn new() -> Self {
        Self(unsafe { GameMemory::assume_unchanged() })
    }
}

impl<'a> Deref for Walker<'a> {
    type Target = GameMemory<'a>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl GameMemory<'_> {
    /// Null before the game has made it.
    #[track_caller]
    pub fn client(self) -> Result<*mut Client, MemoryError> {
        self.read_global(&self.engine().client.instance)
    }

    /// Returns the placeholder while the body has no model, and null if both are missing.
    #[track_caller]
    pub fn root_node(self, body: *mut Body) -> Result<*mut Node, MemoryError> {
        let layout = &self.engine().body;
        let model = self.read_field(&layout.model, body)?;
        if model.is_null() {
            return self.read_field(&layout.placeholder, body);
        }
        Ok(model)
    }
}
