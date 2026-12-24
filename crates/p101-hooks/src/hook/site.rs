use super::{Patch, PointerSlot};
use crate::{Address, Feature};
use std::sync::OnceLock;

/// Declares a type whose `site()` returns its [`HookSite`], from the signature of the game's function,
/// the threads that the hook is for, and its steps. Only `before` is required. It may also be a
/// closure.
///
/// ```ignore
/// hook_site!(
///     Name(text: *mut Text) -> u8,
///     game before decide, through call, after check, closed finish,
/// );
/// type Original = unsafe extern "system-unwind" fn(*mut Text) -> u8;
/// fn decide(game: Game<'_>, text: *mut Text) -> Decision<S, u8>;
/// unsafe fn call(saved: S, original: Original, text: *mut Text) -> u8;
/// fn check(game: Game<'_>, saved: S, result: u8);
/// fn finish();
/// ```
///
/// - `game` hooks run on the game's thread. `walker` hooks run there and on the figure walkers, and
///   get a [`Walker`](crate::Walker) instead. `any` hooks run on every thread and get neither. A call
///   from another thread goes straight to the game's function. So does every call to a `game` or
///   `walker` hook before the first [`Game::run_as_game_thread`](crate::Game::run_as_game_thread), at
///   the end of the first frame with our hooks.
/// - `S`, the value of `Forward`, must be `Copy`.
/// - `through` runs in place of the game's function: it gets the value of `Forward` and that function,
///   and decides whether and how often to call it. It must never panic, and is the only step that an
///   exception of the game may leave.
/// - `after` gets the result of a call that `before` has forwarded, even if the feature was closed
///   meanwhile. An exception of the game skips it.
/// - `closed` runs instead of the others in each call that begins when the feature is closed, on every
///   thread. Then the game's function is called.
///
/// A hook stays for the life of the process, and shutdown does not wait for its steps, so they may use
/// only data that lives as long.
#[macro_export]
macro_rules! hook_site {
    (
        $vis:vis $name:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $result:ty)?,
        $thread:ident before $before:expr
        $(, through $through:path)?
        $(, after $after:path)?
        $(, closed $closed:path)?
        $(,)?
    ) => {
        $vis struct $name;

        impl $name {
            $vis fn site() -> &'static $crate::HookSite<unsafe extern "system-unwind" fn($($ty),*) $(-> $result)?> {
                static SITE: $crate::HookSite<unsafe extern "system-unwind" fn($($ty),*) $(-> $result)?> =
                    unsafe { $crate::HookSite::new($name::entry) };
                &SITE
            }

            /// # Safety
            /// As for the game's function in whose place it runs.
            $vis unsafe extern "system-unwind" fn entry($($arg: $ty),*) $(-> $result)? {
                let (original, feature) = Self::site().binding();
                feature.run_hooked(
                    || $crate::hook_site!(@step $thread $before, $($arg),*),
                    |saved| $crate::hook_site!(@forward [$($through)?] original, saved, $($arg),*),
                    |saved, result| {
                        let _ = (saved, result);
                        $($crate::hook_site!(@step $thread $after, saved, result);)?
                    },
                    || { $($closed();)? },
                )
            }
        }
    };
    (@forward [] $original:ident, $saved:ident, $($arg:ident),*) => {{
        let _ = $saved;
        unsafe { $original($($arg),*) }
    }};
    (@forward [$through:path] $original:ident, $saved:ident, $($arg:ident),*) => {
        match $saved {
            Some(saved) => unsafe { $through(saved, $original, $($arg),*) },
            None => unsafe { $original($($arg),*) },
        }
    };
    (@step any $step:expr, $($arg:ident),*) => { Some($step($($arg),*)) };
    (@step game $step:expr, $($arg:ident),*) => {
        $crate::Game::try_with(|game| $step(game, $($arg),*))
    };
    (@step walker $step:expr, $($arg:ident),*) => {
        $crate::Walker::try_with(|walker| $step(walker, $($arg),*))
    };
}

/// A function of ours that stands in for one of the game, and what it is bound to: that function and
/// a feature.
pub struct HookSite<F> {
    pub replacement: F,
    binding: OnceLock<Binding<F>>,
}

struct Binding<F> {
    original: Original<F>,
    feature: &'static Feature,
}

pub(super) enum Original<F> {
    Function(F),
    /// For a hook in a vtable copy: the method in the class's own vtable, read at each call.
    InVtable(PointerSlot<F>),
}

impl<F: Copy> HookSite<F> {
    /// # Safety
    /// `replacement` must be a `system-unwind` function pointer that does nothing but run the steps
    /// of this site.
    pub const unsafe fn new(replacement: F) -> Self {
        Self {
            replacement,
            binding: OnceLock::new(),
        }
    }

    /// Binds the site to a function of the game, and returns the patches that hook it in these slots.
    pub(super) fn bind(
        &'static self,
        slots: Vec<PointerSlot<F>>,
        original: F,
        feature: &'static Feature,
    ) -> Vec<Patch> {
        self.set_binding(Original::Function(original), feature);
        let patch = |slot| unsafe { Patch::new(slot, original, self.replacement) };
        slots.into_iter().map(patch).collect()
    }

    /// Binds the site to a function of a test.
    ///
    /// # Panics
    /// If the site is already bound.
    #[cfg(feature = "testing")]
    pub fn bind_fake(&'static self, original: F, feature: &'static Feature) {
        self.set_binding(Original::Function(original), feature);
    }

    /// # Panics
    /// If the site is already bound.
    pub(super) fn set_binding(&self, original: Original<F>, feature: &'static Feature) {
        let set = self.binding.set(Binding { original, feature });
        assert!(set.is_ok(), "each hook of {} is bound once", feature.name);
    }

    /// Returns the address of our function, which the hooked slots hold.
    pub fn address(&self) -> Address {
        Address::from_function(self.replacement)
    }

    /// Returns the game's function and the feature that the hook belongs to. Aborts the process if
    /// the site is not bound.
    #[doc(hidden)]
    pub fn binding(&self) -> (F, &'static Feature) {
        let binding = self.binding.get().unwrap_or_else(|| std::process::abort());
        let original = match binding.original {
            Original::Function(function) => function,
            Original::InVtable(slot) => slot.load(),
        };
        (original, binding.feature)
    }
}
