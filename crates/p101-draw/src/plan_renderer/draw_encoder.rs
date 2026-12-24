use crate::commands::{
    Command, DrawIndexedPrimitive, DrawState, Encode, F32, SetPixelShaderConstantF,
    SetVertexShaderConstantF, ShaderStage,
};
use std::{mem::take, ops::Range};
use zerocopy::IntoBytes;

/// Encodes draws of ours, leaving out settings that are set already.
pub struct DrawEncoder {
    draw_state: Box<DrawState>,
    /// The registers that changed last and are not written yet, so that neighbors take one call.
    pending_constants: Option<(ShaderStage, Range<usize>)>,
    calls: Vec<u8>,
}

impl DrawEncoder {
    /// Two ranges of changed constants with at most this many others between them take one call.
    /// The others are sent with the values that they have here, even if those are unknown: no draw
    /// reads a constant that was not set for it.
    const MAX_CONSTANT_GAP: usize = 8;

    /// Leaves out nothing at first, as the settings of the device are unknown.
    pub fn new() -> Self {
        Self {
            draw_state: DrawState::unknown(),
            pending_constants: None,
            calls: Vec::new(),
        }
    }

    #[inline]
    pub fn set(&mut self, command: &Command<'_>) {
        if self.draw_state.apply(command) != Some(false) {
            command.write(&mut self.calls);
        }
    }

    pub fn set_constants(&mut self, shader_stage: ShaderStage, first: usize, values: &[[F32; 4]]) {
        let registers = self.draw_state.constants_mut(shader_stage);
        let registers = &mut registers[first..first + values.len()];
        let is_changed = |index: &usize| registers[*index].as_bytes() != values[*index].as_bytes();
        let mut changed = (0..values.len()).filter(is_changed);
        let Some(start) = changed.next() else {
            return;
        };
        let end = changed.next_back().unwrap_or(start) + 1;
        registers[start..end].copy_from_slice(&values[start..end]);
        let changed = first + start..first + end;
        if let Some((pending_stage, pending)) = &mut self.pending_constants
            && *pending_stage == shader_stage
            && (pending.end..=pending.end + Self::MAX_CONSTANT_GAP).contains(&changed.start)
        {
            pending.end = changed.end;
            return;
        }
        self.write_pending_constants();
        self.pending_constants = Some((shader_stage, changed));
    }

    fn write_pending_constants(&mut self) {
        let Some((shader_stage, range)) = self.pending_constants.take() else {
            return;
        };
        let start = range.start as u32;
        let values = &self.draw_state.constants(shader_stage)[range];
        match shader_stage {
            ShaderStage::Vertex => {
                SetVertexShaderConstantF { start }.write(values, &mut self.calls);
            }
            ShaderStage::Pixel => {
                SetPixelShaderConstantF { start }.write(values, &mut self.calls);
            }
        }
    }

    pub fn draw(&mut self, draw: &DrawIndexedPrimitive) {
        self.write_pending_constants();
        draw.write(&[], &mut self.calls);
    }

    /// Returns the calls so far, the last of which must be a draw, and forgets the settings, so
    /// that the calls that follow do not rely on them.
    pub fn take_calls(&mut self) -> Vec<u8> {
        self.draw_state.forget();
        take(&mut self.calls)
    }
}
