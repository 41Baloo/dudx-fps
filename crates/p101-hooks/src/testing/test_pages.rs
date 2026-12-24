use crate::Address;
use std::ffi::c_void;
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualAlloc,
};

/// Memory whose protection a test may change. It is never freed.
pub struct TestPages {
    base: *mut c_void,
    count: usize,
}

impl TestPages {
    pub const SIZE: usize = 4096;

    pub fn allocate(count: usize) -> Self {
        let (size, kind) = (count * Self::SIZE, MEM_RESERVE | MEM_COMMIT);
        let base = unsafe { VirtualAlloc(None, size, kind, PAGE_READWRITE) };
        assert!(!base.is_null(), "{count} pages are allocated");
        Self { base, count }
    }

    pub fn at(&self, offset: usize) -> Address {
        assert!(offset < self.count * Self::SIZE);
        Address::from_ptr(self.base.wrapping_byte_add(offset))
    }

    pub fn write(&self, offset: usize, bytes: &[u8]) {
        assert!(offset + bytes.len() <= self.count * Self::SIZE);
        let at: *mut u8 = self.at(offset).as_mut_ptr();
        unsafe { at.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    }

    pub fn protect(&self, page: usize, protection: PAGE_PROTECTION_FLAGS) {
        let page = self.at(page * Self::SIZE);
        unsafe { page.protect(Self::SIZE, protection) }.unwrap();
    }

    pub fn protection(&self, page: usize) -> PAGE_PROTECTION_FLAGS {
        self.at(page * Self::SIZE).query_region().unwrap().Protect
    }
}
