use crate::commands::{SetRenderState, SetSamplerState};
use p101_mirror::plan::ShaderConstant;
use std::mem::discriminant;

/// The first difference between the engine's draws of a unit and ours.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Mismatch {
    #[error("the game made a draw that the plan of the unit lacks")]
    Unplanned,
    #[error("{engine} draw calls, ours {ours}")]
    CallCount { engine: usize, ours: usize },
    #[error("{} primitives of type {}, ours {} of type {}", engine.count, engine.primitive_type, ours.count, ours.primitive_type)]
    Primitives {
        engine: Primitives,
        ours: Primitives,
    },
    #[error("another vertex shader")]
    VertexShader,
    #[error("another pixel shader")]
    PixelShader,
    #[error("render state {} is {}, ours {}", { ours.state }, { engine.value }, { ours.value })]
    RenderState {
        engine: SetRenderState,
        ours: SetRenderState,
    },
    #[error("state {} of sampler {} is {}, ours {}", { ours.state }, { ours.sampler }, { engine.value }, { ours.value })]
    SamplerState {
        engine: SetSamplerState,
        ours: SetSamplerState,
    },
    #[error("another texture in stage {stage}")]
    Texture { stage: u32 },
    #[error("sort depth is {}, ours {}", depth_text(engine), depth_text(ours))]
    Depth {
        engine: Option<f32>,
        ours: Option<f32>,
    },
    #[error("register {register} of the constant {constant} is {engine:?}, ours {ours:?}")]
    Constant {
        register: usize,
        constant: ShaderConstant,
        engine: [f32; 4],
        ours: [f32; 4],
    },
    #[error("register {register} of the bones is {engine:?}, ours {ours:?}")]
    Bones {
        register: usize,
        engine: [f32; 4],
        ours: [f32; 4],
    },
}

/// What one call draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Primitives {
    pub primitive_type: u32,
    pub count: u32,
}

fn depth_text(depth: &Option<f32>) -> String {
    depth.map_or("none".into(), |depth| format!("{depth:.3}"))
}

impl Mismatch {
    /// Returns whether both are of the same variant and, where it names a state or a constant, of
    /// the same one. Values, samplers and texture stages do not count.
    pub fn is_same_kind(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::RenderState { ours: a, .. }, Self::RenderState { ours: b, .. }) => {
                a.state == b.state
            }
            (Self::SamplerState { ours: a, .. }, Self::SamplerState { ours: b, .. }) => {
                a.state == b.state
            }
            (Self::Constant { constant: a, .. }, Self::Constant { constant: b, .. }) => a == b,
            _ => discriminant(self) == discriminant(other),
        }
    }
}
