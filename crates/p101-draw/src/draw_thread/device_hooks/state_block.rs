use super::DeviceVtable;
use crate::{
    SharedDevice,
    draw_thread::draw_loop::{DrawLoop, StopReason, Subject},
    saved_state::SavedState,
};
use std::{
    ffi::c_void,
    mem::replace,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use windows::{
    Win32::Graphics::Direct3D9::{
        IDirect3DDevice9, IDirect3DStateBlock9, IDirect3DStateBlock9_Impl,
    },
    core::{Error, HRESULT, Interface, Result, implement},
};

/// A state block of ours, which a program gets for all settings while a loop runs. It stays usable after
/// the loop has ended.
#[implement(IDirect3DStateBlock9)]
pub struct SavedStateBlock {
    device: SharedDevice,
    saved: Mutex<Arc<SavedState>>,
}

impl SavedStateBlock {
    pub fn create(device: SharedDevice, saved: SavedState) -> IDirect3DStateBlock9 {
        let saved = Mutex::new(Arc::new(saved));
        Self { device, saved }.into()
    }

    fn lock_saved(&self) -> MutexGuard<'_, Arc<SavedState>> {
        self.saved.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl IDirect3DStateBlock9_Impl for SavedStateBlock_Impl {
    fn GetDevice(&self) -> Result<IDirect3DDevice9> {
        Ok(IDirect3DDevice9::clone(&self.device))
    }

    fn Capture(&self) -> Result<()> {
        let save = |draw_loop: &mut DrawLoop| Ok(Ok(draw_loop.encoder.save()));
        let subject = Subject::Device(self.device.as_raw());
        let read = || SavedState::read::<Error>(&self.device);
        let saved = DrawLoop::with_loop(subject, "Capture", save, read)?;
        let replaced = replace(&mut *self.lock_saved(), Arc::new(saved));
        drop(replaced);
        Ok(())
    }

    fn Apply(&self) -> Result<()> {
        let saved = Arc::clone(&self.lock_saved());
        let restore = |draw_loop: &mut DrawLoop| Ok(Ok(draw_loop.encoder.restore(&saved)?));
        let subject = Subject::Device(self.device.as_raw());
        let restore_directly = || self.device.set_state(&saved.state);
        DrawLoop::with_loop(subject, "Apply", restore, restore_directly)
    }
}

/// A state block of Direct3D's own, in a wrapper that ends the loop before the block is used. A program
/// gets one without a loop, for a part of the settings, and from a recording.
#[implement(IDirect3DStateBlock9)]
pub struct WrappedStateBlock {
    native: IDirect3DStateBlock9,
    /// Kept alive by the native block, and only compared.
    device: *mut c_void,
}

/// Only blocks of devices with our vtable are wrapped. Those were made with `D3DCREATE_MULTITHREADED`, so
/// any thread may use their objects.
unsafe impl Send for WrappedStateBlock {}
unsafe impl Sync for WrappedStateBlock {}

impl WrappedStateBlock {
    /// Wraps the state block that a call to Direct3D has made, if the device has our vtable. Returns the
    /// result of that call.
    ///
    /// # Safety
    /// The device must be live. If the call succeeded, `block` must hold what it has made for the device.
    pub unsafe fn wrap(result: HRESULT, device: *mut c_void, block: *mut *mut c_void) -> HRESULT {
        let of_device = unsafe { IDirect3DDevice9::from_raw_borrowed(&device) };
        if result.is_ok() && of_device.is_some_and(DeviceVtable::has_method_of_ours) {
            let native = unsafe { IDirect3DStateBlock9::from_raw(block.read()) };
            let wrapped = IDirect3DStateBlock9::from(Self { native, device });
            unsafe { block.write(wrapped.into_raw()) };
        }
        result
    }

    fn stop_and_call_original(
        &self,
        call: &'static str,
        call_original: impl FnOnce(&IDirect3DStateBlock9) -> Result<()>,
    ) -> Result<()> {
        let stop = |_: &mut DrawLoop| Err(StopReason::OldStateBlock);
        let subject = Subject::Device(self.device);
        DrawLoop::with_loop(subject, call, stop, || call_original(&self.native))
    }
}

impl IDirect3DStateBlock9_Impl for WrappedStateBlock_Impl {
    fn GetDevice(&self) -> Result<IDirect3DDevice9> {
        unsafe { self.native.GetDevice() }
    }

    fn Capture(&self) -> Result<()> {
        self.stop_and_call_original("Capture", |native| unsafe { native.Capture() })
    }

    fn Apply(&self) -> Result<()> {
        self.stop_and_call_original("Apply", |native| unsafe { native.Apply() })
    }
}
