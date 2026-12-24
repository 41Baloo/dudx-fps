//! What our export `performance_101_changes` tells other add-ons that hook the client too. They rely on these layouts.

use super::{HookSet, VtableCopy};
use std::{ffi::c_void, sync::OnceLock};

/// A slot of the client's vtables that we have hooked, and the client's own function.
#[repr(C)]
pub struct MethodHook {
    pub slot: *mut *mut c_void,
    pub original: *mut c_void,
}

/// A vtable of ours that objects of the client may have, and that of their class.
#[repr(C)]
pub struct TableCopy {
    pub table: *mut *mut c_void,
    pub original: *mut *mut c_void,
}

/// All that we have changed in the client's vtables, but not in Direct3D's. Both lists live until the
/// process ends.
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
    /// Waits until our start is over, also if it failed, and returns the changes.
    pub fn wait() -> &'static Self {
        CHANGES.wait()
    }

    /// Makes the list of the changes and ends every [`wait`](Self::wait). Only the first call has an
    /// effect.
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
