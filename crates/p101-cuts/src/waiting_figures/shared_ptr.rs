//! Strong and weak pointers of ours to objects that the game holds in a shared pointer.

use p101_engine::abi::{ControlBlock, SharedPtr};
use p101_hooks::{Game, MemoryError};
use std::{
    mem::ManuallyDrop,
    sync::atomic::{AtomicU32, Ordering::AcqRel, Ordering::Acquire},
};

/// A weak pointer of ours to an object of the game. It keeps the control block, but the object may
/// be gone.
pub(super) struct WeakPtr<T>(SharedPtr<T>);

impl<T> WeakPtr<T> {
    /// Returns a weak pointer to the object of a strong or weak pointer of the game, or `None` if
    /// it is null or the object is gone.
    ///
    /// # Safety
    /// The game must hold the pointer until this returns.
    #[track_caller]
    pub unsafe fn new(game: Game<'_>, pointer: &SharedPtr<T>) -> Result<Option<Self>, MemoryError> {
        if pointer.object.is_null() || !game.is_alive(pointer)? {
            return Ok(None);
        }
        Counts(pointer.control).weak().fetch_add(1, AcqRel);
        Ok(Some(Self(SharedPtr { ..*pointer })))
    }

    /// Returns the object, which may be gone.
    pub fn object(&self) -> *mut T {
        self.0.object
    }

    pub fn is_dropped(&self) -> bool {
        Counts(self.0.control).strong().load(Acquire) == 0
    }

    /// Returns a strong pointer, or `None` if the object is gone.
    pub fn upgrade(self) -> Option<StrongPtr<T>> {
        let increment = |strong| (strong > 0).then(|| strong + 1);
        let counts = Counts(self.0.control);
        counts
            .strong()
            .try_update(AcqRel, Acquire, increment)
            .ok()?;
        Some(StrongPtr(SharedPtr { ..self.0 }))
    }
}

impl<T> Drop for WeakPtr<T> {
    fn drop(&mut self) {
        Counts(self.0.control).release_weak();
    }
}

/// A strong pointer of ours to an object of the game, which lives at least until this is dropped.
/// Dropping the last one runs the object's destructor, which is code of the game.
pub(super) struct StrongPtr<T>(SharedPtr<T>);

impl<T> StrongPtr<T> {
    /// Takes over a pointer that the game passed by value.
    ///
    /// # Safety
    /// The pointer must not be null. The caller must own it and may not use it again.
    pub unsafe fn from_game(pointer: SharedPtr<T>) -> Self {
        Self(pointer)
    }

    /// Returns a pointer to pass by value to the game, which drops it.
    pub fn into_game(self) -> SharedPtr<T> {
        let this = ManuallyDrop::new(self);
        SharedPtr { ..this.0 }
    }

    pub fn object(&self) -> *mut T {
        self.0.object
    }
}

impl<T> Drop for StrongPtr<T> {
    fn drop(&mut self) {
        let counts = Counts(self.0.control);
        if counts.strong().fetch_sub(1, AcqRel) == 1 {
            unsafe { ((*(*counts.0).vtable).drop_object)(counts.0) };
            counts.release_weak();
        }
    }
}

/// The counts of an object of the game. Each pointer of ours owns one strong or one weak reference.
#[derive(Clone, Copy)]
struct Counts(*mut ControlBlock);

impl Counts {
    fn strong(&self) -> &AtomicU32 {
        unsafe { AtomicU32::from_ptr(&raw mut (*self.0).strong) }
    }

    fn weak(&self) -> &AtomicU32 {
        unsafe { AtomicU32::from_ptr(&raw mut (*self.0).weak) }
    }

    /// Gives back a weak reference, and frees the control block with the last one. All strong
    /// pointers together hold one.
    fn release_weak(self) {
        if self.weak().fetch_sub(1, AcqRel) == 1 {
            unsafe { ((*(*self.0).vtable).drop_block)(self.0) }
        }
    }
}
