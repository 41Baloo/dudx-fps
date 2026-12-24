use super::DeviceVtable;
use crate::{
    DeviceError, SharedDevice,
    draw_thread::{
        FEATURE,
        draw_loop::{DrawLoop, StopReason},
    },
};
use p101_hooks::{ComMethodHook, HookError};
use std::{ffi::c_void, mem::offset_of};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::Direct3D9::{
            D3DDEVTYPE, D3DPRESENT_INTERVAL_IMMEDIATE, D3DPRESENT_PARAMETERS, IDirect3D9_Vtbl,
            IDirect3DDevice9,
        },
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetClassNameW, GetWindowThreadProcessId},
    },
    core::{HRESULT, Interface},
};

pub(crate) const GAME_WINDOW_CLASS: &str = "Wizard Graphical Client";

type CreateDevice = unsafe extern "system-unwind" fn(
    *mut c_void,
    u32,
    D3DDEVTYPE,
    HWND,
    u32,
    *mut D3DPRESENT_PARAMETERS,
    *mut *mut c_void,
) -> HRESULT;

/// All factories have the same class.
static CREATE_DEVICE: ComMethodHook<CreateDevice, 1> =
    unsafe { ComMethodHook::new(offset_of!(IDirect3D9_Vtbl, CreateDevice), [create_device]) };

#[derive(Debug, thiserror::Error)]
enum DeviceHookError {
    #[error(transparent)]
    Hook(#[from] HookError),
    #[error(transparent)]
    Device(#[from] DeviceError),
}

/// Hooks `CreateDevice` of the factory, unless performance_101 is shut down.
///
/// # Safety
/// The factory must be null, or live and of a library that stays loaded.
pub unsafe fn hook_device_creation(factory: *mut c_void) {
    if factory.is_null() || FEATURE.is_closed() {
        return;
    }
    FEATURE.run_guarded(|| {
        if let Err(error) = unsafe { CREATE_DEVICE.install(factory) } {
            tracing::warn!("Direct3D not hooked: {error}; the draw thread stays off");
        }
    });
}

/// Ends the draw loop before the game makes a device, makes it without vsync and gives it our vtable.
///
/// # Safety
/// As for the original.
unsafe extern "system-unwind" fn create_device(
    factory: *mut c_void,
    adapter: u32,
    kind: D3DDEVTYPE,
    window: HWND,
    behavior: u32,
    parameters: *mut D3DPRESENT_PARAMETERS,
    device: *mut *mut c_void,
) -> HRESULT {
    let create = || unsafe {
        let original = CREATE_DEVICE.original::<0>();
        original(factory, adapter, kind, window, behavior, parameters, device)
    };
    let is_of_game = FEATURE.run_guarded(|| unsafe { is_of_game(window, parameters) });
    if is_of_game != Some(true) {
        return create();
    }
    DrawLoop::stop("CreateDevice", StopReason::NewDevice);
    let result = unsafe { without_vsync("created", parameters, create) };
    if result.is_ok() {
        FEATURE.run_guarded(|| {
            let device = unsafe { IDirect3DDevice9::from_raw_borrowed(&*device) };
            if let Some(Err(error)) = device.map(hook_device) {
                tracing::warn!("game device not hooked: {error}; the draw thread stays off");
            }
        });
    }
    result
}

fn hook_device(device: &IDirect3DDevice9) -> Result<(), DeviceHookError> {
    Ok(DeviceVtable::install(&SharedDevice::new(device.clone())?)?)
}

/// Returns whether a new device will be the game's: it is for the game's window, and the window's thread
/// makes it. An overlay's thread may make one for the window too. After a shutdown none is.
///
/// # Safety
/// The parameters must be null or readable.
unsafe fn is_of_game(window: HWND, parameters: *const D3DPRESENT_PARAMETERS) -> bool {
    if parameters.is_null() || FEATURE.is_closed() {
        return false;
    }
    let device_window = unsafe { (&raw const (*parameters).hDeviceWindow).read_unaligned() };
    let window = if device_window.is_invalid() {
        window
    } else {
        device_window
    };
    let window = unsafe { GetAncestor(window, GA_ROOT) };
    let threads = unsafe { [GetWindowThreadProcessId(window, None), GetCurrentThreadId()] };
    has_game_window_class(window) && threads[0] == threads[1]
}

pub fn has_game_window_class(window: HWND) -> bool {
    let mut class = [0; 64];
    let length = unsafe { GetClassNameW(window, &mut class) };
    let class = class.into_iter().take(length as usize);
    class.eq(GAME_WINDOW_CLASS.encode_utf16())
}

/// Runs a call that makes or resets the game's device, with vsync turned off in the parameters that it
/// reads unless they ask for exclusive full screen. After the call the game finds its own interval in
/// them again.
///
/// # Safety
/// The parameters must be null or stay readable and writable during the call.
pub unsafe fn without_vsync(
    event: &str,
    parameters: *mut D3DPRESENT_PARAMETERS,
    call: impl FnOnce() -> HRESULT,
) -> HRESULT {
    const NO_VSYNC: u32 = D3DPRESENT_INTERVAL_IMMEDIATE as u32;
    if parameters.is_null() || FEATURE.is_closed() {
        return call();
    }
    let asked = unsafe { parameters.read_unaligned() };
    let interval = unsafe { &raw mut (*parameters).PresentationInterval };
    let has_vsync = asked.Windowed.as_bool() && asked.PresentationInterval != NO_VSYNC;
    if has_vsync {
        unsafe { interval.write_unaligned(NO_VSYNC) };
    }
    let result = call();
    if has_vsync {
        unsafe { interval.write_unaligned(asked.PresentationInterval) };
    }
    if result.is_ok() {
        let used = unsafe { parameters.read_unaligned() };
        let (width, height) = (used.BackBufferWidth, used.BackBufferHeight);
        let vsync = if has_vsync { ", vsync turned off" } else { "" };
        FEATURE.run_guarded(|| tracing::info!("game device {event}: {width}x{height}{vsync}"));
    }
    result
}
