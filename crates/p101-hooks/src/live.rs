use crate::Address;
use p101_engine::Function;
use std::ops::Deref;

/// Proof that an engine value was found in this process and not in a saved image. Only such a
/// function can be called or hooked.
pub struct Live<T: 'static>(&'static T);

impl<T> Clone for Live<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Live<T> {}

impl<T> Deref for Live<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0
    }
}

impl<T> Live<T> {
    /// # Safety
    /// The value must have been found in the image of this process.
    pub unsafe fn assume(value: &'static T) -> Self {
        Self(value)
    }

    pub fn get(self) -> &'static T {
        self.0
    }

    pub fn map<P>(self, select: impl FnOnce(&T) -> &P) -> Live<P> {
        Live(select(self.0))
    }
}

impl<F: Copy> Live<Function<F>> {
    pub fn function(self) -> F {
        unsafe { Address::from_ptr(self.address()).to_function() }
    }
}
