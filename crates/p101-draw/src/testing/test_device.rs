use super::{OffscreenDevice, Screenshot};
use crate::{
    buffer::Buffer,
    draw_thread::{CallTarget, GAME_WINDOW_CLASS},
};
use std::{
    ops::Deref,
    ptr::{null, null_mut},
    sync::{Mutex, MutexGuard, PoisonError},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Direct3D9::*,
        UI::WindowsAndMessaging::{DefWindowProcW, RegisterClassW, WNDCLASSW},
    },
    core::{HSTRING, PCWSTR},
};
use zerocopy::IntoBytes;

static DEVICE_LOCK: Mutex<()> = Mutex::new(());

/// A device like the game's for tests. Only one exists at a time, because the draw thread hooks
/// buffers across devices.
pub struct TestDevice {
    offscreen: OffscreenDevice,
    _lock: MutexGuard<'static, ()>,
}

impl Deref for TestDevice {
    type Target = OffscreenDevice;

    fn deref(&self) -> &OffscreenDevice {
        &self.offscreen
    }
}

impl TestDevice {
    pub const SIZE: u32 = 64;

    #[cfg(test)]
    pub(crate) fn new() -> Self {
        let direct3d = OffscreenDevice::create_direct3d();
        Self::for_game(
            &direct3d,
            D3DMULTISAMPLE_NONE,
            D3DPRESENT_INTERVAL_IMMEDIATE,
        )
    }

    /// Reads the settings of a device, but keeps none of the objects that they bind.
    #[cfg(test)]
    pub(crate) fn read_state(device: &crate::SharedDevice) -> Box<crate::commands::DeviceState> {
        let saved = crate::saved_state::SavedState::read::<windows::core::Error>(device);
        saved.unwrap().state
    }

    /// Makes a device as the game does, in a window of the game's class.
    pub fn for_game(
        direct3d: &IDirect3D9,
        samples: D3DMULTISAMPLE_TYPE,
        present_interval: i32,
    ) -> Self {
        let lock = DEVICE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let class = Self::register_game_class();
        let behavior =
            D3DCREATE_HARDWARE_VERTEXPROCESSING | D3DCREATE_PUREDEVICE | D3DCREATE_MULTITHREADED;
        let parameters = D3DPRESENT_PARAMETERS {
            BackBufferWidth: Self::SIZE,
            BackBufferHeight: Self::SIZE,
            BackBufferFormat: D3DFMT_X8R8G8B8,
            BackBufferCount: 1,
            MultiSampleType: samples,
            SwapEffect: D3DSWAPEFFECT_DISCARD,
            EnableAutoDepthStencil: true.into(),
            AutoDepthStencilFormat: D3DFMT_D24S8,
            PresentationInterval: present_interval as u32,
            ..Default::default()
        };
        let class = PCWSTR(class.as_ptr());
        let offscreen = OffscreenDevice::new(direct3d, class, behavior as u32, parameters);
        Self {
            offscreen,
            _lock: lock,
        }
    }

    fn register_game_class() -> HSTRING {
        unsafe extern "system" fn window_proc(
            window: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        let name = HSTRING::from(GAME_WINDOW_CLASS);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        unsafe { RegisterClassW(&class) };
        name
    }

    pub fn parameters(&self) -> D3DPRESENT_PARAMETERS {
        let ask = || self.device.present_parameters();
        CallTarget::run_direct(ask).unwrap()
    }

    pub fn create_vertex_buffer(
        &self,
        length: usize,
        usage: i32,
        pool: D3DPOOL,
    ) -> IDirect3DVertexBuffer9 {
        let (length, usage, mut buffer) = (length as u32, usage as u32, None);
        let device = &self.device;
        unsafe { device.CreateVertexBuffer(length, usage, 0, pool, &mut buffer, null_mut()) }
            .unwrap();
        buffer.unwrap()
    }

    pub fn create_index_buffer(&self, indices: &[u16]) -> IDirect3DIndexBuffer9 {
        let bytes = indices.as_bytes();
        let (length, format, pool) = (bytes.len() as u32, D3DFMT_INDEX16, D3DPOOL_MANAGED);
        let mut buffer = None;
        unsafe {
            self.device
                .CreateIndexBuffer(length, 0, format, pool, &mut buffer, null_mut())
        }
        .unwrap();
        let buffer = buffer.unwrap();
        buffer.write(0, 0, bytes).unwrap();
        buffer
    }

    /// Takes the offset, type, usage and usage index of each element.
    pub fn create_vertex_declaration(
        &self,
        elements: &[(u16, D3DDECLTYPE, D3DDECLUSAGE, u8)],
    ) -> IDirect3DVertexDeclaration9 {
        let element =
            |&(offset, kind, usage, index): &(_, D3DDECLTYPE, D3DDECLUSAGE, _)| D3DVERTEXELEMENT9 {
                Offset: offset,
                Type: kind.0 as u8,
                Usage: usage.0 as u8,
                UsageIndex: index,
                ..Default::default()
            };
        let end = D3DVERTEXELEMENT9 {
            Stream: 0xff,
            Type: D3DDECLTYPE_UNUSED.0 as u8,
            ..Default::default()
        };
        let elements: Vec<_> = elements.iter().map(element).chain([end]).collect();
        unsafe { self.device.CreateVertexDeclaration(elements.as_ptr()) }.unwrap()
    }

    /// Creates a solid-color texture.
    pub fn create_texture(
        device: &IDirect3DDevice9,
        [red, green, blue]: [u8; 3],
    ) -> IDirect3DTexture9 {
        let (format, pool, mut texture) = (D3DFMT_X8R8G8B8, D3DPOOL_MANAGED, None);
        unsafe { device.CreateTexture(1, 1, 1, 0, format, pool, &mut texture, null_mut()) }
            .unwrap();
        let texture = texture.unwrap();
        let mut locked = D3DLOCKED_RECT::default();
        unsafe {
            texture.LockRect(0, &mut locked, null(), 0).unwrap();
            locked.pBits.cast::<[u8; 4]>().write([blue, green, red, 0]);
            texture.UnlockRect(0).unwrap();
        }
        texture
    }

    pub fn reset(&self) {
        unsafe { self.device.Reset(&mut self.parameters()) }.unwrap();
    }

    /// Records an empty state block, which makes Direct3D restore its own device methods.
    pub fn record_state_block(&self) {
        unsafe {
            self.device.BeginStateBlock().unwrap();
            self.device.EndStateBlock().unwrap();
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
