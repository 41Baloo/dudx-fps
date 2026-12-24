use p101_mirror::{Mirror, plan::FramePlan};
use p101_scene::stream::*;
use std::{
    collections::HashMap,
    slice::from_ref,
    sync::{Arc, LazyLock},
};
use zerocopy::IntoBytes;

static VERTEX_BUFFER: LazyLock<Arc<Blob>> = LazyLock::new(|| Blob::new(vec![0; 12]));
static RIGID_SHADER: LazyLock<Arc<Blob>> =
    LazyLock::new(|| Blob::new(TestShader::vertex(&[("g_ViewProj", 4), ("g_World", 4)])));
static SKINNED_SHADER: LazyLock<Arc<Blob>> = LazyLock::new(|| {
    let constants = [
        ("g_ViewProj", 4),
        ("g_World", 4),
        ("g_SkinBoneMatrix3", 180),
    ];
    Blob::new(TestShader::vertex(&constants))
});
static PIXEL_SHADER: LazyLock<Arc<Blob>> = LazyLock::new(|| Blob::new(TestShader::pixel(&[])));

/// Turns the x-axis to the y-axis.
pub const QUARTER_TURN: [[f32; 3]; 3] = [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]];

pub fn translated_x(x: f32) -> Transform {
    translated([x, 0., 0.])
}

pub fn translated(translation: [f32; 3]) -> Transform {
    Transform {
        rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        translation,
        scale: 1.,
    }
}

pub fn bound(center: [f32; 3], radius: f32) -> BoundingSphere {
    BoundingSphere { center, radius }
}

/// A particle that draws this child of its system.
pub fn particle(master: NodeId, position: [f32; 3], scale: f32) -> Particle {
    Particle {
        child_slot: master.slot as u16,
        position,
        scale,
        angle: 0.,
        axis: [0., 0., 1.],
        age: 0.,
    }
}

/// Assembles compiled shaders that have a constant table and no code.
pub struct TestShader;

impl TestShader {
    const HEADER_SIZE: usize = 28;
    const ENTRY_SIZE: usize = 20;
    const INTEGER: u32 = 1;
    const FLOAT: u32 = 2;
    const SAMPLER: u32 = 3;
    pub const VERTEX: u32 = 0xfffe_0300;
    pub const PIXEL: u32 = 0xffff_0300;

    /// Each constant has a name and a number of registers.
    pub fn vertex(constants: &[(&str, u32)]) -> Vec<u8> {
        Self::with_floats(Self::VERTEX, constants)
    }

    pub fn pixel(constants: &[(&str, u32)]) -> Vec<u8> {
        Self::with_floats(Self::PIXEL, constants)
    }

    fn with_floats(version: u32, constants: &[(&str, u32)]) -> Vec<u8> {
        let constants = constants.iter();
        let constants = constants.map(|&(name, count)| (name, Self::FLOAT, count));
        Self::assemble(version, &constants.collect::<Vec<_>>())
    }

    /// A vertex shader with a count for a loop.
    pub fn with_integer() -> Vec<u8> {
        Self::assemble(Self::VERTEX, &[("Count", Self::INTEGER, 1)])
    }

    /// A shader that reads the texture of stage 0.
    pub fn with_texture(version: u32) -> Vec<u8> {
        Self::assemble(version, &[("Base", Self::SAMPLER, 1)])
    }

    fn assemble(version: u32, constants: &[(&str, u32, u32)]) -> Vec<u8> {
        let (mut entries, mut names) = (vec![], vec![]);
        let names_offset = Self::HEADER_SIZE + constants.len() * Self::ENTRY_SIZE;
        let mut first_register = 0;
        for &(name, register_set, register_count) in constants {
            let name_offset = (names_offset + names.len()) as u32;
            let register = register_set | first_register << 16;
            entries.extend([name_offset, register, register_count, 0, 0]);
            names.extend(name.bytes().chain([0]));
            first_register += register_count;
        }
        names.resize(names.len().next_multiple_of(4), 0);
        let (header, count) = (Self::HEADER_SIZE as u32, constants.len() as u32);
        let header = [header, 0, version, count, header, 0, 0];
        let table = [b"CTAB", header.as_bytes(), entries.as_bytes(), &names].concat();
        let comment = 0xfffe | (table.len() as u32 / 4) << 16;
        [[version, comment].as_bytes(), &table, 0xffff_u32.as_bytes()].concat()
    }
}

/// Writes the records of a scene and plans its frames. The camera looks along the x-axis from the
/// origin.
pub struct TestScene {
    mirror: Mirror,
    pub stream: Vec<u8>,
    pub camera: Transform,
    pub frustum: Frustum,
    pub world: NodeId,
    pub frame_count: u64,
    pub frame_rate: f64,
    node_count: u32,
    /// All that a record may name.
    blobs: HashMap<BlobId, Arc<Blob>>,
}

impl TestScene {
    /// Sorts a blended mesh by its center.
    pub const CENTER: SortKey = SortKey {
        rank: 0,
        mode: SortMode::Center,
        adjust: 0,
    };

    pub fn new() -> Self {
        Self::in_epoch(1)
    }

    pub fn in_epoch(epoch: u32) -> Self {
        let mut scene = Self::empty(epoch);
        scene.world = scene.add_node(NodeKind::Node, None, translated_x(0.));
        scene
    }

    /// A scene without nodes.
    pub fn empty(epoch: u32) -> Self {
        let blobs = [
            &VERTEX_BUFFER,
            &RIGID_SHADER,
            &SKINNED_SHADER,
            &PIXEL_SHADER,
        ];
        let blobs = blobs.map(|blob| (blob.id, Arc::clone(blob)));
        let mut scene = Self {
            mirror: Mirror::new(2),
            stream: vec![],
            camera: translated_x(0.),
            frustum: Frustum {
                left: -1.,
                right: 1.,
                top: 0.75,
                bottom: -0.75,
                near: 1.,
                far: 150.,
            },
            world: NodeId::default(),
            frame_count: 0,
            frame_rate: 144.,
            node_count: 0,
            blobs: blobs.into(),
        };
        scene.send(SnapshotBegin {
            epoch: Epoch { number: epoch },
        });
        scene
    }

    pub fn send(&mut self, record: impl Encode) {
        record.write(&mut self.stream);
    }

    pub fn set_figure_visibility(&mut self, figure: NodeId, visibility: FigureVisibility) {
        self.send(FigureVisibilitySet { figure, visibility });
    }

    pub fn set_hidden(&mut self, node: NodeId, is_hidden: bool) {
        self.send(VisibilityChanged { node, is_hidden });
    }

    pub fn add_blob(&mut self, bytes: Vec<u8>) -> BlobId {
        let blob = Blob::new(bytes);
        let id = blob.id;
        self.blobs.insert(id, blob);
        id
    }

    pub fn vertex_buffer() -> BlobId {
        VERTEX_BUFFER.id
    }

    pub fn skinned_shader() -> BlobId {
        SKINNED_SHADER.id
    }

    /// Sends the geometry and state of a small mesh. Takes back one that was left to the game.
    pub fn send_mesh(&mut self, mesh: NodeId) {
        self.send(Self::point_mesh(mesh, 1.));
        self.send_state(mesh, |_| {});
    }

    pub fn set_local_transform(&mut self, node: NodeId, local: Transform) {
        let transforms = &[NodeTransform { node, local }];
        self.send(TransformsChanged { transforms });
    }

    pub fn attach(&mut self, node: NodeId, parent: NodeId, child_slot: u16) {
        self.send(NodeAttached {
            node,
            parent,
            child_slot,
        });
    }

    /// Adds a node after the other children of its parent. It has the same slot there as in its ID.
    pub fn add_node(&mut self, kind: NodeKind, parent: Option<NodeId>, local: Transform) -> NodeId {
        let node = NodeId::new(self.node_count, 1);
        self.node_count += 1;
        self.send(NodeCreated { node, kind });
        self.set_local_transform(node, local);
        if let Some(parent) = parent {
            self.attach(node, parent, node.slot as u16);
        }
        node
    }

    pub fn add_child(&mut self, parent: NodeId, x: f32) -> NodeId {
        self.add_node(NodeKind::Node, Some(parent), translated_x(x))
    }

    /// Adds empty nodes, enough for a group of their own.
    pub fn add_filler_nodes(&mut self, parent: NodeId) {
        for _ in 0..600 {
            self.add_child(parent, 0.);
        }
    }

    pub fn add_mesh(&mut self, parent: NodeId, x: f32) -> NodeId {
        let mesh = self.add_node(NodeKind::Mesh, Some(parent), translated_x(x));
        self.send_mesh(mesh);
        mesh
    }

    pub fn add_blended_mesh(&mut self, parent: NodeId, x: f32) -> NodeId {
        let mesh = self.add_mesh(parent, x);
        self.send_state(mesh, |state| {
            state.render_state.sort_key = Some(Self::CENTER)
        });
        mesh
    }

    pub fn add_skinned_mesh(&mut self, parent: NodeId, bones: &[NodeId]) -> NodeId {
        let mesh = self.add_mesh(parent, 0.);
        let bones: Vec<_> = bones.iter().map(|&bone| (bone, Some(1.))).collect();
        self.send_skin(mesh, self.skin_root(), &bones);
        self.send_state(mesh, |state| state.vertex_shader = SKINNED_SHADER.id);
        mesh
    }

    pub fn add_particle_system(&mut self) -> NodeId {
        self.add_node(NodeKind::ParticleSystem, Some(self.world), translated_x(0.))
    }

    pub fn point_mesh(mesh: NodeId, radius: f32) -> Mesh<'static> {
        const POINT: SubmeshRange = SubmeshRange { start: 0, count: 1 };
        const STRIDE: U16 = U16::new(12);
        Mesh {
            mesh,
            primitive: Primitive::TriangleList,
            submesh_count: 1,
            bound: Some(bound([0.; 3], radius)),
            strides: &[STRIDE],
            elements: &[],
            buffers: from_ref(&VERTEX_BUFFER.id),
            submesh_ranges: &[POINT],
            skin: None,
            bones: &[],
            bone_bounds: &[],
            palette_ranges: &[],
            palette_bones: &[],
        }
    }

    /// Sends a point mesh with these bones, each with the radius of its bound, or `None` if it does not
    /// count for the bound of the mesh.
    pub fn send_skin(&mut self, mesh: NodeId, root: SkinRoot, bones: &[(NodeId, Option<f32>)]) {
        let bone_bounds = bones.iter().map(|&(_, radius)| BoneBound {
            sphere: bound([0.; 3], radius.unwrap_or(1.)),
            is_included: radius.is_some(),
        });
        let palette: Vec<_> = (0..bones.len() as u16).map(U16::new).collect();
        let nodes: Vec<_> = bones.iter().map(|&(node, _)| node).collect();
        self.send(Mesh {
            bound: None,
            skin: Some(root),
            bones: &Self::bones(&nodes),
            bone_bounds: &bone_bounds.collect::<Vec<_>>(),
            palette_ranges: &Self::submesh_ranges(&[(0, bones.len() as u32)]),
            palette_bones: &palette,
            ..Self::point_mesh(mesh, 0.)
        });
    }

    pub fn submesh_ranges(ranges: &[(u32, u32)]) -> Vec<SubmeshRange> {
        let to_range = |&(start, count): &(u32, u32)| SubmeshRange { start, count };
        ranges.iter().map(to_range).collect()
    }

    pub fn skin_root(&self) -> SkinRoot {
        SkinRoot {
            node: self.world,
            root_to_skin: translated_x(0.),
        }
    }

    pub fn bones(bones: &[NodeId]) -> Vec<Bone> {
        let bones = bones.iter().map(|&node| Bone {
            node,
            skin_to_bone: translated([0., -0.1, 0.]),
        });
        bones.collect()
    }

    pub fn send_state<'a>(
        &mut self,
        mesh: NodeId,
        change: impl FnOnce(&mut MeshPipelineState<'a>),
    ) {
        let mut state = MeshPipelineState {
            mesh,
            vertex_shader: RIGID_SHADER.id,
            pixel_shader: PIXEL_SHADER.id,
            texture_stages: &[],
            attributes: &[],
            render_state: RenderState {
                alpha_blend: AlphaBlend {
                    is_enabled: false,
                    source: BlendFactor::SourceAlpha,
                    destination: BlendFactor::InverseSourceAlpha,
                },
                sort_key: None,
                alpha_test: None,
                depth_test: Some(CompareFunction::LessOrEqual),
                is_depth_written: false,
                culling: CullMode::Clockwise,
                fog: Fog {
                    is_enabled: true,
                    depth: 0.5,
                    color: Color::default(),
                },
            },
        };
        change(&mut state);
        self.send(state);
    }

    /// Returns all records sent through this frame.
    pub fn finish_frame(&mut self) -> Vec<u8> {
        self.frame_count += 1;
        let camera = Camera {
            world: self.camera,
            frustum: self.frustum,
            is_orthographic: false,
        };
        self.send(Frame {
            number: self.frame_count,
            timestamp: self.frame_count * 7_000,
            time: self.frame_count as f64 / self.frame_rate,
            camera,
            world_root: self.world,
        });
        std::mem::take(&mut self.stream)
    }

    pub fn advance_with(&mut self, records: &[u8]) -> Result<Option<FramePlan>, ParseError> {
        self.mirror.receive_blobs(self.blobs_of(records));
        self.mirror.receive(records);
        self.mirror.advance()
    }

    /// Returns the blobs that the records name, in the same order.
    pub fn blobs_of(&self, records: &[u8]) -> Vec<Arc<Blob>> {
        let mut blobs = vec![];
        for record in RecordReader::new(records) {
            match record.unwrap() {
                Record::Mesh(mesh) => blobs.extend(mesh.buffers),
                Record::MeshPipelineState(state) => {
                    blobs.extend([state.vertex_shader, state.pixel_shader]);
                }
                _ => {}
            }
        }
        blobs.iter().map(|id| self.blobs[id].clone()).collect()
    }

    pub fn plan(&mut self) -> FramePlan {
        let records = self.finish_frame();
        self.advance_with(&records).unwrap().unwrap()
    }

    pub fn plan_with_particles(&mut self, system: NodeId, particles: &[Particle]) -> FramePlan {
        self.send(Particles {
            system,
            bound: bound([10., 0., 0.], 1.),
            world: translated_x(10.),
            has_rotations: false,
            particles,
        });
        self.plan()
    }
}
