use crate::{SharedDevice, plan_renderer::SplitPlan, testing::TestDevice};
use hashbrown::HashSet;
use p101_hooks::testing::compile_shader;
use p101_mirror::plan::*;
use p101_scene::{
    stream::{
        AlphaBlend, BlendFactor, Blob, CompareFunction, CullMode, Fog, Frustum, Material, NodeId,
        Primitive, RenderState, Semantic, TextureStage, VertexElement, VertexFormat,
    },
    world_split::DrawId,
};
use std::sync::Arc;
use windows::{Win32::Graphics::Direct3D9::IDirect3DTexture9, core::Interface};
use zerocopy::IntoBytes;

pub type Color = [u8; 3];

const SHADERS: &str = "
float4x4 g_World; float4x4 g_ViewProj; float4x3 g_SkinBoneMatrix3[30];
float4 g_MaterialDiffuse; sampler2D Base;

float4 rigid(float3 position : POSITION, inout float2 uv : TEXCOORD0) : POSITION {
    return mul(mul(float4(position, 1), g_World), g_ViewProj);
}
float4 skinned(float3 position : POSITION, inout float2 uv : TEXCOORD0,
               float4 bones : BLENDINDICES) : POSITION {
    int4 bone = D3DCOLORtoUBYTE4(bones);
    return mul(float4(mul(float4(position, 1), g_SkinBoneMatrix3[bone.x]), 1), g_ViewProj);
}
float4 pixel(float2 uv : TEXCOORD0) : COLOR { return tex2D(Base, uv) * g_MaterialDiffuse; }";

/// A rectangle in the units of the screen, which reaches from -1 to 1.
#[derive(Clone, Copy)]
pub struct Quad {
    /// Its center: how far right, how far up and the depth.
    pub position: [f32; 3],
    pub half_size: [f32; 2],
    pub color: Color,
    pub alpha: f32,
    pub is_blended: bool,
}

impl Quad {
    pub const FULL_SCREEN: Self = Self {
        position: [0., 0., 5.],
        half_size: [1., 1.],
        color: [255, 0, 0],
        alpha: 1.,
        is_blended: false,
    };
}

/// Makes frame plans of a few meshes without a mirror. Each mesh is a unit of its own at first.
pub struct TestScene {
    pub device: SharedDevice,
    pub textures: Vec<IDirect3DTexture9>,
    pub plan: FramePlan,
    pub our_units: HashSet<NodeId>,
}

impl TestScene {
    pub fn new(device: &SharedDevice) -> Self {
        let camera = Camera {
            world: Transform::IDENTITY,
            frustum: Frustum {
                left: -1.,
                right: 1.,
                top: 1.,
                bottom: -1.,
                near: 0.,
                far: 10.,
            },
            is_orthographic: true,
        };
        Self {
            device: device.clone(),
            textures: Vec::new(),
            plan: FramePlan {
                matrices: CameraMatrices::new(&camera),
                ..FramePlan::default()
            },
            our_units: HashSet::new(),
        }
    }

    /// Binds all textures to an unused stage, by which the draw thread learns of them.
    pub fn bind_textures(&self) {
        for texture in &self.textures {
            unsafe { self.device.SetTexture(1, texture) }.unwrap();
        }
    }

    pub fn split_plan(&self) -> SplitPlan<'_> {
        SplitPlan {
            plan: &self.plan,
            our_units: &self.our_units,
        }
    }

    pub fn edit_geometry(&mut self, mesh: NodeId, edit: impl FnOnce(&mut Geometry)) {
        let geometries = &mut self.plan.resources.geometries;
        let mut geometry = geometries.get(mesh.index()).unwrap().clone();
        edit(&mut geometry);
        geometries.set(mesh.index(), Some(geometry));
    }

    pub fn edit_pipeline_state(&mut self, mesh: NodeId, edit: impl FnOnce(&mut PipelineState)) {
        let mut state = PipelineState::clone(self.plan.pipeline_state(mesh.index()).unwrap());
        edit(&mut state);
        let states = &mut self.plan.resources.pipeline_states;
        states.set(mesh.index(), Some(state.into()));
    }

    pub fn draw_mut(&mut self, mesh: NodeId) -> &mut Draw {
        &mut self.plan.lists.draws[mesh.index()]
    }

    /// Moves a quad, or the first bone of a figure, up.
    pub fn shift(&mut self, mesh: NodeId, distance: f32) {
        let lists = &mut self.plan.lists;
        let draw = &mut lists.draws[mesh.index()];
        match lists.skin_matrices[draw.matrix_range].first_mut() {
            Some(bone) => bone[1][3] += distance,
            None => draw.world.translation[1] += distance,
        }
    }

    pub fn add_quad(&mut self, quad: Quad) -> NodeId {
        self.add_mesh(quad, "rigid", &[])
    }

    pub fn add_figure(&mut self) -> NodeId {
        let quad = Quad {
            half_size: [0.4, 0.25],
            color: [0, 255, 0],
            ..Quad::FULL_SCREEN
        };
        self.add_mesh(quad, "skinned", &[[0.5, 0.5, 4.], [-0.5, -0.5, 4.]])
    }

    /// Adds a quad, or one for each bone if there are bones.
    fn add_mesh(&mut self, quad: Quad, vertex_entry: &str, bones: &[[f32; 3]]) -> NodeId {
        const BONE: u32 = 0;
        let slot = self.plan.lists.draws.len();
        let node = NodeId::new(slot as u32, 1);
        let [half_width, half_height] = quad.half_size;
        let vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[right, up]| {
            let numbers = [0., up * half_height, right * half_width, 0.5];
            let [depth, up, right, uv] = numbers.map(f32::to_bits);
            [depth, up, right, BONE, uv, uv]
        });
        let element = |semantic, format, offset| VertexElement {
            stream: 0,
            semantic,
            semantic_index: 0,
            is_bind_pose: false,
            format,
            offset,
        };
        let submeshes = (0..bones.len().max(1)).map(|bone| Submesh {
            stream_offsets: vec![0],
            vertex_count: 4,
            first_index: 0,
            primitive_count: 2,
            matrix_range: (bone..bones.len().min(bone + 1)).into(),
        });
        let geometry = Geometry {
            version: slot as u64,
            primitive: Primitive::TriangleList,
            elements: vec![
                element(Semantic::Position, VertexFormat::Float3, 0),
                element(Semantic::BlendIndices, VertexFormat::D3dColor, 12),
                element(Semantic::TexCoord, VertexFormat::Float2, 16),
            ],
            streams: vec![VertexStream {
                buffer: Blob::new(vertices.as_bytes().to_vec()),
                stride: 24,
            }],
            indices: Some(Blob::new([0_u16, 1, 2, 0, 2, 3].as_bytes().to_vec())),
            submeshes: submeshes.collect(),
        };
        let state = self.new_pipeline_state(vertex_entry, quad);
        let resources = &mut self.plan.resources;
        resources.geometries.set(slot, Some(geometry));
        resources.pipeline_states.set(slot, Some(state.into()));

        let lists = &mut self.plan.lists;
        let first_bone = lists.skin_matrices.len();
        let matrix = |&[right, up, depth]: &[f32; 3]| {
            [[1., 0., 0., depth], [0., 1., 0., up], [0., 0., 1., right]]
        };
        lists.skin_matrices.extend(bones.iter().map(matrix));
        let [right, up, depth] = quad.position;
        let world = Transform {
            translation: [depth, up, right].into(),
            ..Transform::IDENTITY
        };
        lists.draws.push(Draw {
            mesh: node,
            id: DrawId::of_mesh(node, node),
            is_particle: false,
            world,
            center: world.translation,
            time: 0.,
            pipeline_state_slot: slot,
            matrix_range: (first_bone..lists.skin_matrices.len()).into(),
            inputs: MeshInputs {
                material: Material {
                    diffuse: [1.; 3].into(),
                    alpha: quad.alpha,
                    ..Default::default()
                },
                ..Default::default()
            },
            depth: quad.is_blended.then_some(depth),
        });
        node
    }

    fn new_pipeline_state(&mut self, vertex_entry: &str, quad: Quad) -> PipelineState {
        let texture = TestDevice::create_texture(&self.device, quad.color);
        let stage = TextureStage {
            texture: texture.as_raw().addr() as u64,
            ..TextureStage::empty(0)
        };
        self.textures.push(texture);
        PipelineState {
            render_state: RenderState {
                alpha_blend: AlphaBlend {
                    is_enabled: quad.is_blended,
                    source: BlendFactor::SourceAlpha,
                    destination: BlendFactor::InverseSourceAlpha,
                },
                sort_key: None,
                alpha_test: None,
                depth_test: Some(CompareFunction::LessOrEqual),
                is_depth_written: !quad.is_blended,
                culling: CullMode::None,
                fog: Fog {
                    is_enabled: false,
                    depth: 0.,
                    color: Default::default(),
                },
            },
            attributes: vec![],
            vertex_shader: Self::compile_shader(vertex_entry, "vs_2_0"),
            pixel_shader: Self::compile_shader("pixel", "ps_2_0"),
            textures: vec![stage],
        }
    }

    pub fn compile_shader(entry: &str, profile: &str) -> Arc<Shader> {
        let code = compile_shader(SHADERS, entry, profile);
        Arc::new(Shader::parse(Blob::new(code)).unwrap())
    }
}
