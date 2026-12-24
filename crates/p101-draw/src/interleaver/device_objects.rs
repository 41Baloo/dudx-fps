use crate::{commands::ObjectAddress, device::SharedObject};
use hashbrown::HashMap;
use std::{ffi::c_void, ptr::null_mut};
use windows::{
    Win32::Graphics::Direct3D9::{
        IDirect3DBaseTexture9, IDirect3DPixelShader9, IDirect3DVertexShader9,
    },
    core::{IUnknown, Interface, Result},
};

/// The objects that the game's calls name, with a reference to each. Those that our calls name are
/// in the plan renderer's resources.
#[derive(Default)]
pub struct DeviceObjects(HashMap<ObjectAddress, SharedObject<IUnknown>>);

impl DeviceObjects {
    /// Adds an object before a call names it.
    pub fn insert(&mut self, object: SharedObject<IUnknown>) {
        self.0.insert(ObjectAddress::of(&object), object);
    }

    /// Releases an object that no call names any more.
    pub fn remove(&mut self, object: ObjectAddress) {
        self.0.remove(&object);
    }

    /// Returns the texture at this address, or `None` if it is not a live texture that the game has
    /// named.
    pub fn texture_at(&self, address: u64) -> Option<IDirect3DBaseTexture9> {
        self.0.get(&(address as usize))?.cast().ok()
    }

    /// Returns the bytecode of a shader, or `None` if this is none or Direct3D does not give it.
    pub fn shader_code(&self, shader: ObjectAddress) -> Option<Vec<u8>> {
        let shader = self.0.get(&shader)?;
        if let Ok(shader) = shader.cast::<IDirect3DVertexShader9>() {
            return read_code(|to, size| unsafe { shader.GetFunction(to, size) });
        }
        let shader: IDirect3DPixelShader9 = shader.cast().ok()?;
        read_code(|to, size| unsafe { shader.GetFunction(to, size) })
    }
}

fn read_code(get_function: impl Fn(*mut c_void, *mut u32) -> Result<()>) -> Option<Vec<u8>> {
    let mut size = 0;
    get_function(null_mut(), &mut size).ok()?;
    let mut code = vec![0; size as usize];
    get_function(code.as_mut_ptr().cast(), &mut size).ok()?;
    Some(code)
}
