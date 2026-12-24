use std::{
    fmt::{Debug, Display, Formatter, Result as FmtResult},
    mem::transmute_copy,
};
use windows::{
    Win32::System::Memory::{
        MEMORY_BASIC_INFORMATION, PAGE_PROTECTION_FLAGS, VirtualProtect, VirtualQuery,
    },
    core::{Error, Result as WindowsResult},
};

/// An address in the game's process. It need not be readable.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(transparent)]
pub struct Address(usize);

impl Address {
    pub const fn new(raw: usize) -> Self {
        Self(raw)
    }

    pub fn from_ptr<T: ?Sized>(pointer: *const T) -> Self {
        Self(pointer.expose_provenance())
    }

    pub(crate) fn from_function<F: Copy>(function: F) -> Self {
        const { assert!(size_of::<F>() == size_of::<usize>()) }
        Self::from_ptr(unsafe { transmute_copy::<F, *const ()>(&function) })
    }

    /// # Safety
    /// `F` must be the type of the function at this address.
    pub(crate) unsafe fn to_function<F: Copy>(self) -> F {
        const { assert!(size_of::<F>() == size_of::<usize>()) }
        unsafe { transmute_copy(&self.as_ptr::<()>()) }
    }

    pub const fn raw(self) -> usize {
        self.0
    }

    pub const fn is_null(self) -> bool {
        self.0 == 0
    }

    pub fn as_ptr<T>(self) -> *const T {
        std::ptr::with_exposed_provenance(self.0)
    }

    pub fn as_mut_ptr<T>(self) -> *mut T {
        std::ptr::with_exposed_provenance_mut(self.0)
    }

    /// Returns the allocation, type and protection of the page that this address lies in, and how far
    /// the pages from there on have the same.
    pub(crate) fn query_region(self) -> WindowsResult<MEMORY_BASIC_INFORMATION> {
        let mut region = MEMORY_BASIC_INFORMATION::default();
        let length = size_of_val(&region);
        if unsafe { VirtualQuery(Some(self.as_ptr()), &mut region, length) } == 0 {
            return Err(Error::from_thread());
        }
        Ok(region)
    }

    /// Changes the protection of the pages that these bytes lie in. Returns the old one of the first
    /// page.
    ///
    /// # Safety
    /// Whoever uses the pages meanwhile must get along with the new protection.
    pub(crate) unsafe fn protect(
        self,
        byte_count: usize,
        protection: PAGE_PROTECTION_FLAGS,
    ) -> WindowsResult<PAGE_PROTECTION_FLAGS> {
        let mut old_protection = PAGE_PROTECTION_FLAGS::default();
        unsafe { VirtualProtect(self.as_ptr(), byte_count, protection, &mut old_protection) }?;
        Ok(old_protection)
    }
}

impl Display for Address {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> FmtResult {
        write!(formatter, "{:#x}", self.0)
    }
}

impl Debug for Address {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> FmtResult {
        Display::fmt(self, formatter)
    }
}
