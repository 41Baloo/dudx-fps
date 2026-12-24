use super::device_vtable::{DeviceVtable, ORIGINAL};
use std::{ffi::c_void, ptr, sync::OnceLock};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Direct3D9::{IDirect3DDevice9, IDirect3DDevice9_Vtbl},
            Gdi::RGNDATA,
        },
    },
    core::{HRESULT, Interface},
};

type BeforePresent = fn(&IDirect3DDevice9) -> Option<HRESULT>;

static CHANGED: OnceLock<IDirect3DDevice9_Vtbl> = OnceLock::new();
static BEFORE_PRESENT: OnceLock<BeforePresent> = OnceLock::new();

/// Runs a function before Direct3D's `Present`, whichever thread calls it, as an overlay does that changes
/// the code of that method. If it returns a result, Direct3D is not called. Only the first call in the
/// process counts.
pub fn before_present(run: BeforePresent) {
    let _ = BEFORE_PRESENT.set(run);
    CHANGED.get_or_init(|| IDirect3DDevice9_Vtbl {
        Present: present,
        ..unsafe { ptr::read(DeviceVtable::original()) }
    });
}

pub fn changed_vtable() -> Option<&'static IDirect3DDevice9_Vtbl> {
    CHANGED.get()
}

unsafe extern "system" fn present(
    device: *mut c_void,
    source: *const RECT,
    destination: *const RECT,
    window: HWND,
    dirty: *const RGNDATA,
) -> HRESULT {
    let run = BEFORE_PRESENT.get().unwrap();
    let result = run(unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }.unwrap());
    let original = ORIGINAL.get().unwrap().Present;
    result.unwrap_or_else(|| unsafe { original(device, source, destination, window, dirty) })
}
