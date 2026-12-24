use crate::SharedDevice;
use p101_hooks::SystemD3d9;
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::Direct3D9::*,
        UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP},
    },
    core::{Interface, PCWSTR},
};

/// A Direct3D device that draws into a hidden window, for tests.
pub struct OffscreenDevice {
    pub device: SharedDevice,
    pub window: HWND,
}

impl OffscreenDevice {
    /// Creates an object of the system's Direct3D.
    pub fn create_direct3d() -> IDirect3D9 {
        let direct3d = (SystemD3d9::get().unwrap().create)(D3D_SDK_VERSION);
        assert!(!direct3d.is_null());
        unsafe { IDirect3D9::from_raw(direct3d) }
    }

    /// Makes a window of this class, as large as the back buffer, and its device. `behavior_flags` must
    /// have `D3DCREATE_MULTITHREADED`.
    pub fn new(
        direct3d: &IDirect3D9,
        class: PCWSTR,
        behavior_flags: u32,
        parameters: D3DPRESENT_PARAMETERS,
    ) -> Self {
        let (style, title) = (WINDOW_EX_STYLE::default(), PCWSTR::null());
        let [width, height] =
            [parameters.BackBufferWidth, parameters.BackBufferHeight].map(|side| side as i32);
        let window = unsafe {
            CreateWindowExW(
                style, class, title, WS_POPUP, 0, 0, width, height, None, None, None, None,
            )
        }
        .unwrap();
        let mut parameters = D3DPRESENT_PARAMETERS {
            hDeviceWindow: window,
            Windowed: true.into(),
            ..parameters
        };
        let mut device = None;
        unsafe {
            direct3d.CreateDevice(
                D3DADAPTER_DEFAULT,
                D3DDEVTYPE_HAL,
                window,
                behavior_flags,
                &mut parameters,
                &mut device,
            )
        }
        .unwrap();
        Self {
            device: SharedDevice::new(device.unwrap()).unwrap(),
            window,
        }
    }
}

impl Drop for OffscreenDevice {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.window) };
    }
}
