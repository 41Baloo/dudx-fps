//! What our export `performance_101_changes` tells other add-ons, which rely on these layouts.

use super::{HookSet, VtableCopy};
use std::{ffi::c_void, sync::OnceLock};

#[repr(C)]
pub struct MethodHook {
    pub slot: *mut *mut c_void,
    pub original: *mut c_void,
}

#[repr(C)]
pub struct TableCopy {
    pub table: *mut *mut c_void,
    pub original: *mut *mut c_void,
}

/// Our changes in the client's vtables, not in Direct3D's. Both lists live until the process ends.
#[repr(C)]
pub struct ClientChanges {
    pub methods: *const MethodHook,
    pub method_count: usize,
    pub copies: *const TableCopy,
    pub copy_count: usize,
}

unsafe impl Send for ClientChanges {}
unsafe impl Sync for ClientChanges {}

static CHANGES: OnceLock<ClientChanges> = OnceLock::new();

impl ClientChanges {
    /// Waits until our start is over, also if it failed.
    pub fn wait() -> &'static Self {
        CHANGES.wait()
    }

    pub(crate) fn publish() {
        CHANGES.get_or_init(|| {
            let methods: Vec<_> = HookSet::lock_installed()
                .iter()
                .map(|patch| MethodHook {
                    slot: patch.slot.address().as_mut_ptr(),
                    original: patch.original.as_mut_ptr(),
                })
                .collect();
            let copies: Vec<_> = VtableCopy::all()
                .map(|copy| TableCopy {
                    table: copy.vtable().cast(),
                    original: copy.class_vtable.as_mut_ptr(),
                })
                .collect();
            let (methods, copies) = (methods.leak(), copies.leak());
            Self {
                methods: methods.as_ptr(),
                method_count: methods.len(),
                copies: copies.as_ptr(),
                copy_count: copies.len(),
            }
        });
    }
}
