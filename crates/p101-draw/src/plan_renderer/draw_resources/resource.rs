use crate::{
    SharedDevice,
    buffer::Buffer,
    commands::{ObjectAddress, ShaderStage},
    device::SharedObject,
};
use p101_mirror::plan::Shader;
use p101_scene::stream::VertexElement;
use std::{ffi::c_void, ptr::null_mut, sync::Arc};
use windows::{
    Win32::{Foundation::E_POINTER, Graphics::Direct3D9::*},
    core::{HRESULT, IUnknown, Interface, Result},
};

/// An object on the device that our calls name. Dropping the last clone releases it.
#[derive(Clone)]
pub struct Resource(Arc<SharedObject<IUnknown>>);

impl Resource {
    const WRITE_ONLY: u32 = D3DUSAGE_WRITEONLY as u32;

    /// Takes an object of this device.
    pub fn new(device: &SharedDevice, object: impl Into<IUnknown>) -> Self {
        Self(Arc::new(device.share(object.into())))
    }

    pub fn address(&self) -> ObjectAddress {
        ObjectAddress::of(&self.0)
    }

    /// Writes from the start of a buffer, and fails if it is not a `B`. `flags` are `D3DLOCK_…`.
    pub fn write<B: Interface + Buffer>(&self, flags: i32, bytes: &[u8]) -> Result<()> {
        self.0.cast::<B>()?.write(0, flags as u32, bytes)
    }

    pub fn is_last_clone(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }

    pub fn create_shader(
        device: &SharedDevice,
        shader_stage: ShaderStage,
        shader: &Shader,
    ) -> Result<Self> {
        let (words, _) = shader.code.bytes.as_chunks::<4>();
        let code: Vec<_> = words.iter().copied().map(u32::from_le_bytes).collect();
        Self::create(device, |methods, device, out| unsafe {
            match shader_stage {
                ShaderStage::Vertex => (methods.CreateVertexShader)(device, code.as_ptr(), out),
                ShaderStage::Pixel => (methods.CreatePixelShader)(device, code.as_ptr(), out),
            }
        })
    }

    pub fn create_declaration(device: &SharedDevice, elements: &[VertexElement]) -> Result<Self> {
        let end = D3DVERTEXELEMENT9 {
            Stream: 0xff,
            Type: D3DDECLTYPE_UNUSED.0 as u8,
            ..Default::default()
        };
        let elements = elements.iter().map(|element| D3DVERTEXELEMENT9 {
            Stream: element.stream.into(),
            Offset: element.offset,
            Type: element.format as u8,
            Usage: element.semantic as u8,
            UsageIndex: element.semantic_index,
            Method: D3DDECLMETHOD_DEFAULT.0 as u8,
        });
        let elements: Vec<_> = elements.chain([end]).collect();
        Self::create(device, |methods, device, out| unsafe {
            (methods.CreateVertexDeclaration)(device, elements.as_ptr(), out)
        })
    }

    /// Creates a write-only vertex buffer with these bytes in the default pool. `usage` are further
    /// `D3DUSAGE_…`.
    pub fn create_vertex_buffer(device: &SharedDevice, bytes: &[u8], usage: i32) -> Result<Self> {
        let (length, usage) = (bytes.len() as u32, Self::WRITE_ONLY | usage as u32);
        let (pool, shared) = (D3DPOOL_DEFAULT, null_mut());
        let buffer = Self::create(device, |methods, device, out| unsafe {
            (methods.CreateVertexBuffer)(device, length, usage, 0, pool, out, shared)
        })?;
        buffer.write::<IDirect3DVertexBuffer9>(0, bytes)?;
        Ok(buffer)
    }

    /// Creates a write-only buffer of 16-bit indices with these bytes in the default pool.
    pub fn create_index_buffer(device: &SharedDevice, bytes: &[u8]) -> Result<Self> {
        let (length, usage, format) = (bytes.len() as u32, Self::WRITE_ONLY, D3DFMT_INDEX16);
        let (pool, shared) = (D3DPOOL_DEFAULT, null_mut());
        let buffer = Self::create(device, |methods, device, out| unsafe {
            (methods.CreateIndexBuffer)(device, length, usage, format, pool, out, shared)
        })?;
        buffer.write::<IDirect3DIndexBuffer9>(0, bytes)?;
        Ok(buffer)
    }

    fn create(
        device: &SharedDevice,
        call: impl FnOnce(&IDirect3DDevice9_Vtbl, *mut c_void, *mut *mut c_void) -> HRESULT,
    ) -> Result<Self> {
        let object = device.get_object(call)?;
        Ok(Self::new(device, object.ok_or(E_POINTER)?))
    }
}
