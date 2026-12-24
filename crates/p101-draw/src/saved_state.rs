use crate::{
    SharedDevice,
    commands::{DeviceState, Light, ObjectAddress, SetLight, SetStreamSource, SetTexture},
    device::SharedObject,
};
use std::{ffi::c_void, ops::RangeInclusive, sync::Arc};
use windows::{
    Win32::Graphics::Direct3D9::*,
    core::{Error, HRESULT, IUnknown, Interface},
};
use zerocopy::{FromBytes, FromZeros};

type ObjectGetter = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;

/// Returns the place of a setting for a getter of Direct3D, which has a type of its own for it.
fn place_of<T: FromBytes, U>(setting: *mut T) -> *mut U {
    const { assert!(size_of::<T>() == size_of::<U>()) }
    setting.cast()
}

/// The device's settings at one moment, with the objects that they bind.
pub struct SavedState {
    pub state: Box<DeviceState>,
    pub objects: Vec<Arc<SharedObject<IUnknown>>>,
}

impl SavedState {
    const RENDER_STATES: [RangeInclusive<i32>; 16] = [
        D3DRS_ZENABLE.0..=D3DRS_SHADEMODE.0,
        D3DRS_ZWRITEENABLE.0..=D3DRS_LASTPIXEL.0,
        D3DRS_SRCBLEND.0..=D3DRS_DESTBLEND.0,
        D3DRS_CULLMODE.0..=D3DRS_SPECULARENABLE.0,
        D3DRS_FOGCOLOR.0..=D3DRS_FOGDENSITY.0,
        D3DRS_RANGEFOGENABLE.0..=D3DRS_RANGEFOGENABLE.0,
        D3DRS_STENCILENABLE.0..=D3DRS_TEXTUREFACTOR.0,
        D3DRS_WRAP0.0..=D3DRS_LIGHTING.0,
        D3DRS_AMBIENT.0..=D3DRS_NORMALIZENORMALS.0,
        D3DRS_DIFFUSEMATERIALSOURCE.0..=D3DRS_EMISSIVEMATERIALSOURCE.0,
        D3DRS_VERTEXBLEND.0..=D3DRS_CLIPPLANEENABLE.0,
        D3DRS_POINTSIZE.0..=D3DRS_PATCHEDGESTYLE.0,
        D3DRS_DEBUGMONITORTOKEN.0..=D3DRS_COLORWRITEENABLE.0,
        D3DRS_TWEENFACTOR.0..=D3DRS_ANTIALIASEDLINEENABLE.0,
        D3DRS_MINTESSELLATIONLEVEL.0..=D3DRS_DEPTHBIAS.0,
        D3DRS_WRAP8.0..=D3DRS_BLENDOPALPHA.0,
    ];
    const TEXTURE_STAGE_STATES: [RangeInclusive<i32>; 4] = [
        D3DTSS_COLOROP.0..=D3DTSS_TEXCOORDINDEX.0,
        D3DTSS_BUMPENVLSCALE.0..=D3DTSS_TEXTURETRANSFORMFLAGS.0,
        D3DTSS_COLORARG0.0..=D3DTSS_RESULTARG.0,
        D3DTSS_CONSTANT.0..=D3DTSS_CONSTANT.0,
    ];
    /// `D3DTS_WORLD` is missing from the `windows` bindings.
    const WORLD: D3DTRANSFORMSTATETYPE = D3DTRANSFORMSTATETYPE(256);
    const TRANSFORMS: [RangeInclusive<i32>; 3] = [
        D3DTS_VIEW.0..=D3DTS_PROJECTION.0,
        D3DTS_TEXTURE0.0..=D3DTS_TEXTURE7.0,
        Self::WORLD.0..=Self::WORLD.0,
    ];

    /// Reads all settings from the device. An `EncodeError` names the getter that failed.
    pub fn read<E: From<Error>>(device: &SharedDevice) -> Result<Self, E> {
        let mut saved = Self {
            state: DeviceState::zeroed(),
            objects: Vec::new(),
        };
        saved.read_values::<E>(device)?;
        saved.read_objects::<E>(device)?;
        Ok(saved)
    }

    /// Reads all settings but the bound objects.
    fn read_values<E: From<Error>>(&mut self, device: &SharedDevice) -> Result<(), E> {
        let (methods, device) = (device.methods(), device.as_raw());
        let settings = &mut *self.state;
        let draw_state = &mut settings.draw_state;
        for state in Self::RENDER_STATES.into_iter().flatten() {
            let slot = &mut draw_state.render_states[state as usize];
            slot.state = state as u32;
            let (kind, value) = (D3DRENDERSTATETYPE(state), place_of(&raw mut slot.value));
            unsafe { (methods.GetRenderState)(device, kind, value) }.ok()?;
        }
        for (stage, slots) in (0..).zip(&mut settings.texture_stage_states) {
            for state in Self::TEXTURE_STAGE_STATES.into_iter().flatten() {
                let slot = &mut slots[state as usize];
                (slot.stage, slot.state) = (stage, state as u32);
                let (kind, value) = (
                    D3DTEXTURESTAGESTATETYPE(state),
                    place_of(&raw mut slot.value),
                );
                unsafe { (methods.GetTextureStageState)(device, stage, kind, value) }.ok()?;
            }
        }
        for (sampler, slots) in (0..).zip(&mut draw_state.sampler_states) {
            for (state, slot) in (0..).zip(slots).skip(1) {
                (slot.sampler, slot.state) = (sampler, state);
                let kind = D3DSAMPLERSTATETYPE(state as i32);
                let value = place_of(&raw mut slot.value);
                unsafe { (methods.GetSamplerState)(device, sampler, kind, value) }.ok()?;
            }
        }
        for state in Self::TRANSFORMS.into_iter().flatten() {
            let slot = &mut settings.transforms[state as usize];
            slot.state = state as u32;
            let (kind, matrix) = (D3DTRANSFORMSTATETYPE(state), place_of(&raw mut slot.matrix));
            unsafe { (methods.GetTransform)(device, kind, matrix) }.ok()?;
        }
        for (index, (set_light, light_enable)) in
            (0..).zip(settings.lights.iter_mut().zip(&mut settings.light_enables))
        {
            light_enable.index = index;
            *set_light = SetLight {
                index,
                light: Self::default_light(),
            };
            let light = place_of(&raw mut set_light.light);
            let enable = place_of(&raw mut light_enable.enable);
            if unsafe { (methods.GetLight)(device, index, light) }.is_ok() {
                unsafe { (methods.GetLightEnable)(device, index, enable) }.ok()?;
            }
        }
        let viewport = place_of(&raw mut settings.viewport);
        unsafe { (methods.GetViewport)(device, viewport) }.ok()?;
        let scissor = place_of(&raw mut settings.scissor);
        unsafe { (methods.GetScissorRect)(device, scissor) }.ok()?;
        let material = place_of(&raw mut settings.material);
        unsafe { (methods.GetMaterial)(device, material) }.ok()?;
        let constants = &mut draw_state.vertex_shader_constants;
        let (values, count) = (constants.as_mut_ptr().cast(), constants.len() as u32);
        unsafe { (methods.GetVertexShaderConstantF)(device, 0, values, count) }.ok()?;
        let constants = &mut draw_state.pixel_shader_constants;
        let (values, count) = (constants.as_mut_ptr().cast(), constants.len() as u32);
        unsafe { (methods.GetPixelShaderConstantF)(device, 0, values, count) }.ok()?;
        Ok(())
    }

    /// Returns what Direct3D uses for a light that is enabled but not set.
    fn default_light() -> Light {
        Light {
            kind: D3DLIGHT_DIRECTIONAL.0 as u32,
            diffuse: [1., 1., 1., 0.],
            direction: [0., 0., 1.],
            ..Light::new_zeroed()
        }
    }

    fn read_objects<E: From<Error>>(&mut self, device: &SharedDevice) -> Result<(), E> {
        let Self { state, objects } = self;
        let draw_state = &mut state.draw_state;
        let mut keep = |object: Option<IUnknown>| {
            let address = object
                .as_ref()
                .map_or(ObjectAddress::NONE, ObjectAddress::of);
            objects.extend(object.map(|object| Arc::new(device.share(object))));
            address
        };
        for (stage, slot) in (0..).zip(&mut draw_state.textures) {
            let texture = device.get_object(|methods, device, texture| unsafe {
                (methods.GetTexture)(device, stage, texture)
            })?;
            *slot = SetTexture {
                stage,
                texture: keep(texture),
            };
        }
        let streams = draw_state.vertex_streams.iter_mut();
        for (stream, (slot, frequency)) in
            (0..).zip(streams.zip(&mut draw_state.stream_frequencies))
        {
            let (mut offset, mut stride) = (0, 0);
            let buffer = device.get_object(|methods, device, buffer| unsafe {
                (methods.GetStreamSource)(device, stream, buffer, &mut offset, &mut stride)
            })?;
            *slot = SetStreamSource {
                stream,
                buffer: keep(buffer),
                offset,
                stride,
            };
            frequency.stream = stream;
            let setting = place_of(&raw mut frequency.setting);
            unsafe { (device.methods().GetStreamSourceFreq)(device.as_raw(), stream, setting) }
                .ok()?;
        }
        let get = |method: ObjectGetter| {
            device.get_object(|_, device, object| unsafe { method(device, object) })
        };
        let methods = device.methods();
        draw_state.indices.buffer = keep(get(methods.GetIndices)?);
        draw_state.vertex_shader.shader = keep(get(methods.GetVertexShader)?);
        draw_state.pixel_shader.shader = keep(get(methods.GetPixelShader)?);
        let declaration = get(methods.GetVertexDeclaration)?;
        if declaration.is_none() {
            let fvf = place_of(&raw mut draw_state.fvf.fvf);
            unsafe { (device.methods().GetFVF)(device.as_raw(), fvf) }.ok()?;
        }
        draw_state.declaration.declaration = keep(declaration);
        Ok(())
    }
}
