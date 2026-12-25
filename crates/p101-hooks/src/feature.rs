use crate::{Decision, Game, Shutdown};
use std::{
    any::Any,
    mem::forget,
    panic::{AssertUnwindSafe, catch_unwind},
};

/// A part such as a cut or a thread. A panic in it requests shutdown.
pub struct Feature {
    pub name: &'static str,
    is_busy: fn() -> bool,
}

impl Feature {
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            is_busy: || false,
        }
    }

    /// Lets the hooks go on after a shutdown for as long as `is_busy` says so.
    pub const fn open_while(self, is_busy: fn() -> bool) -> Self {
        Self { is_busy, ..self }
    }

    pub fn is_closed(&self) -> bool {
        Shutdown::is_requested() && !Self::catch_panic(self.is_busy).unwrap_or(false)
    }

    /// A C++ exception of the game that reaches it ends the process.
    #[inline]
    pub fn run_guarded<R>(&self, work: impl FnOnce() -> R) -> Option<R> {
        let request_shutdown =
            |panic: &String| Shutdown::request(format_args!("{} panicked: {panic}", self.name));
        Self::catch_panic(work).inspect_err(request_shutdown).ok()
    }

    pub fn try_with_game<R>(&self, work: impl FnOnce(Game<'_>) -> R) -> Option<R> {
        if self.is_closed() {
            return None;
        }
        self.run_guarded(|| Game::try_with(work)).flatten()
    }

    /// `before` returns `None` on a thread that the hook is not for.
    #[doc(hidden)]
    pub fn run_hooked<S: Copy, R: Copy>(
        &self,
        before: impl FnOnce() -> Option<Decision<S, R>> + Copy,
        forward: impl FnOnce(Option<S>) -> R + Copy,
        after: impl FnOnce(S, R) + Copy,
        closed: impl FnOnce() + Copy,
    ) -> R {
        if self.is_closed() {
            let _ = Self::catch_panic(closed);
            return forward(None);
        }
        match self.run_guarded(before).flatten() {
            None => forward(None),
            Some(Decision::Replace(result)) => result,
            Some(Decision::Forward(saved)) => {
                let result = forward(Some(saved));
                self.run_guarded(|| after(saved, result));
                result
            }
        }
    }

    #[inline]
    fn catch_panic<R>(work: impl FnOnce() -> R) -> Result<R, String> {
        catch_unwind(AssertUnwindSafe(work)).map_err(Self::panic_message)
    }

    fn panic_message(panic: Box<dyn Any + Send>) -> String {
        let text = panic.downcast_ref::<String>().cloned();
        let text = text.or_else(|| panic.downcast_ref::<&str>().map(ToString::to_string));
        text.unwrap_or_else(|| {
            forget(panic);
            "no message".into()
        })
    }
}
