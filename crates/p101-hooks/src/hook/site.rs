use super::{Patch, PointerSlot};
use crate::{Address, Feature};
use std::sync::OnceLock;

/// `hook_site!(Name(text: *mut Text) -> u8, game before a, through b, after c, closed d)` makes a
/// type whose `site()` returns its [`HookSite`]. Only `before` is required. `S` must be `Copy`.
/// - `game` passes a `Game` to `before` and `after` on the game's thread. `walker` passes a
///   `Walker` there and on figure walkers. `any` runs on every thread and passes neither.
/// - `before`: `fn(Game, *mut Text) -> Decision<S, u8>`, may be a closure.
/// - `through`: `unsafe fn(S, original, *mut Text) -> u8`, runs in place of the game's function.
///   It must never panic, and is the only step that an exception of the game may leave.
/// - `after`: `fn(Game, S, u8)`. An exception of the game skips it, a feature closed meanwhile not.
/// - `closed`: `fn()`, the only step, on every thread, of a call that begins in a closed feature.
/// - Open hooks forward calls outside their thread scope directly to the game. This includes
///   `game` and `walker` calls before the first frame ends.
/// - Shutdown does not wait for the steps, so their data must live as long as the process.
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

    pub(super) fn set_binding(&self, original: Original<F>, feature: &'static Feature) {
        let set = self.binding.set(Binding { original, feature });
        assert!(set.is_ok(), "each hook of {} is bound once", feature.name);
    }

    pub fn address(&self) -> Address {
        Address::from_function(self.replacement)
    }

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
