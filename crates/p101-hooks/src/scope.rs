use std::{cell::Cell, marker::PhantomData, mem, thread::LocalKey};

/// Keeps a value in a thread-local until this is dropped, and then puts the previous one back. A C++
/// exception drops it too, any other exception does not.
#[must_use]
pub struct Scope<T: Default + 'static> {
    local: &'static LocalKey<Cell<T>>,
    previous: T,
    /// Keeps it on its thread.
    not_send: PhantomData<*const ()>,
}

impl<T: Default + 'static> Scope<T> {
    pub fn enter(local: &'static LocalKey<Cell<T>>, value: T) -> Self {
        let previous = local.replace(value);
        Self {
            local,
            previous,
            not_send: PhantomData,
        }
    }

    /// Ends the scope and returns its last value.
    pub fn leave(self) -> T {
        self.local.take()
    }
}

impl<T: Default + 'static> Drop for Scope<T> {
    fn drop(&mut self) {
        self.local.set(mem::take(&mut self.previous));
    }
}
