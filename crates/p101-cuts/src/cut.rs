use hashbrown::HashMap;
use p101_engine::Engine;
use p101_hooks::{
    Address, ClassError, Feature, FeatureHooks, HookError, HookSet, Live, MemoryError,
};
use std::{
    cell::RefCell,
    mem::{Discriminant, discriminant},
    panic::Location,
};

type AddHooks = fn(&mut FeatureHooks<'_>) -> Result<(), HookError>;

/// A cut with its name, which the log prints, and its hooks.
pub(crate) struct Cut {
    pub feature: Feature,
    /// Adds the hooks in the order in which they go live.
    add_hooks: AddHooks,
}

impl Cut {
    /// Makes a cut without hooks, which [`Self::with_hooks`] adds. One that stays without them
    /// names failures in the log, and can own the hooks of a vtable copy.
    pub const fn new(name: &'static str) -> Self {
        Self {
            feature: Feature::new(name),
            add_hooks: |_| Ok(()),
        }
    }

    pub const fn with_hooks(self, add_hooks: AddHooks) -> Self {
        Self { add_hooks, ..self }
    }

    /// Lets the hooks go on after a shutdown for as long as `is_busy` says so.
    pub const fn open_while(self, is_busy: fn() -> bool) -> Self {
        let feature = self.feature.open_while(is_busy);
        Self { feature, ..self }
    }

    /// Installs the hooks of cuts that need each other as one [`HookSet`].
    pub fn install(engine: Live<Engine>, cuts: &[&'static Self]) -> Result<(), HookError> {
        let mut hooks = HookSet::default();
        for cut in cuts {
            (cut.add_hooks)(&mut hooks.for_feature(engine, &cut.feature))?;
        }
        hooks.install()
    }

    /// Returns the result of `work`, or logs its error and returns the default, which should leave
    /// the work to the game if that is possible.
    pub fn run<R: Default>(&self, work: impl FnOnce() -> Result<R, CutError>) -> R {
        work().unwrap_or_else(|error| {
            self.log_failure(error);
            R::default()
        })
    }

    /// Logs the first failure of each cause on this thread, and each doubling of its count.
    pub fn log_failure(&self, error: CutError) {
        if !p101_hooks::Log::DETAILED {
            return;
        }
        let cut = self.feature.name;
        let location = match error {
            CutError::Memory(error) | CutError::Class(ClassError::Memory(error)) => {
                Some(error.caller)
            }
            _ => None,
        };
        let cause = (cut, discriminant(&error), location);
        let count = FAILURES.with_borrow_mut(|failures| {
            let count = failures.entry(cause).or_insert(0);
            *count += 1;
            *count
        });
        if count.is_power_of_two() {
            tracing::info!("cut {cut} failed, {count}x so far: {error}");
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub(crate) enum CutError {
    #[error(transparent)]
    Memory(#[from] MemoryError),
    #[error(transparent)]
    Class(#[from] ClassError),
    #[error("an object of the game has the unknown vtable {0}")]
    UnknownVtable(Address),
    #[error("the vtable of a figure has been replaced while its walk was skipped")]
    VtableReplaced,
    #[error("a list or string of the game is longer than its capacity")]
    InvalidLength,
    #[error("the chat has too many channel tabs")]
    TooManyChannels,
    #[error("a string of the game is not terminated")]
    Unterminated,
    #[error("a string of the game is too long")]
    StringTooLong,
    #[error("a body has no weak pointer to itself")]
    NoWeakSelf,
    #[error("the stack for the animations of a figure cannot be allocated")]
    NoStack,
    #[error("a figure has too many nodes")]
    TooManyNodes,
    #[error("a list of cached bones has no buckets")]
    NoBuckets,
    #[error("a mesh has too many bones")]
    TooManyBones,
    #[error("a particle system has too many inputs")]
    TooManyParticleInputs,
    #[error("a child does not belong to the node that lists it")]
    WrongParent,
    #[error("the world's root has a parent")]
    RootHasParent,
    #[error("the game has no window")]
    NoWindow,
}

thread_local! {
    static FAILURES: RefCell<HashMap<Cause, u64>> = RefCell::default();
}

/// What the log counts together: the cut, its kind of error and the code that met a memory error.
type Cause = (
    &'static str,
    Discriminant<CutError>,
    Option<&'static Location<'static>>,
);
