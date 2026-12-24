use super::resource::Resource;
use crate::{
    commands::{
        Command, ObjectAddress, SetPixelShader, SetRenderState, SetSamplerState,
        SetStreamSourceFreq, SetTexture, SetVertexShader, ShaderStage,
    },
    plan_renderer::DrawEncoder,
};
use p101_mirror::plan::{PipelineState, PlannedDraw, ShaderConstant, SkinMatrix};
use p101_scene::stream::{Color, RenderState, TextureStage};
use std::sync::Arc;
use windows::Win32::Graphics::Direct3D9::*;

/// A pipeline state of the plan as commands, with the shaders and textures that they name.
pub struct GpuPipelineState {
    pub source: Arc<PipelineState>,
    /// How many bones one draw call can have, zero if the shader draws no skins.
    pub max_bones: usize,
    pub first_bone_register: usize,
    pub sampler_states: Vec<SetSamplerState>,
    /// Sorted by register, so that one call sets neighbors.
    pub constants: Vec<(ShaderStage, ShaderConstant)>,
    vertex_shader: SetVertexShader,
    pixel_shader: SetPixelShader,
    textures: Vec<SetTexture>,
    /// All render states but those that depend on the plan.
    fixed_render_states: Vec<SetRenderState>,
    /// Keeps the objects that the commands name.
    _resources: Vec<Resource>,
}

impl GpuPipelineState {
    const SINGLE_INSTANCE: SetStreamSourceFreq = SetStreamSourceFreq {
        stream: 0,
        setting: 1,
    };
    /// What the engine sets for every mesh that we draw.
    const COMMON_RENDER_STATES: [(D3DRENDERSTATETYPE, u32); 18] = [
        (D3DRS_FILLMODE, D3DFILL_SOLID.0 as u32),
        (D3DRS_SHADEMODE, D3DSHADE_GOURAUD.0 as u32),
        (D3DRS_DITHERENABLE, 0),
        (D3DRS_COLORWRITEENABLE, 15),
        (D3DRS_CLIPPING, 1),
        (D3DRS_CLIPPLANEENABLE, 0),
        (D3DRS_SCISSORTESTENABLE, 0),
        (D3DRS_SRGBWRITEENABLE, 0),
        (D3DRS_BLENDOP, D3DBLENDOP_ADD.0 as u32),
        (D3DRS_SEPARATEALPHABLENDENABLE, 0),
        (D3DRS_STENCILENABLE, 0),
        (D3DRS_DEPTHBIAS, 0),
        (D3DRS_SLOPESCALEDEPTHBIAS, 0),
        (D3DRS_MULTISAMPLEANTIALIAS, 1),
        (D3DRS_MULTISAMPLEMASK, u32::MAX),
        (D3DRS_FOGTABLEMODE, D3DFOG_LINEAR.0 as u32),
        (D3DRS_FOGVERTEXMODE, D3DFOG_NONE.0 as u32),
        (D3DRS_RANGEFOGENABLE, 0),
    ];

    /// `textures` has an entry for each stage of `source`, `None` for one without a texture.
    pub fn new(
        source: Arc<PipelineState>,
        [vertex_shader, pixel_shader]: [Resource; 2],
        textures: Vec<Option<Resource>>,
    ) -> Self {
        let stages = source.textures.iter();
        let set_texture = |(stage, texture): (&TextureStage, &Option<Resource>)| SetTexture {
            stage: stage.stage,
            texture: texture
                .as_ref()
                .map_or(ObjectAddress::NONE, Resource::address),
        };
        let shaders = [
            (ShaderStage::Vertex, &source.vertex_shader),
            (ShaderStage::Pixel, &source.pixel_shader),
        ];
        let constants = shaders.into_iter().flat_map(|(shader_stage, shader)| {
            let constants = shader.constants.iter().cloned();
            constants.map(move |constant| (shader_stage, constant))
        });
        let mut constants: Vec<_> = constants.collect();
        constants.sort_by_key(|(shader_stage, constant)| (*shader_stage, constant.registers.start));
        let bone_registers = source.vertex_shader.bone_registers.as_ref();
        Self {
            max_bones: source.vertex_shader.max_bones().unwrap_or(0),
            first_bone_register: bone_registers.map_or(0, |registers| registers.start as usize),
            vertex_shader: SetVertexShader {
                shader: vertex_shader.address(),
            },
            pixel_shader: SetPixelShader {
                shader: pixel_shader.address(),
            },
            textures: stages.clone().zip(&textures).map(set_texture).collect(),
            sampler_states: stages
                .filter(|stage| !stage.is_empty())
                .flat_map(Self::sampler_state_commands)
                .collect(),
            fixed_render_states: Self::render_state_commands(&source.render_state),
            constants,
            _resources: [vertex_shader, pixel_shader]
                .into_iter()
                .chain(textures.into_iter().flatten())
                .collect(),
            source,
        }
    }

    fn sampler_state_commands(stage: &TextureStage) -> [SetSamplerState; 9] {
        let sampler = stage.stage;
        let address = |is_clamped| {
            if is_clamped {
                D3DTADDRESS_CLAMP
            } else {
                D3DTADDRESS_WRAP
            }
        };
        [
            (D3DSAMP_ADDRESSU, address(stage.is_u_clamped).0 as u32),
            (D3DSAMP_ADDRESSV, address(stage.is_v_clamped).0 as u32),
            (D3DSAMP_MAGFILTER, stage.magnify as u32),
            (D3DSAMP_MINFILTER, stage.minify as u32),
            (D3DSAMP_MIPFILTER, stage.mip as u32),
            (D3DSAMP_MAXANISOTROPY, u32::from(stage.anisotropy).max(1)),
            (D3DSAMP_MIPMAPLODBIAS, 0),
            (D3DSAMP_MAXMIPLEVEL, 0),
            (D3DSAMP_SRGBTEXTURE, 0),
        ]
        .map(|(state, value)| SetSamplerState {
            sampler,
            state: state.0 as u32,
            value,
        })
    }

    fn render_state_commands(state: &RenderState) -> Vec<SetRenderState> {
        let mut values = Self::COMMON_RENDER_STATES.to_vec();
        let blend = state.alpha_blend;
        values.extend([
            (D3DRS_CULLMODE, state.culling as u32),
            (D3DRS_ZENABLE, state.depth_test.is_some().into()),
            (D3DRS_ZWRITEENABLE, state.is_depth_written.into()),
            (D3DRS_ALPHABLENDENABLE, blend.is_enabled.into()),
            (D3DRS_ALPHATESTENABLE, state.alpha_test.is_some().into()),
            (D3DRS_FOGENABLE, state.fog.is_enabled.into()),
        ]);
        if let Some(comparison) = state.depth_test {
            values.push((D3DRS_ZFUNC, comparison as u32));
        }
        if blend.is_enabled {
            values.push((D3DRS_SRCBLEND, blend.source as u32));
            values.push((D3DRS_DESTBLEND, blend.destination as u32));
        }
        if let Some(test) = state.alpha_test {
            values.push((D3DRS_ALPHAFUNC, test.comparison as u32));
            values.push((D3DRS_ALPHAREF, test.reference.into()));
        }
        if state.fog.is_enabled {
            let Color { red, green, blue } = state.fog.color;
            let to_byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u8;
            let color = [u8::MAX, to_byte(red), to_byte(green), to_byte(blue)];
            values.push((D3DRS_FOGCOLOR, u32::from_be_bytes(color)));
        }
        values.into_iter().map(Self::render_state_command).collect()
    }

    fn render_state_command((state, value): (D3DRENDERSTATETYPE, u32)) -> SetRenderState {
        SetRenderState {
            state: state.0 as u32,
            value,
        }
    }

    /// Returns the render states for a draw with this state, the range of its fog among them.
    pub fn render_states(&self, draw: &PlannedDraw<'_>) -> impl Iterator<Item = SetRenderState> {
        let fog_states = self.source.render_state.fog.is_enabled.then(|| {
            let (start, end) = draw.fog_range();
            [
                (D3DRS_FOGSTART, start.to_bits()),
                (D3DRS_FOGEND, end.to_bits()),
            ]
        });
        let fog_states = fog_states.into_iter().flatten();
        let fog_states = fog_states.map(Self::render_state_command);
        let states = self.fixed_render_states.iter().copied();
        states.chain(fog_states)
    }

    /// Sets what this draw has in common with all others of the plan that have this state.
    pub fn bind(&self, draw: &PlannedDraw<'_>, encoder: &mut DrawEncoder) {
        encoder.set(&Command::SetVertexShader(&self.vertex_shader));
        encoder.set(&Command::SetPixelShader(&self.pixel_shader));
        encoder.set(&Command::SetStreamSourceFreq(&Self::SINGLE_INSTANCE));
        for texture in &self.textures {
            encoder.set(&Command::SetTexture(texture));
        }
        for state in &self.sampler_states {
            encoder.set(&Command::SetSamplerState(state));
        }
        for state in self.render_states(draw) {
            encoder.set(&Command::SetRenderState(&state));
        }
    }

    pub fn bind_constants(&self, draw: &PlannedDraw<'_>, encoder: &mut DrawEncoder) {
        for (shader_stage, constant) in &self.constants {
            let first_register = constant.registers.start as usize;
            let values = draw.constant_values(constant);
            encoder.set_constants(
                *shader_stage,
                first_register,
                zerocopy::transmute_ref!(&*values),
            );
        }
    }

    pub fn bind_bones(&self, bones: &[SkinMatrix], encoder: &mut DrawEncoder) {
        encoder.set_constants(
            ShaderStage::Vertex,
            self.first_bone_register,
            zerocopy::transmute_ref!(bones.as_flattened()),
        );
    }
}
