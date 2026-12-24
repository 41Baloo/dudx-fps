use crate::draw_thread::{
    call_target::CallTarget,
    command_encoder::LockRange,
    draw_loop::{DrawLoop, Subject},
};
use p101_hooks::{ComMethodHook, HookError};
use std::{ffi::c_void, mem::offset_of};
use windows::{
    Win32::{Foundation::S_OK, Graphics::Direct3D9::IDirect3DVertexBuffer9_Vtbl},
    core::HRESULT,
};

type Lock =
    unsafe extern "system-unwind" fn(*mut c_void, u32, u32, *mut *mut c_void, u32) -> HRESULT;
type Unlock = unsafe extern "system-unwind" fn(*mut c_void) -> HRESULT;

/// Direct3D has four classes of vertex buffers and four of index buffers.
const CLASSES: usize = 8;

static LOCK: ComMethodHook<Lock, CLASSES> = unsafe {
    ComMethodHook::new(
        offset_of!(IDirect3DVertexBuffer9_Vtbl, Lock),
        [
            lock::<0>, lock::<1>, lock::<2>, lock::<3>, lock::<4>, lock::<5>, lock::<6>, lock::<7>,
        ],
    )
};

static UNLOCK: ComMethodHook<Unlock, CLASSES> = unsafe {
    ComMethodHook::new(
        offset_of!(IDirect3DVertexBuffer9_Vtbl, Unlock),
        [
            unlock::<0>,
            unlock::<1>,
            unlock::<2>,
            unlock::<3>,
            unlock::<4>,
            unlock::<5>,
            unlock::<6>,
            unlock::<7>,
        ],
    )
};

/// Hooks `Lock` and `Unlock` for all buffers of the same class. Vertex and index buffers have the two
/// in the same slots, so the same hooks serve both.
///
/// # Safety
/// The buffer must be live, and the library that its vtable lies in must stay loaded.
pub unsafe fn hook_buffer_class(buffer: *mut c_void) -> Result<(), HookError> {
    unsafe {
        LOCK.install(buffer)?;
        UNLOCK.install(buffer)
    }
}

/// Gives the game memory to write to if the loop knows the buffer.
///
/// # Safety
/// As for the original.
unsafe extern "system-unwind" fn lock<const INDEX: usize>(
    buffer: *mut c_void,
    offset: u32,
    size: u32,
    start: *mut *mut c_void,
    flags: u32,
) -> HRESULT {
    let range = LockRange {
        offset,
        size,
        flags,
    };
    if !start.is_null()
        && let Some(memory) = lock_in_loop(buffer, range)
    {
        unsafe { start.write(memory.cast()) };
        return S_OK;
    }
    CallTarget::run_direct(|| unsafe {
        LOCK.original::<INDEX>()(buffer, offset, size, start, flags)
    })
}

/// Takes what the game has written if the loop has given it the memory.
///
/// # Safety
/// As for the original.
unsafe extern "system-unwind" fn unlock<const INDEX: usize>(buffer: *mut c_void) -> HRESULT {
    if unlock_in_loop(buffer) {
        return S_OK;
    }
    CallTarget::run_direct(|| unsafe { UNLOCK.original::<INDEX>()(buffer) })
}

/// The part of [`lock`] that is the same for every class. Written into `lock` and `unlock`, the work
/// with the loop is compiled into each of their eight copies, and the DLL is 49 KB larger. Returns
/// `None` if Direct3D has to lock the buffer.
fn lock_in_loop(buffer: *mut c_void, range: LockRange) -> Option<*mut u8> {
    let lock = |draw_loop: &mut DrawLoop| Ok(draw_loop.encoder.lock(buffer, range)?);
    DrawLoop::with_loop(Subject::Buffer(buffer), "Lock", lock, || None)
}

/// The same for [`unlock`]. Returns whether the loop had locked the buffer.
fn unlock_in_loop(buffer: *mut c_void) -> bool {
    let unlock = |draw_loop: &mut DrawLoop| Ok(draw_loop.encoder.unlock(buffer));
    DrawLoop::with_loop(Subject::Buffer(buffer), "Unlock", unlock, || false)
}
