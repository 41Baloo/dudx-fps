use crate::draw_thread::{call_target::CallTarget, draw_loop::DrawLoop};
use p101_hooks::{ComMethodHook, Game};
use std::{ffi::c_void, mem::offset_of};
use windows::{
    Win32::{
        Foundation::S_OK,
        Graphics::Direct3D9::{D3DSURFACE_DESC, IDirect3DSurface9, IDirect3DSurface9_Vtbl},
    },
    core::{HRESULT, Interface, Result},
};

type GetDesc = unsafe extern "system-unwind" fn(*mut c_void, *mut D3DSURFACE_DESC) -> HRESULT;

static GET_DESC: ComMethodHook<GetDesc, 1> =
    unsafe { ComMethodHook::new(offset_of!(IDirect3DSurface9_Vtbl, GetDesc), [get_desc]) };

/// The back buffer that a loop draws into. It stays the same until a `Reset`, which ends the loop.
///
/// The game's interface asks for its size several times a frame. Direct3D answers only when the draw
/// thread lets go of the device's lock, so the loop does it.
#[derive(Clone, Copy)]
pub struct BackBuffer {
    address: usize,
    desc: D3DSURFACE_DESC,
}

impl BackBuffer {
    /// Reads the description and hooks `GetDesc` for the class of the surface.
    pub fn new(surface: &IDirect3DSurface9) -> Result<Self> {
        let mut desc = D3DSURFACE_DESC::default();
        unsafe { surface.GetDesc(&mut desc) }?;
        if let Err(error) = unsafe { GET_DESC.install(surface.as_raw()) } {
            tracing::warn!("back buffer not hooked: {error}; the game waits longer for Direct3D");
        }
        let address = surface.as_raw().addr();
        Ok(Self { address, desc })
    }

    pub fn size(&self) -> [u32; 2] {
        [self.desc.Width, self.desc.Height]
    }
}

/// Describes the back buffer of the loop to the game's thread without Direct3D.
///
/// # Safety
/// As for the original.
unsafe extern "system-unwind" fn get_desc(
    surface: *mut c_void,
    desc: *mut D3DSURFACE_DESC,
) -> HRESULT {
    let of_loop = |game: Game<'_>| DrawLoop::try_with(game, |draw_loop| draw_loop.back_buffer);
    if !desc.is_null()
        && let Some(back_buffer) = Game::try_with(of_loop).flatten()
        && back_buffer.address == surface.addr()
    {
        unsafe { desc.write_unaligned(back_buffer.desc) };
        return S_OK;
    }
    CallTarget::run_direct(|| unsafe { GET_DESC.original::<0>()(surface, desc) })
}
