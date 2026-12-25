use super::Screenshot;
use crate::SharedDevice;
use p101_hooks::SystemD3d9;
use std::{
    ptr::{null, null_mut},
    sync::{Mutex, MutexGuard, PoisonError},
};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::Direct3D9::*,
        UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP},
    },
    core::{Interface, w},
};

static DEVICE_LOCK: Mutex<()> = Mutex::new(());

/// A device like the game's in a hidden window. Only one exists at a time, because the draw thread hooks
/// buffers across devices.
pub struct TestDevice {
    pub device: SharedDevice,
    window: HWND,
    _lock: MutexGuard<'static, ()>,
}

impl Drop for TestDevice {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

impl TestDevice {
    const SIZE: u32 = 64;

    pub fn new() -> Self {
        const SIDE: i32 = TestDevice::SIZE as i32;
        let lock = DEVICE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let (adapter, kind, mut device) = (D3DADAPTER_DEFAULT, D3DDEVTYPE_HAL, None);
        let behavior =
            D3DCREATE_HARDWARE_VERTEXPROCESSING | D3DCREATE_PUREDEVICE | D3DCREATE_MULTITHREADED;
        let direct3d = (SystemD3d9::get().unwrap().create)(D3D_SDK_VERSION);
        assert!(!direct3d.is_null(), "Direct3D 9 does not start");
        let (style, class) = (WINDOW_EX_STYLE::default(), w!("STATIC"));
        let window = unsafe {
            let window = CreateWindowExW(
                style, class, None, WS_POPUP, 0, 0, SIDE, SIDE, None, None, None, None,
            )
            .unwrap();
            let mut parameters = Self::parameters(window);
            let direct3d = IDirect3D9::from_raw(direct3d);
            (direct3d.CreateDevice(
                adapter,
                kind,
                window,
                behavior as u32,
                &mut parameters,
                &mut device,
            ))
            .expect("these tests need a graphics card with Direct3D 9");
            window
        };
        Self {
            device: SharedDevice::new(device.unwrap()).unwrap(),
            window,
            _lock: lock,
        }
    }

    fn parameters(window: HWND) -> D3DPRESENT_PARAMETERS {
        D3DPRESENT_PARAMETERS {
            BackBufferWidth: Self::SIZE,
            BackBufferHeight: Self::SIZE,
            BackBufferFormat: D3DFMT_X8R8G8B8,
            BackBufferCount: 1,
            SwapEffect: D3DSWAPEFFECT_DISCARD,
            hDeviceWindow: window,
            Windowed: true.into(),
            EnableAutoDepthStencil: true.into(),
            AutoDepthStencilFormat: D3DFMT_D24S8,
            PresentationInterval: D3DPRESENT_INTERVAL_IMMEDIATE as u32,
            ..Default::default()
        }
    }

    pub fn reset(&self) -> windows::core::Result<()> {
        unsafe { self.device.Reset(&mut Self::parameters(self.window)) }
    }

    pub fn create_texture(
        device: &IDirect3DDevice9,
        [red, green, blue]: [u8; 3],
    ) -> IDirect3DTexture9 {
        let (format, pool, mut texture) = (D3DFMT_X8R8G8B8, D3DPOOL_MANAGED, None);
        let mut locked = D3DLOCKED_RECT::default();
        unsafe {
            (device.CreateTexture(1, 1, 1, 0, format, pool, &mut texture, null_mut())).unwrap();
            let texture = texture.unwrap();
            texture.LockRect(0, &mut locked, null(), 0).unwrap();
            locked.pBits.cast::<[u8; 4]>().write([blue, green, red, 0]);
            texture.UnlockRect(0).unwrap();
            texture
        }
    }

    pub fn clear(&self) {
        let flags = (D3DCLEAR_TARGET | D3DCLEAR_ZBUFFER | D3DCLEAR_STENCIL) as u32;
        unsafe { self.device.Clear(0, null(), flags, 0, 1.0, 0) }.unwrap();
    }

    pub fn take_screenshot(&self) -> Screenshot {
        Screenshot::read(&self.device)
    }
}
