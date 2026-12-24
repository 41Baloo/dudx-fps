use crate::{Decision, Game, Shutdown};
use std::{
    any::Any,
    mem::forget,
    panic::{AssertUnwindSafe, catch_unwind},
};

/// A named part of performance_101, such as a cut or a thread. A panic in it requests shutdown.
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

    /// Returns whether a shutdown has closed this feature, which [`Self::open_while`] can delay. A hook
    /// of [`hook_site!`](crate::hook_site) then runs only its `closed` step and the game's function.
    pub fn is_closed(&self) -> bool {
        Shutdown::is_requested() && !Self::catch_panic(self.is_busy).unwrap_or(false)
    }

    /// Runs the work and returns its result, or requests shutdown and returns `None` if it panics. A
    /// C++ exception of the game that reaches it ends the process.
    #[inline]
    pub fn run_guarded<R>(&self, work: impl FnOnce() -> R) -> Option<R> {
        let request_shutdown =
            |panic: &String| Shutdown::request(format_args!("{} panicked: {panic}", self.name));
        Self::catch_panic(work).inspect_err(request_shutdown).ok()
    }

    /// Runs the work as [`Self::run_guarded`] does, but only on the game's thread and while the feature
    /// is not closed. Returns `None` if it did not run or panicked.
    pub fn try_with_game<R>(&self, work: impl FnOnce(Game<'_>) -> R) -> Option<R> {
        if self.is_closed() {
            return None;
        }
        self.run_guarded(|| Game::try_with(work)).flatten()
    }

    /// Runs one hooked call with the steps of [`hook_site!`](crate::hook_site). `before` returns
    /// `None` on a thread that the hook is not for. `forward` calls the game's function, and gets
    /// `None` if there is no value for `through`.
    ///
    /// The steps are `Copy`, so they own nothing that an exception of the game could leave
    /// undropped.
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

    /// Returns the text of a panic. What is no text is leaked, because its destructor may panic too.
    fn panic_message(panic: Box<dyn Any + Send>) -> String {
        let text = panic.downcast_ref::<String>().cloned();
        let text = text.or_else(|| panic.downcast_ref::<&str>().map(ToString::to_string));
        text.unwrap_or_else(|| {
            forget(panic);
            "no message".into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hook::test_vtable::add_one, testing::TestProcess};
    use std::panic::panic_any;

    struct PanicOnDrop;

    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("a second panic");
        }
    }

    fn panic_before(value: u32) -> Decision<u32, u32> {
        if value == 1 {
            panic_any(PanicOnDrop);
        }
        Decision::Forward(value)
    }

    fn panic_after(value: u32, _: u32) {
        panic!("after call {value}")
    }

    /// The feature stays open after the first panic, until its busy check panics too.
    #[test]
    fn panics_leave_the_call_to_the_game() {
        static FEATURE: Feature =
            Feature::new("test").open_while(|| Shutdown::reasons().len() < 2 || panic!("busy"));
        crate::hook_site!(Hook(value: u32) -> u32, any before panic_before, after panic_after);
        TestProcess::run(|| {
            Hook::site().bind_fake(add_one, &FEATURE);
            let results = [1, 2, 3].map(|value| unsafe { Hook::entry(value) });
            assert_eq!(results, [2, 3, 4]);
            let panics = ["no message", "after call 2"];
            assert_eq!(
                *Shutdown::reasons(),
                panics.map(|it| format!("test panicked: {it}"))
            );
        });
    }
}
