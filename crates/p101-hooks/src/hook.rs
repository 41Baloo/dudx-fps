mod client_changes;
mod com_method_hook;
mod error;
mod import;
mod site;
mod slot;
mod vtable_copy;

pub use client_changes::{ClientChanges, MethodHook, TableCopy};
pub use com_method_hook::ComMethodHook;
pub use error::HookError;
pub use site::HookSite;
pub use vtable_copy::{Override, VtableCopy};

use crate::{Feature, FunctionAddress, Live, Shutdown};
use p101_engine::{Engine, Method};
use slot::{Patch, PointerSlot};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// What a hook does with a call.
pub enum Decision<S, R> {
    /// Goes on to the game's function, or to the step `through` in its place. The value goes to
    /// `through` and `after`.
    Forward(S),
    /// Returns this result, without the game's function, `through` or `after`.
    Replace(R),
}

impl Decision<(), ()> {
    pub fn skip_if(is_skipped: bool) -> Self {
        if is_skipped {
            Self::Replace(())
        } else {
            Self::Forward(())
        }
    }
}

/// Hooks that need each other. They go live in the order in which they were added, so a hook that
/// puts work off is added after those that do this work later.
///
/// ```ignore
/// let mut hooks = HookSet::default();
/// hooks.for_feature(engine, &FEATURE).add(|e| &e.body.update, UpdateBody::site())?;
/// hooks.install()?;
/// ```
#[derive(Default)]
pub struct HookSet(Vec<Patch>);

impl HookSet {
    /// Returns what adds the hooks of a feature to this set.
    pub fn for_feature(
        &mut self,
        engine: Live<Engine>,
        feature: &'static Feature,
    ) -> FeatureHooks<'_> {
        FeatureHooks {
            engine,
            feature,
            patches: &mut self.0,
        }
    }

    /// Installs all hooks, or none if another add-on has hooked one of the methods by then. If a later
    /// hook fails even so, those before it stay, and this requests shutdown with the reason and returns
    /// [`HookError::ShuttingDown`]. Once a shutdown is requested, it installs no further ones.
    pub fn install(&self) -> Result<(), HookError> {
        self.0.iter().try_for_each(|patch| patch.check())?;
        let mut installed = Self::lock_installed();
        for (index, &patch) in self.0.iter().enumerate() {
            if Shutdown::is_requested() {
                return Err(HookError::ShuttingDown);
            }
            if let Err(error) = patch.install() {
                if index == 0 {
                    return Err(error);
                }
                let reason = "hooks that need each other are only partly installed";
                Shutdown::request(format_args!("{reason}: {error}"));
                return Err(HookError::ShuttingDown);
            }
            VtableCopy::apply_to_all(patch);
            installed.push(patch);
        }
        Ok(())
    }

    /// Locks and returns the patches that are in the client's vtables. While the lock is held, no
    /// [`HookSet`] installs another one, so a vtable that is copied meanwhile misses none.
    fn lock_installed() -> MutexGuard<'static, Vec<Patch>> {
        static INSTALLED: Mutex<Vec<Patch>> = Mutex::new(Vec::new());
        INSTALLED.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns what one of the client's slots holds instead of our hook, such as the function of an
    /// add-on that came after us, or `None` if all hooks are in place.
    pub fn foreign_function(&self) -> Option<FunctionAddress> {
        self.0.iter().find_map(|patch| patch.foreign_function())
    }
}

/// Adds the hooks of one feature to a [`HookSet`].
pub struct FeatureHooks<'a> {
    engine: Live<Engine>,
    feature: &'static Feature,
    patches: &'a mut Vec<Patch>,
}

impl FeatureHooks<'_> {
    /// Adds a hook on a method, in the vtables that [`Method`] lists.
    ///
    /// # Panics
    /// If the site is already bound.
    pub fn add<O: 'static, F: Copy + 'static, const N: usize>(
        &mut self,
        select: impl FnOnce(&Engine) -> &Method<O, F, N>,
        site: &'static HookSite<F>,
    ) -> Result<(), HookError> {
        let method = self.engine.map(select);
        let patches = site.bind(method.slots()?, method.original(), self.feature);
        self.patches.extend(patches);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Address, testing::TestProcess};

    type Method = unsafe extern "system-unwind" fn(u32) -> u32;

    extern "system-unwind" fn add_one(value: u32) -> u32 {
        value + 1
    }

    fn before(value: u32) -> Decision<(), u32> {
        match value {
            0 => Decision::Replace(100),
            _ => panic!("a mistake"),
        }
    }

    crate::hook_site!(Hook(value: u32) -> u32, any before before);

    #[test]
    fn calls_the_game_after_a_panic() {
        static FEATURE: Feature = Feature::new("test");
        TestProcess::run(|| {
            let method: &mut Method = Box::leak(Box::new(add_one));
            let slot = unsafe { PointerSlot::<Method>::new(Address::from_ptr(method)) }.unwrap();
            let hooks = HookSet(Hook::site().bind(vec![slot], add_one, &FEATURE));
            hooks.install().unwrap();
            let results = [0, 1, 0].map(|value| unsafe { slot.load()(value) });
            assert_eq!(results, [100, 2, 1]);
            assert_eq!(*Shutdown::reasons(), ["test panicked: a mistake"]);
        });
    }
}
