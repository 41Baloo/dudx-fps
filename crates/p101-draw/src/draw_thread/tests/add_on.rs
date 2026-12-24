use super::*;
use std::cell::RefCell;
use windows::Win32::Foundation::HANDLE;
use zerocopy::IntoBytes;

thread_local! {
    static ADD_ON: RefCell<Option<AddOn>> = const { RefCell::new(None) };
}

const ON_GAME_THREAD: &str = "the hook is for the game's thread";

/// Another add-on that hooks two methods after us and draws into the frame before `Present`. Its hooks are
/// for the game's thread only.
pub struct AddOn {
    /// The methods of the device before the add-on.
    methods: IDirect3DDevice9_Vtbl,
    vertices: IDirect3DVertexBuffer9,
    indices: IDirect3DIndexBuffer9,
}

/// A position in pixels and a color.
type ColoredVertex = [u32; 5];

pub unsafe extern "system" fn paint_and_present(
    device: *mut c_void,
    source: *const RECT,
    destination: *const RECT,
    window: HWND,
    dirty: *const RGNDATA,
) -> HRESULT {
    let present = ADD_ON.with_borrow(|add_on| {
        let add_on = add_on.as_ref().expect(ON_GAME_THREAD);
        let device = unsafe { IDirect3DDevice9::from_raw_borrowed(&device) };
        add_on.paint(device.unwrap()).unwrap();
        add_on.methods.Present
    });
    unsafe { present(device, source, destination, window, dirty) }
}

unsafe extern "system" fn create_vertex_buffer(
    device: *mut c_void,
    length: u32,
    usage: u32,
    fvf: u32,
    pool: D3DPOOL,
    buffer: *mut *mut c_void,
    shared_handle: *mut HANDLE,
) -> HRESULT {
    let create = ADD_ON.with_borrow(|add_on| {
        let add_on = add_on.as_ref().expect(ON_GAME_THREAD);
        add_on.methods.CreateVertexBuffer
    });
    unsafe { create(device, length, usage, fvf, pool, buffer, shared_handle) }
}

impl AddOn {
    pub const COLOR: [u8; 3] = [0x20, 0xA0, 0x60];

    pub fn load(test_device: &TestDevice) {
        let device = &test_device.device;
        let (usage, pool) = (D3DUSAGE_DYNAMIC | D3DUSAGE_WRITEONLY, D3DPOOL_DEFAULT);
        let vertex_bytes = size_of::<[ColoredVertex; 4]>();
        let vertices = test_device.create_vertex_buffer(vertex_bytes, usage, pool);
        let (length, format, mut indices) = (6 * 4, D3DFMT_INDEX32, None);
        let vtable: *const IDirect3DDevice9_Vtbl = Interface::vtable(&**device);
        let methods = unsafe {
            device
                .CreateIndexBuffer(length, usage as u32, format, pool, &mut indices, null_mut())
                .unwrap();
            let methods = vtable.read();
            (*vtable.cast_mut()).Present = paint_and_present;
            (*vtable.cast_mut()).CreateVertexBuffer = create_vertex_buffer;
            methods
        };
        ADD_ON.set(Some(Self {
            methods,
            vertices,
            indices: indices.unwrap(),
        }));
    }

    pub fn unload() {
        ADD_ON.take();
    }

    /// Draws a quad right of the game's strip in a scene of its own. The scissor rectangle leaves the
    /// upper half.
    fn paint(&self, device: &IDirect3DDevice9) -> windows::core::Result<()> {
        let [red, green, blue] = Self::COLOR;
        let color = u32::from_be_bytes([0xFF, red, green, blue]);
        let mut viewport = D3DVIEWPORT9::default();
        unsafe {
            device.BeginScene()?;
            device.GetViewport(&mut viewport)?;
            let state_block = device.CreateStateBlock(D3DSBT_ALL)?;

            device.SetVertexDeclaration(None)?;
            device.SetVertexShader(None)?;
            device.SetPixelShader(None)?;
            device.SetFVF(D3DFVF_XYZRHW | D3DFVF_DIFFUSE)?;
            device.SetTextureStageState(0, D3DTSS_COLOROP, D3DTOP_DISABLE.0 as u32)?;
            device.SetRenderState(D3DRS_SCISSORTESTENABLE, 1)?;
            device.SetScissorRect(&RECT {
                left: 0,
                top: 0,
                right: viewport.Width as i32,
                bottom: viewport.Height as i32 / 2,
            })?;
            device.SetStreamSource(0, &self.vertices, 0, size_of::<ColoredVertex>() as u32)?;
            device.SetIndices(&self.indices)?;

            let [width, height] = [viewport.Width, viewport.Height].map(|side| side as f32);
            let corner = |[x, y]: [f32; 2]| -> ColoredVertex {
                let [x, y, z, w] = [x * width, y * height, 0., 1.].map(f32::to_bits);
                [x, y, z, w, color]
            };
            let corners = [[0.5, 0.], [1., 0.], [0.5, 1.], [1., 1.]].map(corner);
            let discard = D3DLOCK_DISCARD as u32;
            self.vertices.write(0, discard, corners.as_bytes())?;
            let indices = [0_u32, 1, 2, 2, 1, 3];
            self.indices.write(0, discard, indices.as_bytes())?;
            device.DrawIndexedPrimitive(D3DPT_TRIANGLELIST, 0, 0, 4, 0, 2)?;

            state_block.Apply()?;
            device.EndScene()
        }
    }
}
