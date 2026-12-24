//! The methods that do more than hand their call on to Direct3D. The running loop records or answers
//! most of them. Each asks of its caller what Direct3D's method of that name does.
#![expect(non_snake_case, reason = "the methods have the names of Direct3D")]

use super::{
    arguments::Argument,
    device_creation::without_vsync,
    device_vtable::DeviceVtable,
    state_block::{SavedStateBlock, WrappedStateBlock},
};
use crate::{
    commands::*,
    draw_thread::{
        call_target::CallTarget,
        command_encoder::CommandEncoder,
        draw_loop::{DrawLoop, StopReason, Subject},
        loop_control::LoopControl,
    },
    present_counts,
};
use std::{ffi::c_void, slice, sync::atomic::Ordering::SeqCst};
use windows::{
    Win32::{
        Foundation::{E_POINTER, HWND, RECT, S_OK},
        Graphics::{Direct3D9::*, Gdi::RGNDATA},
    },
    core::{BOOL, HRESULT, IUnknown, Interface},
};
use windows_numerics::Matrix4x4;

/// Missing from the `windows` bindings.
pub const D3DERR_DEVICELOST: HRESULT = HRESULT(0x8876_0868_u32 as i32);

/// # Safety
/// The pointer must be null or readable as `count` values of `T`.
unsafe fn slice_or_empty<'a, T, U>(values: *const U, count: u32) -> &'a [T] {
    const { assert!(align_of::<T>() == 1 && size_of::<T>().is_multiple_of(size_of::<U>())) }
    if values.is_null() {
        return &[];
    }
    unsafe { slice::from_raw_parts(values.cast(), count as usize) }
}

/// Generates methods that write the command of their name into the command buffer. One whose arguments
/// are not the fields of the command has a closure that encodes it.
macro_rules! encoded_methods {
    ($($name:ident($($argument:ident: $type:ty),* $(,)?) $(=> $encode:expr)?;)+) => {$(
        pub(super) unsafe extern "system" fn $name(
            this: *mut c_void $(, $argument: $type)*
        ) -> HRESULT {
            DrawLoop::encode(
                this,
                stringify!($name),
                encoded_methods!(@encode $name($($argument),*) $($encode)?),
                || unsafe { (DeviceVtable::original().$name)(this $(, $argument)*) },
            )
        }
    )+};
    (@encode $name:ident $arguments:tt $encode:expr) => { $encode };
    (@encode $name:ident($($argument:ident),*)) => {
        |encoder: &mut CommandEncoder| {
            let command = $name { $($argument: unsafe { $argument.into_field(encoder) }?),* };
            encoder.encode(&Command::$name(&command))
        }
    };
}

encoded_methods! {
    SetStreamSource(stream: u32, buffer: *mut c_void, offset: u32, stride: u32);
    SetStreamSourceFreq(stream: u32, setting: u32);
    SetIndices(buffer: *mut c_void);
    SetVertexDeclaration(declaration: *mut c_void);
    SetFVF(fvf: u32);
    SetVertexShader(shader: *mut c_void);
    SetPixelShader(shader: *mut c_void);
    SetVertexShaderConstantF(start: u32, values: *const f32, count: u32) => |encoder| {
        let set = SetVertexShaderConstantF { start };
        let values = unsafe { slice_or_empty(values, count) };
        encoder.encode(&Command::SetVertexShaderConstantF(&set, values))
    };
    SetPixelShaderConstantF(start: u32, values: *const f32, count: u32) => |encoder| {
        let set = SetPixelShaderConstantF { start };
        let values = unsafe { slice_or_empty(values, count) };
        encoder.encode(&Command::SetPixelShaderConstantF(&set, values))
    };
    SetRenderState(state: D3DRENDERSTATETYPE, value: u32);
    SetTexture(stage: u32, texture: *mut c_void);
    SetTextureStageState(stage: u32, state: D3DTEXTURESTAGESTATETYPE, value: u32);
    SetSamplerState(sampler: u32, state: D3DSAMPLERSTATETYPE, value: u32);
    SetTransform(state: D3DTRANSFORMSTATETYPE, matrix: *const Matrix4x4);
    SetMaterial(material: *const D3DMATERIAL9);
    SetLight(index: u32, light: *const D3DLIGHT9);
    LightEnable(index: u32, enable: BOOL);
    SetViewport(viewport: *const D3DVIEWPORT9) => |encoder| {
        let viewport: SetViewport = unsafe { viewport.into_field(encoder) }?;
        encoder.encode(&Command::SetViewport(&viewport))
    };
    SetScissorRect(rect: *const RECT);
    BeginScene();
    EndScene();
    Clear(
        count: u32,
        rects: *const D3DRECT,
        flags: u32,
        color: u32,
        z: f32,
        stencil: u32,
    ) => |encoder| {
        let clear = Clear { flags, color, z, stencil };
        encoder.encode(&Command::Clear(&clear, unsafe { slice_or_empty(rects, count) }))
    };
    DrawPrimitive(primitive_type: D3DPRIMITIVETYPE, start_vertex: u32, primitive_count: u32);
    DrawIndexedPrimitive(
        primitive_type: D3DPRIMITIVETYPE,
        base_vertex: i32,
        min_vertex: u32,
        vertex_count: u32,
        start_index: u32,
        primitive_count: u32,
    );
}

/// Returns the viewport that the loop knows.
pub(super) unsafe extern "system" fn GetViewport(
    this: *mut c_void,
    viewport: *mut D3DVIEWPORT9,
) -> HRESULT {
    const { assert!(size_of::<SetViewport>() == size_of::<D3DVIEWPORT9>()) }
    let answer = |draw_loop: &mut DrawLoop| {
        if viewport.is_null() {
            return Err(StopReason::UnsupportedCall);
        }
        let place: *mut SetViewport = viewport.cast();
        unsafe { place.write(draw_loop.encoder.state.viewport) };
        Ok(S_OK)
    };
    let call_original = || unsafe { (DeviceVtable::original().GetViewport)(this, viewport) };
    DrawLoop::with_loop(Subject::Device(this), "GetViewport", answer, call_original)
}

/// Returns `S_OK` while the draw thread runs. It stops by itself when the device is lost, and then
/// Direct3D answers.
pub(super) unsafe extern "system" fn TestCooperativeLevel(this: *mut c_void) -> HRESULT {
    let test = |draw_loop: &mut DrawLoop| draw_loop.worker.ensure_running().map(|()| S_OK);
    let call_original = || unsafe { (DeviceVtable::original().TestCooperativeLevel)(this) };
    DrawLoop::with_loop(
        Subject::Device(this),
        "TestCooperativeLevel",
        test,
        call_original,
    )
}

/// Ends the loop and resets the device, in a window without vsync. A reset from a window message that
/// comes while the thread waits for the draw thread is refused as "device lost".
pub(super) unsafe extern "system" fn Reset(
    this: *mut c_void,
    parameters: *mut D3DPRESENT_PARAMETERS,
) -> HRESULT {
    if CallTarget::current() == CallTarget::Direct3DWithoutReset {
        return D3DERR_DEVICELOST;
    }
    DrawLoop::stop_and_call_original(this, "Reset", || unsafe {
        let reset = || (DeviceVtable::original().Reset)(this, parameters);
        match DeviceVtable::game_device(&this) {
            Some(_) => without_vsync("reset", parameters, reset),
            None => reset(),
        }
    })
}

/// In a loop, hands the frame's command buffer to the draw thread. Without one, presents as the game
/// asked, and then a loop may start. The device needs our methods for that, which another program may
/// have taken out inside Direct3D's `Present`.
pub(super) unsafe extern "system" fn Present(
    this: *mut c_void,
    source: *const RECT,
    destination: *const RECT,
    window: HWND,
    dirty: *const RGNDATA,
) -> HRESULT {
    let is_full_present =
        source.is_null() && destination.is_null() && window.is_invalid() && dirty.is_null();
    let submit = |draw_loop: &mut DrawLoop| {
        if !is_full_present {
            return Err(StopReason::PartialPresent);
        }
        draw_loop.submit_frame().map(|()| S_OK)
    };
    let call_original = || {
        let result =
            unsafe { (DeviceVtable::original().Present)(this, source, destination, window, dirty) };
        if result.is_ok() && unsafe { DeviceVtable::game_device(&this) }.is_some() {
            present_counts::BY_GAME.fetch_add(1, SeqCst);
        }
        result
    };
    let result = DrawLoop::with_loop(Subject::Device(this), "Present", submit, call_original);
    if result.is_ok()
        && CallTarget::current() == CallTarget::Loop
        && let Some(device) = unsafe { DeviceVtable::game_device(&this) }
    {
        LoopControl::on_present(device);
    }
    result
}

/// Returns the bytes of the elements without the last one, which only marks the end.
///
/// # Safety
/// The elements must be readable up to one like `D3DDECL_END`.
unsafe fn elements_before_end<'a>(elements: *const D3DVERTEXELEMENT9) -> &'a [[u8; 8]] {
    const END: [u8; 2] = [0xFF, 0];
    let elements: *const [u8; 8] = elements.cast();
    let is_element = |&index: &usize| unsafe { elements.add(index).read() }[..2] != END;
    let count = (0..MAXD3DDECLLENGTH as usize).take_while(is_element);
    unsafe { slice::from_raw_parts(elements, count.count()) }
}

/// Asks Direct3D only for a declaration that the loop does not know yet, with the loop's lock held.
pub(super) unsafe extern "system" fn CreateVertexDeclaration(
    this: *mut c_void,
    elements: *const D3DVERTEXELEMENT9,
    declaration: *mut *mut c_void,
) -> HRESULT {
    let call_original = || unsafe {
        (DeviceVtable::original().CreateVertexDeclaration)(this, elements, declaration)
    };
    let find_or_create = |draw_loop: &mut DrawLoop| {
        if elements.is_null() || declaration.is_null() {
            return Ok(call_original());
        }
        let elements = unsafe { elements_before_end(elements) };
        let declarations = &mut draw_loop.encoder.declarations;
        if let Some(found) = declarations.get(elements) {
            unsafe { declaration.write(IUnknown::clone(found).into_raw()) };
            return Ok(S_OK);
        }
        let result = call_original();
        if result.is_ok()
            && let Some(created) = unsafe { IUnknown::from_raw_borrowed(&*declaration) }
        {
            let created = draw_loop.device.share(created.clone());
            declarations.insert(elements.to_vec(), created);
        }
        Ok(result)
    };
    DrawLoop::with_loop(
        Subject::Device(this),
        "CreateVertexDeclaration",
        find_or_create,
        call_original,
    )
}

/// Makes a state block of ours, because Direct3D could only save what the draw thread has set by now.
pub(super) unsafe extern "system" fn CreateStateBlock(
    this: *mut c_void,
    kind: D3DSTATEBLOCKTYPE,
    block: *mut *mut c_void,
) -> HRESULT {
    if block.is_null() {
        return E_POINTER;
    }
    let save = |draw_loop: &mut DrawLoop| {
        if kind != D3DSBT_ALL {
            return Err(StopReason::UnsupportedCall);
        }
        let state_block =
            SavedStateBlock::create(draw_loop.device.clone(), draw_loop.encoder.save());
        unsafe { block.write(state_block.into_raw()) };
        Ok(S_OK)
    };
    let call_original = || unsafe {
        let result = (DeviceVtable::original().CreateStateBlock)(this, kind, block);
        WrappedStateBlock::wrap(result, this, block)
    };
    DrawLoop::with_loop(
        Subject::Device(this),
        "CreateStateBlock",
        save,
        call_original,
    )
}

/// Ends the loop and the recording of a state block.
pub(super) unsafe extern "system" fn EndStateBlock(
    this: *mut c_void,
    block: *mut *mut c_void,
) -> HRESULT {
    DrawLoop::stop_and_call_original(this, "EndStateBlock", || unsafe {
        let result = (DeviceVtable::original().EndStateBlock)(this, block);
        WrappedStateBlock::wrap(result, this, block)
    })
}
