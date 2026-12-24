use super::*;
use crate::testing::OffscreenDevice;
use p101_hooks::HookError;
use windows::{
    Win32::{Foundation::S_OK, System::Memory::*},
    core::w,
};

/// Makes a device beside that of the test, as an overlay does.
pub fn second_device() -> OffscreenDevice {
    let direct3d = OffscreenDevice::create_direct3d();
    let behavior = D3DCREATE_HARDWARE_VERTEXPROCESSING | D3DCREATE_MULTITHREADED;
    let parameters = D3DPRESENT_PARAMETERS {
        BackBufferWidth: 1,
        BackBufferHeight: 1,
        SwapEffect: D3DSWAPEFFECT_DISCARD,
        ..Default::default()
    };
    OffscreenDevice::new(&direct3d, w!("STATIC"), behavior as u32, parameters)
}

/// An overlay's thread may also call a method of ours for its own device, if it has saved one.
#[test]
fn overlay_thread_uses_own_objects() {
    let game = TestGame::running();
    let device = &game.device.device;
    let own_buffer = device.share(TestGame::create_vertex_buffer(&game.device));
    let write_buffer = || own_buffer.write(0, 0, &[0; 4]).unwrap();
    let get_render_state = Interface::vtable(&**device).GetRenderState;
    thread::scope(|threads| {
        threads.spawn(write_buffer);
        threads.spawn(|| {
            let (overlay, mut value) = (second_device(), 0);
            let device = overlay.device.as_raw();
            unsafe { get_render_state(device, D3DRS_ZENABLE, &mut value) }.unwrap();
        });
    });
    assert!(DrawLoop::is_running());

    unsafe { device.SetStreamSource(0, &*own_buffer, 0, 4) }.unwrap();
    thread::scope(|threads| threads.spawn(write_buffer).join().unwrap());
    assert!(!DrawLoop::is_running());
}

/// The back buffers of all devices have the same class, so our hook is called for each of them.
#[test]
fn describes_each_back_buffer() {
    let (game, overlay) = (TestGame::new(), second_device());
    let back_buffers = [&*game.device.device, &overlay.device]
        .map(|device| unsafe { device.GetBackBuffer(0, 0, D3DBACKBUFFER_TYPE_MONO) }.unwrap());
    game.start_loop().unwrap();
    let sizes = back_buffers.map(|surface| {
        let mut desc = D3DSURFACE_DESC::default();
        unsafe { surface.GetDesc(&mut desc) }.unwrap();
        [desc.Width, desc.Height]
    });
    assert_eq!(sizes, [[TestDevice::SIZE; 2], [1; 2]]);
    assert!(DrawLoop::is_running());
}

/// An add-on that has saved one of our methods may still call it for such a device.
#[test]
fn leaves_device_with_other_methods_alone() {
    let game = TestGame::new();
    let second = second_device();
    let device = &second.device;
    let own_vtable: *const IDirect3DDevice9_Vtbl = Interface::vtable(&**device);
    let installed = unsafe {
        let methods = own_vtable.cast_mut();
        let vertex_shader = (*methods).SetVertexShader;
        let pixel_shader = (&raw mut (*methods).SetPixelShader).replace(vertex_shader);
        let installed = DeviceVtable::install(device);
        (*methods).SetPixelShader = pixel_shader;
        installed
    };
    assert!(matches!(
        installed,
        Err(HookError::ForeignFunction { index: 107, .. })
    ));
    assert!(ptr::eq(Interface::vtable(&**device), own_vtable));
    let test = Interface::vtable(&*game.device.device).TestCooperativeLevel;
    assert_eq!(unsafe { test(device.as_raw()) }, S_OK);
}

/// The vtable of another program's device may end after the public methods. Here nothing can be read
/// behind it.
#[test]
fn foreign_vtable_is_read_no_further() {
    const PAGE: usize = 4096;
    TestProcess::run(|| unsafe {
        let second = second_device();
        let device = &second.device;
        let pages = VirtualAlloc(None, 2 * PAGE, MEM_RESERVE, PAGE_NOACCESS);
        VirtualAlloc(Some(pages), PAGE, MEM_COMMIT, PAGE_READWRITE);
        let foreign: *mut IDirect3DDevice9_Vtbl = pages.byte_add(PAGE).cast();
        let foreign = foreign.sub(1);
        let vtable: *mut *const IDirect3DDevice9_Vtbl = device.as_raw().cast();
        let own = vtable.replace(foreign);
        foreign.write(own.read());
        (*foreign).Present = add_on::paint_and_present;
        let installed = DeviceVtable::install(device);
        assert!(ptr::eq(vtable.replace(own), foreign));
        assert!(matches!(
            installed,
            Err(HookError::ForeignFunction { index: 17, .. })
        ));
    });
}
