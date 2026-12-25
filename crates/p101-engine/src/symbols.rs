//! Addresses hold only in the process whose image they were found in. Tests read the `Debug` texts.

use crate::abi::Vtable;
use std::{fmt, marker::PhantomData};

pub struct Global<T>(u64, PhantomData<fn() -> T>);

impl<T> Global<T> {
    pub(crate) fn new(address: u64) -> Self {
        Self(address, PhantomData)
    }

    pub fn address(&self) -> *mut T {
        self.0 as *mut T
    }
}

impl<T> fmt::Debug for Global<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at {:#x}", self.0)
    }
}

#[repr(transparent)]
pub struct Function<F>(u64, PhantomData<fn() -> F>);

impl<F> Function<F> {
    pub(crate) fn new(address: u64) -> Self {
        Self(address, PhantomData)
    }

    pub fn address(&self) -> *const () {
        self.0 as *const ()
    }
}

impl<F> fmt::Debug for Function<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "code at {:#x}", self.0)
    }
}

pub struct FieldOffset<T, V>(u32, PhantomData<fn() -> (T, V)>);

impl<T, V> FieldOffset<T, V> {
    pub(crate) const fn new(offset: u32) -> Self {
        Self(offset, PhantomData)
    }

    pub(crate) fn then<U>(&self, inner: FieldOffset<V, U>) -> FieldOffset<T, U> {
        FieldOffset::new(self.0 + inner.0)
    }

    pub fn address_in(&self, object: *mut T) -> Option<*mut V> {
        let offset = self.0 as usize;
        if object.is_null() || object.addr().checked_add(offset).is_none() {
            return None;
        }
        Some(object.wrapping_byte_add(offset).cast())
    }
}

impl<T, V> fmt::Debug for FieldOffset<T, V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "+{:#x}", self.0)
    }
}

/// Where a method of type `F` lies in the vtables of the class `T`, in bytes from their start. An
/// empty slot is `None`.
pub type MethodSlot<T, F> = FieldOffset<Vtable<T>, Option<F>>;

/// A virtual method of the class `T`: its function, its slot and the `N` vtables in which a hook
/// replaces it. Other vtables can hold the function too: a hook does not see calls through those.
pub struct Method<T, F, const N: usize = 1> {
    pub vtables: [Global<Vtable<T>>; N],
    pub slot: MethodSlot<T, F>,
    pub target: Function<F>,
}

impl<T, F> Method<T, F> {
    pub fn vtable(&self) -> *mut Vtable<T> {
        self.vtables[0].address()
    }
}

impl<T, F, const N: usize> fmt::Debug for Method<T, F, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} is {:?} in", self.slot, self.target)?;
        let mut vtables = self.vtables.iter();
        vtables.try_for_each(|vtable| write!(f, " {:#x}", vtable.0))
    }
}
