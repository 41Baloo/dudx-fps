use std::{borrow::Borrow, ffi::c_void, ptr::with_exposed_provenance_mut};
use windows::core::{IUnknown, Interface};
use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout};

/// The address of a Direct3D object in a command, or none.
///
/// Whoever writes a command keeps its object until the command was played for the last time. No
/// other object has the address meanwhile, and none gets that of an object that the device has bound.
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

/// Finds an object in a map by a number, which may be no object's address.
impl Borrow<usize> for ObjectAddress {
    fn borrow(&self) -> &usize {
        &self.0
    }
}
