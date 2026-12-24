use std::{ffi::c_void, ops::Deref, ptr::null_mut};
use windows::{
    Win32::{Foundation::HWND, Graphics::Direct3D9::*},
    core::{HRESULT, IUnknown, Interface},
};

#[derive(Debug, thiserror::Error)]
pub enum DeviceError {
    #[error("the device was created without D3DCREATE_MULTITHREADED")]
    SingleThreaded,
    #[error("Direct3D: {0}")]
    Direct3D(#[from] windows::core::Error),
}

/// A Direct3D object whose device allows concurrent access.
#[derive(Clone)]
pub struct SharedObject<T>(T);

unsafe impl<T: Interface> Send for SharedObject<T> {}
unsafe impl<T: Interface> Sync for SharedObject<T> {}

/// A device that allows concurrent access.
///
/// A call through `Deref` goes through the device's vtable, so through our hooks and those of other
/// add-ons, which are for the game's thread. The draw thread calls [`methods`](Self::methods),
/// Direct3D's own.
#[derive(Clone)]
pub struct SharedDevice {
    device: SharedObject<IDirect3DDevice9>,
    /// Lives as long as the device.
    methods: *const IDirect3DDevice9_Vtbl,
    window: HWND,
}

unsafe impl Send for SharedDevice {}
unsafe impl Sync for SharedDevice {}

impl SharedDevice {
    pub fn new(device: IDirect3DDevice9) -> Result<Self, DeviceError> {
        let mut parameters = D3DDEVICE_CREATION_PARAMETERS::default();
        unsafe { device.GetCreationParameters(&mut parameters) }?;
        if parameters.BehaviorFlags & D3DCREATE_MULTITHREADED as u32 == 0 {
            return Err(DeviceError::SingleThreaded);
        }
        Ok(Self {
            methods: Interface::vtable(&device),
            device: SharedObject(device),
            window: parameters.hFocusWindow,
        })
    }

    /// Replaces the methods that the draw thread calls, which are otherwise those of the device's
    /// vtable.
    pub(crate) fn with_methods(self, methods: &'static IDirect3DDevice9_Vtbl) -> Self {
        Self { methods, ..self }
    }

    #[inline]
    pub(crate) fn methods(&self) -> &IDirect3DDevice9_Vtbl {
        unsafe { &*self.methods }
    }

    /// Returns the focus window of the device.
    pub(crate) fn window(&self) -> HWND {
        self.window
    }

    /// Returns how the swap chain presents. Asks through the device's vtable, which ends a running
    /// draw loop unless the call is ours.
    pub(crate) fn present_parameters(&self) -> windows::core::Result<D3DPRESENT_PARAMETERS> {
        let mut parameters = D3DPRESENT_PARAMETERS::default();
        unsafe { self.GetSwapChain(0)?.GetPresentParameters(&mut parameters) }?;
        Ok(parameters)
    }

    /// Calls one of [`methods`](Self::methods) that gives out an object, such as a getter, and
    /// returns the object, if any.
    pub(crate) fn get_object(
        &self,
        call: impl FnOnce(&IDirect3DDevice9_Vtbl, *mut c_void, *mut *mut c_void) -> HRESULT,
    ) -> windows::core::Result<Option<IUnknown>> {
        /// `D3DERR_NOTFOUND` is missing from the `windows` bindings.
        const NOT_FOUND: HRESULT = HRESULT(0x8876_0866_u32 as i32);
        let mut object = null_mut();
        let result = call(self.methods(), self.as_raw(), &mut object);
        if result != NOT_FOUND {
            result.ok()?;
        }
        Ok((!object.is_null()).then(|| unsafe { IUnknown::from_raw(object) }))
    }

    /// Wraps an object that belongs to this device, so that other threads may use it too.
    pub(crate) fn share<T: Interface>(&self, object: T) -> SharedObject<T> {
        SharedObject(object)
    }
}

impl SharedObject<IUnknown> {
    /// Returns another reference to the object, and how many it has now.
    pub(crate) fn clone_and_count(&self) -> (Self, u32) {
        let object = self.0.as_raw();
        let count = unsafe { (Interface::vtable(&self.0).AddRef)(object) };
        (Self(unsafe { IUnknown::from_raw(object) }), count)
    }
}

impl Deref for SharedDevice {
    type Target = IDirect3DDevice9;

    fn deref(&self) -> &IDirect3DDevice9 {
        &self.device
    }
}

impl<T> Deref for SharedObject<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}
