use crate::commands::{
    Command, F32, LightEnable, ObjectAddress, SetFVF, SetIndices, SetLight, SetMaterial,
    SetPixelShader, SetPixelShaderConstantF, SetRenderState, SetSamplerState, SetScissorRect,
    SetStreamSource, SetStreamSourceFreq, SetTexture, SetTextureStageState, SetTransform,
    SetVertexDeclaration, SetVertexShader, SetVertexShaderConstantF, SetViewport,
};
use windows::Win32::Graphics::Direct3D9::D3DRS_SCISSORTESTENABLE;
use zerocopy::{FromBytes, FromZeros, Immutable, IntoBytes, KnownLayout, Unaligned};

/// The settings of a device that we track: the constants as the values of their registers, all else
/// as the last command that set it. The index in a list is Direct3D's number of the state, stage,
/// stream, light or register.
#[derive(Clone, FromBytes, IntoBytes, KnownLayout, Immutable, Unaligned)]
#[repr(C)]
pub struct DeviceState {
    pub viewport: SetViewport,
    pub scissor: SetScissorRect,
    pub texture_stage_states: [[SetTextureStageState; 33]; 8],
    pub transforms: [SetTransform; 257],
    pub material: SetMaterial,
    pub lights: [SetLight; 256],
    pub light_enables: [LightEnable; 256],
    pub draw_state: DrawState,
}

/// The settings that our draws may change: the bound objects, the constants, and the states of
/// rendering and sampling.
#[derive(Clone, FromBytes, IntoBytes, KnownLayout, Immutable, Unaligned)]
#[repr(C)]
pub struct DrawState {
    pub render_states: [SetRenderState; 210],
    pub sampler_states: [[SetSamplerState; 14]; 16],
    pub textures: [SetTexture; 16],
    pub vertex_shader: SetVertexShader,
    pub pixel_shader: SetPixelShader,
    /// Setting a declaration unsets the vertex format, and changing the format unsets the
    /// declaration.
    pub declaration: SetVertexDeclaration,
    pub fvf: SetFVF,
    pub vertex_streams: [SetStreamSource; 16],
    pub stream_frequencies: [SetStreamSourceFreq; 16],
    pub indices: SetIndices,
    pub vertex_shader_constants: [[F32; 4]; 256],
    pub pixel_shader_constants: [[F32; 4]; 224],
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ShaderStage {
    Vertex,
    Pixel,
}

/// Lists the commands that set one slot of a state, as `Command = field[key]`.
macro_rules! slots {
    ($state:ident { $($command:ident = $field:ident $([$key:ident])*;)+ }) => {
        impl $state {
            /// Returns whether the command changed a slot, or `None` if it sets none of this list.
            #[inline(always)]
            pub(crate) fn apply_to_slot(&mut self, command: &Command<'_>) -> Option<bool> {
                match *command {
                    $(Command::$command(set) => {
                        let slot = &mut self.$field;
                        $(let slot = slot.get_mut(set.$key as usize)?;)*
                        Some(set_if_neq(slot, set))
                    })+
                    _ => None,
                }
            }

            fn change_slots_to(&mut self, wanted: &Self, visit: &mut impl FnMut(Command<'_>)) {
                $(
                    let slots = &mut self.$field;
                    change_slots(slots, &wanted.$field, |set| visit(Command::$command(set)));
                )+
            }
        }
    };
}

slots! {
    DeviceState {
        SetViewport = viewport;
        SetScissorRect = scissor;
        SetTextureStageState = texture_stage_states[stage][state];
        SetTransform = transforms[state];
        SetMaterial = material;
        SetLight = lights[index];
        LightEnable = light_enables[index];
    }
}

slots! {
    DrawState {
        SetRenderState = render_states[state];
        SetSamplerState = sampler_states[sampler][state];
        SetTexture = textures[stage];
        SetVertexShader = vertex_shader;
        SetPixelShader = pixel_shader;
        SetStreamSource = vertex_streams[stream];
        SetStreamSourceFreq = stream_frequencies[stream];
        SetIndices = indices;
    }
}

impl DeviceState {
    /// Returns a state of zeros, in which no object is bound. A slot of zeros differs from every
    /// command that names a state, stage, stream or light above zero, so those settings count as
    /// unknown, and the others as set to zeros.
    pub fn zeroed() -> Box<Self> {
        Self::new_box_zeroed().unwrap()
    }

    pub fn copy_from(&mut self, other: &Self) {
        self.as_mut_bytes().copy_from_slice(other.as_bytes());
    }

    /// Returns whether the command changed a setting, or `None` if it sets none that is tracked.
    #[inline(always)]
    pub fn apply(&mut self, command: &Command<'_>) -> Option<bool> {
        let is_changed = self.draw_state.apply(command);
        is_changed.or_else(|| self.apply_to_slot(command))
    }

    /// Turns this state into `wanted` and visits the commands that this takes.
    pub fn change_to(&mut self, wanted: &Self, mut visit: impl FnMut(Command<'_>)) {
        self.change_slots_to(wanted, &mut visit);
        self.draw_state.change_to(&wanted.draw_state, visit);
    }

    /// Returns whether the viewport covers a target of this size and scissoring is off.
    pub fn covers_target(&self, width: u32, height: u32) -> bool {
        let viewport = &self.viewport;
        let scissor_test = &self.draw_state.render_states[D3DRS_SCISSORTESTENABLE.0 as usize];
        [viewport.x, viewport.y, viewport.width, viewport.height] == [0, 0, width, height]
            && scissor_test.value == 0
    }
}

impl DrawState {
    /// Fills a setting that is unknown. No command has such a state, stage or object.
    const UNKNOWN: u8 = u8::MAX;

    /// Returns a state in which nothing is known, so that [`apply`](Self::apply) finds every
    /// setting changed.
    pub fn unknown() -> Box<Self> {
        let mut state = Self::new_box_zeroed().unwrap();
        state.forget();
        state
    }

    /// Makes this state [`unknown`](Self::unknown).
    pub fn forget(&mut self) {
        self.as_mut_bytes().fill(Self::UNKNOWN);
    }

    /// Returns whether the command changed a setting, or `None` if it sets none of these.
    #[inline(always)]
    pub fn apply(&mut self, command: &Command<'_>) -> Option<bool> {
        match *command {
            Command::SetVertexDeclaration(set) => {
                let had_fvf = set_if_neq(&mut self.fvf, &SetFVF { fvf: 0 });
                Some(set_if_neq(&mut self.declaration, set) || had_fvf)
            }
            Command::SetFVF(set) => {
                let is_changed = set_if_neq(&mut self.fvf, set);
                if is_changed {
                    self.declaration.zero();
                }
                Some(is_changed)
            }
            Command::SetVertexShaderConstantF(set, values) => {
                self.set_constants(ShaderStage::Vertex, set.start, values)
            }
            Command::SetPixelShaderConstantF(set, values) => {
                self.set_constants(ShaderStage::Pixel, set.start, values)
            }
            _ => self.apply_to_slot(command),
        }
    }

    /// Turns this state into `wanted` and visits the commands that this takes.
    pub fn change_to(&mut self, wanted: &Self, mut visit: impl FnMut(Command<'_>)) {
        self.change_slots_to(wanted, &mut visit);
        let is_changed = set_if_neq(&mut self.declaration, &wanted.declaration);
        if set_if_neq(&mut self.fvf, &wanted.fvf) || is_changed {
            match wanted.fvf.fvf {
                0 => visit(Command::SetVertexDeclaration(&wanted.declaration)),
                _ => visit(Command::SetFVF(&wanted.fvf)),
            }
        }
        self.change_constants_to(wanted, ShaderStage::Vertex, |start, values| {
            let set = SetVertexShaderConstantF { start };
            visit(Command::SetVertexShaderConstantF(&set, values));
        });
        self.change_constants_to(wanted, ShaderStage::Pixel, |start, values| {
            let set = SetPixelShaderConstantF { start };
            visit(Command::SetPixelShaderConstantF(&set, values));
        });
    }

    #[inline(always)]
    fn set_constants(
        &mut self,
        shader_stage: ShaderStage,
        start: u32,
        values: &[[F32; 4]],
    ) -> Option<bool> {
        let registers = self.constants_mut(shader_stage).get_mut(start as usize..)?;
        Some(set_if_neq(registers.get_mut(..values.len())?, values))
    }

    /// Copies the registers that differ and visits each run of them with its first register.
    fn change_constants_to(
        &mut self,
        wanted: &Self,
        shader_stage: ShaderStage,
        mut visit: impl FnMut(u32, &[[F32; 4]]),
    ) {
        let registers = self.constants_mut(shader_stage);
        let wanted = wanted.constants(shader_stage);
        let mut end = 0;
        while let Some(start) = (end..wanted.len())
            .find(|&index| registers[index].as_bytes() != wanted[index].as_bytes())
        {
            end = (start..wanted.len())
                .find(|&index| registers[index].as_bytes() == wanted[index].as_bytes())
                .unwrap_or(wanted.len());
            registers[start..end].copy_from_slice(&wanted[start..end]);
            visit(start as u32, &wanted[start..end]);
        }
    }

    /// Returns the address of each bound object, and of none for what is not bound.
    #[inline]
    pub fn bound_objects(&self) -> impl Iterator<Item = ObjectAddress> {
        let textures = self.textures.iter().map(|set| set.texture);
        let buffers = self.vertex_streams.iter().map(|set| set.buffer);
        let single = [
            self.indices.buffer,
            self.declaration.declaration,
            self.vertex_shader.shader,
            self.pixel_shader.shader,
        ];
        textures.chain(buffers).chain(single)
    }

    pub fn constants(&self, shader_stage: ShaderStage) -> &[[F32; 4]] {
        match shader_stage {
            ShaderStage::Vertex => &self.vertex_shader_constants,
            ShaderStage::Pixel => &self.pixel_shader_constants,
        }
    }

    pub fn constants_mut(&mut self, shader_stage: ShaderStage) -> &mut [[F32; 4]] {
        match shader_stage {
            ShaderStage::Vertex => &mut self.vertex_shader_constants,
            ShaderStage::Pixel => &mut self.pixel_shader_constants,
        }
    }
}

/// Returns whether the slot had another value.
#[inline(always)]
fn set_if_neq<T: FromBytes + IntoBytes + Immutable + ?Sized>(slot: &mut T, value: &T) -> bool {
    let is_changed = slot.as_bytes() != value.as_bytes();
    if is_changed {
        slot.as_mut_bytes().copy_from_slice(value.as_bytes());
    }
    is_changed
}

/// Copies the commands that differ and visits them. `S` is one command `T` or an array of them,
/// nested or not.
fn change_slots<
    S: FromBytes + IntoBytes + Immutable,
    T: FromBytes + IntoBytes + Immutable + KnownLayout + Unaligned,
>(
    slots: &mut S,
    wanted: &S,
    mut visit: impl FnMut(&T),
) {
    let (slots, wanted) = (slots.as_mut_bytes(), wanted.as_bytes());
    if slots == wanted {
        return;
    }
    let slots = <[T]>::mut_from_bytes(slots).unwrap();
    let wanted = <[T]>::ref_from_bytes(wanted).unwrap();
    for (slot, command) in slots.iter_mut().zip(wanted) {
        if set_if_neq(slot, command) {
            visit(command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerocopy::transmute;

    #[test]
    fn device_has_a_vertex_format_or_a_declaration() {
        let [no_format, format] = [0, 2].map(|fvf| SetFVF { fvf });
        let [no_declaration, declaration] = [0_usize, 1].map(|address| SetVertexDeclaration {
            declaration: transmute!(address),
        });
        let mut state = DeviceState::zeroed();
        state.apply(&Command::SetVertexDeclaration(&declaration));
        assert_eq!(state.apply(&Command::SetFVF(&no_format)), Some(false));
        assert_eq!(state.draw_state.declaration, declaration);
        assert_eq!(state.apply(&Command::SetFVF(&format)), Some(true));
        assert_eq!(state.draw_state.declaration, no_declaration);

        let mut current = state.clone();
        let command = Command::SetVertexDeclaration(&no_declaration);
        assert_eq!(state.apply(&command), Some(true));
        let mut names = Vec::new();
        current.change_to(&state, |command| names.push(command.name()));
        assert_eq!(names, ["SetVertexDeclaration"]);
    }
}
