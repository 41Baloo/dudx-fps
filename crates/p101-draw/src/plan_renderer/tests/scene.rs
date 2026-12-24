use crate::{SharedDevice, plan_renderer::SplitPlan, testing::TestDevice};
use hashbrown::{HashMap, HashSet};
use p101_mirror::plan::*;
use p101_scene::{
    extract::test_engine::compile_shader,
    stream::{
        AlphaBlend, BlendFactor, Blob, BoundingSphere, CompareFunction, CullMode, Fog, Frustum,
        Material, MipFilter, NodeId, Primitive, QuadParticle, RenderState, Semantic, TextureFilter,
        TextureStage, VertexElement, VertexFormat,
    },
    world_split::DrawId,
};
use std::sync::Arc;
use windows::{
    Win32::Graphics::Direct3D9::IDirect3DTexture9,
    core::{Interface, PCSTR, s},
};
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

/// The corners of a square that faces the camera, which looks along x and has y up.
const CORNERS: [[f32; 3]; 4] = [[0., -1., -1.], [0., -1., 1.], [0., 1., 1.], [0., 1., -1.]];
const TWO_TRIANGLES: [u16; 6] = [0, 1, 2, 0, 2, 3];

/// A rectangle that faces the camera, in the units of the screen, which reaches from -1 to 1.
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
    /// Covers the whole screen in red.
    pub const FULL_SCREEN: Self = Self {
        position: [0., 0., 5.],
        half_size: [1., 1.],
        color: [255, 0, 0],
        alpha: 1.,
        is_blended: false,
    };
}

/// Makes frame plans of a few meshes without a mirror. Each mesh is a unit of its own at first.
#[derive(Clone)]
pub struct TestScene {
    pub(super) device: SharedDevice,
    pub textures: Vec<IDirect3DTexture9>,
    pub plan: FramePlan,
    pub our_units: HashSet<NodeId>,
    /// The last number that was given to a shader or a version of a geometry.
    last_number: u32,
    /// Compiled shaders by their entry point.
    shader_code: HashMap<String, Vec<u8>>,
}

impl TestScene {
    pub fn new(device: &SharedDevice) -> Self {
        let half_size = 1.;
        let camera = Camera {
            world: Transform::IDENTITY,
            frustum: Frustum {
                left: -half_size,
                right: half_size,
                top: half_size,
                bottom: -half_size,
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
            last_number: 0,
            shader_code: HashMap::new(),
        }
    }

    fn next_number(&mut self) -> u32 {
        self.last_number += 1;
        self.last_number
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

    pub fn add_quad(&mut self, quad: Quad) -> NodeId {
        let [x, y, depth] = quad.position;
        let [half_width, half_height] = quad.half_size;
        let corners = CORNERS.map(|[_, up, right]| [0., up * half_height, right * half_width]);
        let texels = CORNERS.map(|_| [0.5_f32; 2]);
        let streams = vec![
            Self::stream(12, corners.as_bytes()),
            Self::stream(8, texels.as_bytes()),
        ];
        let elements = vec![
            Self::element(0, Semantic::Position, VertexFormat::Float3, 0),
            Self::element(1, Semantic::TexCoord, VertexFormat::Float2, 0),
        ];
        let submeshes = vec![Submesh {
            stream_offsets: vec![0; 2],
            vertex_count: 4,
            first_index: 0,
            primitive_count: 2,
            matrix_range: (0..0).into(),
        }];
        let world = Transform {
            translation: [depth, y, x].into(),
            ..Transform::IDENTITY
        };
        let state = self.new_pipeline_state(s!("rigid"), quad.color, quad.is_blended);
        let draw = self.add_mesh(state, elements, streams, submeshes);
        draw.world = world;
        draw.inputs.material.alpha = quad.alpha;
        draw.center = world.translation;
        draw.depth = quad.is_blended.then_some(depth);
        draw.mesh
    }

    /// Makes a quad a system of equal particles. That its geometry is a strip must not matter.
    pub fn turn_into_particles(&mut self, mesh: NodeId, size: f32, count: usize) {
        self.set_particles(mesh, size, count);
        self.edit_geometry(mesh, |geometry| {
            geometry.primitive = Primitive::TriangleStrip;
            geometry.submeshes.clear();
        });
    }

    pub fn set_particles(&mut self, mesh: NodeId, size: f32, count: usize) {
        let particle = QuadParticle {
            position: [0.; 3],
            size,
            angle: 0.,
            color: u32::MAX,
        };
        let system = QuadSystem {
            world: Transform::IDENTITY,
            bound: BoundingSphere::default(),
            particles: vec![particle; count],
        };
        Arc::make_mut(&mut self.plan.quad_systems).insert(mesh, system);
    }

    pub fn edit_geometry(&mut self, mesh: NodeId, edit: impl FnOnce(&mut Geometry)) {
        let slot = mesh.index();
        let version = self.next_number().into();
        let geometries = &mut self.plan.resources.geometries;
        let mut geometry = geometries.get(slot).unwrap().clone();
        geometry.version = version;
        edit(&mut geometry);
        geometries.set(slot, Some(geometry));
    }

    pub fn pipeline_state(&self, mesh: NodeId) -> &PipelineState {
        self.plan.pipeline_state(mesh.index()).unwrap()
    }

    pub fn edit_pipeline_state(&mut self, mesh: NodeId, edit: impl FnOnce(&mut PipelineState)) {
        let mut state = PipelineState::clone(self.pipeline_state(mesh));
        edit(&mut state);
        let states = &mut self.plan.resources.pipeline_states;
        states.set(mesh.index(), Some(state.into()));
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

    pub fn draw_mut(&mut self, mesh: NodeId) -> &mut Draw {
        &mut self.plan.lists.draws[mesh.index()]
    }

    /// Adds a green figure of two quads, each on a bone of its own: one in the upper right, the
    /// other in the lower left.
    pub fn add_figure(&mut self) -> NodeId {
        const POSITIONS: [[f32; 3]; 2] = [[0.5, 0.5, 4.], [-0.5, -0.5, 4.]];
        const BONE: u32 = 0;
        const STRIDE: usize = 24;
        let vertex = |[_, up, right]: [f32; 3]| {
            let [up, right, uv] = [up * 0.25, right * 0.4, 0.5].map(f32::to_bits);
            [0, up, right, BONE, uv, uv]
        };
        let vertices = [CORNERS.map(vertex), CORNERS.map(vertex)];
        let elements = vec![
            VertexElement {
                is_bind_pose: true,
                ..Self::element(0, Semantic::Position, VertexFormat::Float3, 0)
            },
            Self::element(0, Semantic::BlendIndices, VertexFormat::D3dColor, 12),
            Self::element(0, Semantic::TexCoord, VertexFormat::Float2, 16),
        ];
        let streams = vec![Self::stream(STRIDE as u16, vertices.as_bytes())];
        let submeshes = (0..2).map(|bone| Submesh {
            stream_offsets: vec![(bone * 4 * STRIDE) as u32],
            vertex_count: 4,
            first_index: bone as u32 * 6,
            primitive_count: 2,
            matrix_range: (bone..bone + 1).into(),
        });
        let bone =
            |[x, y, depth]: [f32; 3]| [[1., 0., 0., depth], [0., 1., 0., y], [0., 0., 1., x]];
        let skin_matrices = &mut self.plan.lists.skin_matrices;
        let first_bone = skin_matrices.len();
        skin_matrices.extend(POSITIONS.map(bone));
        let matrix_range = first_bone..skin_matrices.len();
        let state = self.new_pipeline_state(s!("skinned"), [0, 255, 0], false);
        let draw = self.add_mesh(state, elements, streams, submeshes.collect());
        draw.matrix_range = matrix_range.into();
        draw.mesh
    }

    fn add_mesh(
        &mut self,
        state: PipelineState,
        elements: Vec<VertexElement>,
        streams: Vec<VertexStream>,
        submeshes: Vec<Submesh>,
    ) -> &mut Draw {
        let slot = self.plan.lists.draws.len();
        let node = NodeId::new(slot as u32, 1);
        let indices = [TWO_TRIANGLES, TWO_TRIANGLES];
        let geometry = Geometry {
            version: self.next_number().into(),
            primitive: Primitive::TriangleList,
            elements,
            streams,
            indices: Some(Blob::new(indices.as_bytes().to_vec())),
            submeshes,
        };
        let resources = &mut self.plan.resources;
        resources.geometries.set(slot, Some(geometry));
        resources.pipeline_states.set(slot, Some(state.into()));
        self.plan.lists.draws.push_mut(Draw {
            mesh: node,
            id: DrawId::of_mesh(node, node),
            is_particle: false,
            world: Transform::IDENTITY,
            center: Default::default(),
            time: 0.,
            pipeline_state_slot: slot,
            matrix_range: (0..0).into(),
            inputs: MeshInputs {
                material: Material {
                    diffuse: [1.; 3].into(),
                    alpha: 1.,
                    ..Default::default()
                },
                ..Default::default()
            },
            depth: None,
        })
    }

    fn element(stream: u8, semantic: Semantic, format: VertexFormat, offset: u16) -> VertexElement {
        VertexElement {
            stream,
            semantic,
            semantic_index: 0,
            is_bind_pose: false,
            format,
            offset,
        }
    }

    fn stream(stride: u16, bytes: &[u8]) -> VertexStream {
        VertexStream {
            buffer: Blob::new(bytes.to_vec()),
            stride,
        }
    }

    /// Returns the state of a mesh with a new texture of this color.
    fn new_pipeline_state(
        &mut self,
        vertex_entry: PCSTR,
        color: Color,
        is_blended: bool,
    ) -> PipelineState {
        let texture = TestDevice::create_texture(&self.device, color);
        let render_state = RenderState {
            alpha_blend: AlphaBlend {
                is_enabled: is_blended,
                source: BlendFactor::SourceAlpha,
                destination: BlendFactor::InverseSourceAlpha,
            },
            sort_key: None,
            alpha_test: None,
            depth_test: Some(CompareFunction::LessOrEqual),
            is_depth_written: !is_blended,
            culling: CullMode::None,
            fog: Fog {
                is_enabled: false,
                depth: 0.,
                color: Default::default(),
            },
        };
        let address = texture.as_raw().addr() as u64;
        self.textures.push(texture);
        PipelineState {
            render_state,
            attributes: vec![],
            vertex_shader: self.compile_shader(vertex_entry, s!("vs_2_0")),
            pixel_shader: self.compile_shader(s!("pixel"), s!("ps_2_0")),
            textures: vec![TextureStage {
                texture: address,
                minify: TextureFilter::Linear,
                magnify: TextureFilter::Linear,
                mip: MipFilter::Linear,
                ..TextureStage::empty(0)
            }],
        }
    }

    pub fn compile_shader(&mut self, entry: PCSTR, profile: PCSTR) -> Arc<Shader> {
        let compiled = self
            .shader_code
            .entry(unsafe { entry.to_string() }.unwrap())
            .or_insert_with(|| compile_shader(SHADERS, entry, profile));
        let shader = Shader::parse(Blob::new(compiled.clone()));
        Arc::new(shader.unwrap())
    }
}
