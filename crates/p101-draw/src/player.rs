use crate::{
    SharedDevice,
    buffer::Buffer,
    commands::{Command, DeviceState},
    saved_state::SavedState,
};
use hashbrown::HashSet;
use std::{
    ptr::{from_ref, null},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::E_POINTER, Graphics::Direct3D9::*},
    core::{Error, Interface, Result},
};

/// Plays calls on the device and logs each error of a call once.
pub struct CommandPlayer {
    device: SharedDevice,
    failure_count: u32,
    last_failure: Option<Instant>,
    logged_failures: HashSet<(&'static str, Error)>,
}

impl CommandPlayer {
    pub fn new(device: SharedDevice) -> Self {
        Self {
            device,
            failure_count: 0,
            last_failure: None,
            logged_failures: HashSet::new(),
        }
    }

    pub fn failure_count(&self) -> u32 {
        self.failure_count
    }

    /// Returns whether a call has failed within the last second.
    pub fn has_failed_recently(&self) -> bool {
        self.last_failure
            .is_some_and(|failure| failure.elapsed() < Duration::from_secs(1))
    }

    #[inline]
    pub fn play(&mut self, command: &Command<'_>) {
        if let Err(error) = self.device.play(command) {
            self.record_failure(command.name(), error);
        }
    }

    #[cold]
    fn record_failure(&mut self, name: &'static str, error: Error) {
        self.failure_count += 1;
        self.last_failure = Some(Instant::now());
        if p101_hooks::Log::DETAILED && self.logged_failures.insert((name, error.clone())) {
            tracing::warn!("draw thread: {name} failed: {error}");
        }
    }

    /// Gives the device all settings of `state`, whatever it has now.
    pub fn set_state(&mut self, state: &DeviceState) {
        if let Err(error) = self.device.set_state(state) {
            self.record_failure("restoring the settings", error);
        }
    }
}

/// Returns the address of a command's value as Direct3D's type for it, which has the same fields.
fn as_direct3d<T, D>(value: *const T) -> *const D {
    const { assert!(size_of::<T>() == size_of::<D>()) };
    value.cast()
}

impl SharedDevice {
    /// Makes the call of a command, or writes into its buffer.
    #[inline]
    pub fn play(&self, command: &Command<'_>) -> Result<()> {
        let (methods, device) = (self.methods(), self.as_raw());
        let result = unsafe {
            match command {
                Command::SetStreamSource(set) => {
                    let (buffer, stream) = ({ set.buffer }.raw(), set.stream);
                    let (offset, stride) = (set.offset, set.stride);
                    (methods.SetStreamSource)(device, stream, buffer, offset, stride)
                }
                Command::SetStreamSourceFreq(set) => {
                    (methods.SetStreamSourceFreq)(device, set.stream, set.setting)
                }
                Command::SetIndices(set) => (methods.SetIndices)(device, { set.buffer }.raw()),
                Command::SetRenderState(set) => {
                    let state = D3DRENDERSTATETYPE(set.state as i32);
                    (methods.SetRenderState)(device, state, set.value)
                }
                Command::SetVertexShaderConstantF(set, values) => {
                    let (data, count) = (values.as_ptr().cast(), values.len() as u32);
                    (methods.SetVertexShaderConstantF)(device, set.start, data, count)
                }
                Command::SetPixelShaderConstantF(set, values) => {
                    let (data, count) = (values.as_ptr().cast(), values.len() as u32);
                    (methods.SetPixelShaderConstantF)(device, set.start, data, count)
                }
                Command::DrawIndexedPrimitive(draw) => (methods.DrawIndexedPrimitive)(
                    device,
                    D3DPRIMITIVETYPE(draw.primitive_type as i32),
                    draw.base_vertex,
                    draw.min_vertex,
                    draw.vertex_count,
                    draw.start_index,
                    draw.primitive_count,
                ),
                Command::DrawPrimitive(draw) => (methods.DrawPrimitive)(
                    device,
                    D3DPRIMITIVETYPE(draw.primitive_type as i32),
                    draw.start_vertex,
                    draw.primitive_count,
                ),
                Command::SetTexture(set) => {
                    (methods.SetTexture)(device, set.stage, { set.texture }.raw())
                }
                Command::SetTextureStageState(set) => {
                    let state = D3DTEXTURESTAGESTATETYPE(set.state as i32);
                    (methods.SetTextureStageState)(device, set.stage, state, set.value)
                }
                Command::SetSamplerState(set) => {
                    let state = D3DSAMPLERSTATETYPE(set.state as i32);
                    (methods.SetSamplerState)(device, set.sampler, state, set.value)
                }
                Command::SetTransform(set) => {
                    let state = D3DTRANSFORMSTATETYPE(set.state as i32);
                    (methods.SetTransform)(device, state, as_direct3d(&raw const set.matrix))
                }
                Command::SetMaterial(set) => {
                    (methods.SetMaterial)(device, as_direct3d(&raw const set.material))
                }
                Command::SetLight(set) => {
                    (methods.SetLight)(device, set.index, as_direct3d(&raw const set.light))
                }
                Command::LightEnable(set) => {
                    let enable = (set.enable != 0).into();
                    (methods.LightEnable)(device, set.index, enable)
                }
                Command::SetVertexDeclaration(set) => {
                    (methods.SetVertexDeclaration)(device, { set.declaration }.raw())
                }
                Command::SetFVF(set) => (methods.SetFVF)(device, set.fvf),
                Command::SetVertexShader(set) => {
                    (methods.SetVertexShader)(device, { set.shader }.raw())
                }
                Command::SetPixelShader(set) => {
                    (methods.SetPixelShader)(device, { set.shader }.raw())
                }
                Command::SetViewport(set) => {
                    (methods.SetViewport)(device, as_direct3d(from_ref(*set)))
                }
                Command::SetScissorRect(set) => {
                    (methods.SetScissorRect)(device, as_direct3d(&raw const set.rect))
                }
                Command::BeginScene(_) => (methods.BeginScene)(device),
                Command::EndScene(_) => (methods.EndScene)(device),
                Command::Clear(clear, rects) => (methods.Clear)(
                    device,
                    rects.len() as u32,
                    if rects.is_empty() {
                        null()
                    } else {
                        rects.as_ptr().cast()
                    },
                    clear.flags,
                    clear.color,
                    clear.z,
                    clear.stencil,
                ),
                Command::VertexData(data, bytes) => {
                    let buffer = { data.buffer }.raw();
                    let buffer = IDirect3DVertexBuffer9::from_raw_borrowed(&buffer);
                    let buffer = buffer.ok_or(E_POINTER)?;
                    return buffer.write(data.offset, data.flags, bytes);
                }
                Command::IndexData(data, bytes) => {
                    let buffer = { data.buffer }.raw();
                    let buffer = IDirect3DIndexBuffer9::from_raw_borrowed(&buffer);
                    let buffer = buffer.ok_or(E_POINTER)?;
                    return buffer.write(data.offset, data.flags, bytes);
                }
            }
        };
        result.ok()
    }

    /// Reads the device's settings, and sets what differs from `state`. Sets nothing if they cannot
    /// be read. Goes on after a setting that fails, and returns the first error.
    pub(crate) fn set_state(&self, state: &DeviceState) -> Result<()> {
        let mut current = SavedState::read::<Error>(self)?;
        let mut result = Ok(());
        current.state.change_to(state, |command| {
            let played = self.play(&command);
            if result.is_ok() {
                result = played;
            }
        });
        result
    }
}
