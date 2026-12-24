use super::*;
use crate::{
    commands::{Encode, ObjectAddress, SetRenderState, SetTexture},
    testing::TestDevice,
};
use std::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};
use windows::{
    Win32::{
        Foundation::E_FAIL,
        Graphics::Direct3D9::{
            D3DMATERIAL9, D3DRS_TEXTUREFACTOR, IDirect3DDevice9, IDirect3DDevice9_Vtbl,
        },
    },
    core::{HRESULT, Interface},
};

/// Returns the device with some of its methods changed.
fn change_methods(
    device: &SharedDevice,
    change: impl FnOnce(&mut IDirect3DDevice9_Vtbl),
) -> SharedDevice {
    let mut methods = unsafe { ptr::from_ref(device.methods()).read() };
    change(&mut methods);
    device.clone().with_methods(Box::leak(Box::new(methods)))
}

#[test]
fn sets_failed_setting_again() {
    static HAS_FAILED: AtomicBool = AtomicBool::new(false);
    unsafe extern "system" fn fail_once(
        device: *mut c_void,
        stage: u32,
        texture: *mut c_void,
    ) -> HRESULT {
        if !HAS_FAILED.swap(true, Relaxed) {
            return E_FAIL;
        }
        let device = unsafe { IDirect3DDevice9::from_raw_borrowed(&device) }.unwrap();
        unsafe { (Interface::vtable(device).SetTexture)(device.as_raw(), stage, texture) }
    }
    let test_device = TestDevice::new();
    let device = &test_device.device;
    let texture = TestDevice::create_texture(device, [255, 0, 0]);
    let failing = change_methods(device, |methods| methods.SetTexture = fail_once);
    let mut interleaver = Interleaver::new(failing, TestDevice::read_state(device));
    let set_texture = SetTexture {
        stage: 0,
        texture: ObjectAddress::of(&texture.clone().into()),
    };
    interleaver.play(&Command::SetTexture(&set_texture));
    interleaver.restore_game_state();
    let bound = unsafe { device.GetTexture(0) };
    assert_eq!(bound.unwrap().as_raw(), texture.as_raw());
}

#[test]
fn unreadable_device_gets_settings_of_skipped_frame() {
    unsafe extern "system" fn fail(_: *mut c_void, _: *mut D3DMATERIAL9) -> HRESULT {
        E_FAIL
    }
    let test_device = TestDevice::new();
    let device = &test_device.device;
    let unreadable = change_methods(device, |methods| methods.GetMaterial = fail);
    let mut interleaver = Interleaver::new(unreadable, TestDevice::read_state(device));
    let mut viewport = interleaver.game_state().viewport;
    viewport.width = 8;
    let set = SetRenderState {
        state: D3DRS_TEXTUREFACTOR.0 as u32,
        value: 5,
    };
    let mut skipped = Vec::new();
    set.write(&[], &mut skipped);
    viewport.write(&[], &mut skipped);
    interleaver.skip(CommandReader(&skipped));
    let state = interleaver.game_state().clone();
    assert_eq!(interleaver.finish(&state), 1);
    let state = TestDevice::read_state(device);
    assert!(state.viewport == viewport);
    assert!(state.draw_state.render_states[D3DRS_TEXTUREFACTOR.0 as usize] == set);
}
