//! The functions that the DLL exports. Those of Direct3D go on to the system's library, even if our start failed,
//! because the client needs some of them, and the overlay of another program may ask for the others.
//! `performance_101_changes` tells other add-ons what we have changed.

use crate::startup::Startup;
use p101_draw::DrawThread;
use p101_hooks::{ClientChanges, DllEntry, SystemD3d9};
use std::{ffi::c_void, ptr::null_mut, sync::OnceLock};
use windows::{
    Win32::Foundation::{E_NOTIMPL, HMODULE},
    core::{BOOL, HRESULT, PCWSTR},
};

/// What Direct3D returns for an event that no debugger records.
const NO_EVENT: i32 = -1;

/// Starts our main thread with [`Startup::run`] when the game loads the DLL. In another program it starts nothing.
///
/// # Safety
/// Only the loader of Windows may call this.
#[unsafe(no_mangle)]
unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    unsafe { DllEntry::dll_main(module, reason, Startup::run) }
}

/// Creates Direct3D through the system's library, or returns null if that cannot be loaded. Unless we are shut
/// down, we track the game's device that it makes.
#[unsafe(no_mangle)]
pub extern "system" fn Direct3DCreate9(sdk_version: u32) -> *mut c_void {
    let direct3d = SystemD3d9::get().map_or(null_mut(), |system| (system.create)(sdk_version));
    unsafe { DrawThread::hook_device_creation(direct3d) };
    direct3d
}

/// Returns what we have changed in the client's vtables, for other add-ons. Waits until our start is over, so it must
/// not be called from `DllMain`.
#[unsafe(no_mangle)]
pub extern "system" fn performance_101_changes() -> &'static ClientChanges {
    ClientChanges::wait()
}

/// Exports functions that call those of the system's library, or return the given value if it cannot be loaded or
/// lacks them.
macro_rules! forward {
    ($($name:ident($($argument:ident: $type:ty),*) $(-> $result:ty = $missing:expr)?;)*) => {$(
        /// # Safety
        /// The arguments must be valid for the function of Direct3D.
        #[unsafe(no_mangle)]
        unsafe extern "system" fn $name($($argument: $type),*) $(-> $result)? {
            type Function = unsafe extern "system" fn($($type),*) $(-> $result)?;
            static FUNCTION: OnceLock<Option<Function>> = OnceLock::new();
            match unsafe { SystemD3d9::function(&FUNCTION, stringify!($name)) } {
                Some(function) => unsafe { function($($argument),*) },
                None => { $($missing)? }
            }
        }
    )*};
}

forward! {
    Direct3DCreate9Ex(sdk_version: u32, direct3d: *mut *mut c_void) -> HRESULT = E_NOTIMPL;
    Direct3DShaderValidatorCreate9() -> *mut c_void = null_mut();
    D3DPERF_BeginEvent(color: u32, name: PCWSTR) -> i32 = NO_EVENT;
    D3DPERF_EndEvent() -> i32 = NO_EVENT;
    D3DPERF_GetStatus() -> u32 = 0;
    D3DPERF_QueryRepeatFrame() -> BOOL = BOOL(0);
    D3DPERF_SetMarker(color: u32, name: PCWSTR);
    D3DPERF_SetOptions(options: u32);
    D3DPERF_SetRegion(color: u32, name: PCWSTR);
}
