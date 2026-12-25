use std::{borrow::Borrow, ffi::c_void, ptr::with_exposed_provenance_mut};
use windows::core::{IUnknown, Interface};
use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout};

/// The object stays alive until its last command was played, so no other gets its address.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, FromBytes, IntoBytes, KnownLayout, Immutable,
)]
#[repr(transparent)]
pub struct ObjectAddress(usize);

impl ObjectAddress {
    pub const NONE: Self = Self(0);

    pub fn of(object: &IUnknown) -> Self {
        Self(object.as_raw().expose_provenance())
    }

    pub fn addr(self) -> usize {
        self.0
    }

    pub fn raw(self) -> *mut c_void {
        with_exposed_provenance_mut(self.0)
    }
}

impl Borrow<usize> for ObjectAddress {
    fn borrow(&self) -> &usize {
        &self.0
    }
}
