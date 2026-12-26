use crate::startup::Startup;
use p101_draw::DrawThread;
use p101_hooks::{ClientChanges, DllEntry, SystemD3d9};
use std::{ffi::c_void, ptr::null_mut, sync::OnceLock};
use windows::{
    Win32::Foundation::{E_NOTIMPL, HMODULE},
    core::{BOOL, HRESULT, PCWSTR},
};

const NO_EVENT: i32 = -1;

#[unsafe(no_mangle)]
unsafe extern "system" fn DllMain(module: HMODULE, reason: u32, _: *mut c_void) -> BOOL {
    unsafe { DllEntry::dll_main(module, reason, Startup::run) }
}

#[unsafe(no_mangle)]
pub extern "system" fn Direct3DCreate9(sdk_version: u32) -> *mut c_void {
    let direct3d =
        SystemD3d9::get().map_or(null_mut(), |system| (system.direct3d_create9)(sdk_version));
    unsafe { DrawThread::hook_device_creation(direct3d) };
    direct3d
}

/// Waits until our start is over, so never call it from `DllMain`.
#[unsafe(no_mangle)]
pub extern "system" fn performance_101_changes() -> &'static ClientChanges {
    ClientChanges::wait()
}

macro_rules! forward {
    ($($name:ident($($argument:ident: $type:ty),*) $(-> $result:ty = $missing:expr)?;)*) => {$(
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
