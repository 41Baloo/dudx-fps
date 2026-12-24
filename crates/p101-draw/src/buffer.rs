use std::{ffi::c_void, ptr::null_mut};
use windows::{
    Win32::{
        Foundation::E_POINTER,
        Graphics::Direct3D9::{
            D3DINDEXBUFFER_DESC, D3DVERTEXBUFFER_DESC, IDirect3DIndexBuffer9,
            IDirect3DVertexBuffer9,
        },
    },
    core::Result,
};

pub struct BufferDesc {
    pub length: u32,
    pub usage: u32,
}

/// What vertex and index buffers have in common. Offsets and lengths are in bytes, `flags` are
/// `D3DLOCK_…`.
pub trait Buffer {
    fn desc(&self) -> Result<BufferDesc>;

    /// Locks `length` bytes from `offset` on and returns their address. A `length` of zero stands for
    /// the rest of the buffer.
    fn lock(&self, offset: u32, length: u32, flags: u32) -> Result<*mut c_void>;

    fn unlock(&self) -> Result<()>;

    /// Copies the bytes into the buffer at `offset`. Does nothing if there are none.
    fn write(&self, offset: u32, flags: u32, bytes: &[u8]) -> Result<()>;
}

macro_rules! buffers {
    ($($interface:ident: $desc:ident;)+) => {$(
        impl Buffer for $interface {
            fn desc(&self) -> Result<BufferDesc> {
                let mut desc = $desc::default();
                unsafe { self.GetDesc(&mut desc) }?;
                Ok(BufferDesc {
                    length: desc.Size,
                    usage: desc.Usage,
                })
            }

            fn lock(&self, offset: u32, length: u32, flags: u32) -> Result<*mut c_void> {
                let mut start = null_mut();
                unsafe { self.Lock(offset, length, &mut start, flags) }?;
                if start.is_null() {
                    self.unlock()?;
                    return Err(E_POINTER.into());
                }
                Ok(start)
            }

            fn unlock(&self) -> Result<()> {
                unsafe { self.Unlock() }
            }

            fn write(&self, offset: u32, flags: u32, bytes: &[u8]) -> Result<()> {
                if bytes.is_empty() {
                    return Ok(());
                }
                let start = self.lock(offset, bytes.len().try_into()?, flags)?;
                let start = start.cast::<u8>();
                unsafe { start.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
                self.unlock()
            }
        }
    )+};
}

buffers! {
    IDirect3DVertexBuffer9: D3DVERTEXBUFFER_DESC;
    IDirect3DIndexBuffer9: D3DINDEXBUFFER_DESC;
}
