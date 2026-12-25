//! The records of the scene and the queue that carries them from the game's thread to the mirror's.

#![forbid(unsafe_code)]

mod blob;
mod mesh;
mod particles;
mod queue;
mod record;
mod render_state;
mod scene;

pub use blob::{Blob, BlobId};
pub use mesh::{
    Bone, BoneBound, Primitive, Semantic, SkinRoot, SubmeshRange, VertexElement, VertexFormat,
};
pub use particles::{Particle, QuadParticle};
pub(crate) use queue::QueueFull;
pub use queue::{MirrorFailed, StreamReceiver, StreamSender};
pub use record::{Encode, ParseError, RecordReader};
pub use render_state::{
    AlphaBlend, AlphaTest, AttributeName, BlendFactor, Color, CompareFunction, CullMode, Fog,
    Light, LightKind, Material, MipFilter, RenderState, ShaderAttribute, SortKey, SortMode,
    TextureFilter, TextureStage, TextureTransform,
};
pub use scene::{
    BillboardMode, BoundingSphere, Camera, Epoch, FigureVisibility, Frustum, LightListId, NodeId,
    NodeKind, NodeTransform, Transform,
};
pub use zerocopy::little_endian::U16;

record::records! {
    SnapshotBegin { epoch: Epoch, }

    NodeCreated { node: NodeId, kind: NodeKind, }
    /// Its children are destroyed before it.
    NodeDestroyed { node: NodeId, }
    /// Sent once, after all nodes that were below it when it was read.
    NodeAttached { node: NodeId, parent: NodeId, child_slot: u16, }
    /// A transform that nothing in view depends on may be old, and the first move of a node that
    /// had rested can come late.
    TransformsChanged<'a> { transforms: &'a [NodeTransform], }
    VisibilityChanged { node: NodeId, is_hidden: bool, }
    /// `None` leaves the billboard to the game.
    BillboardModeSet { node: NodeId, mode: Option<BillboardMode>, }
    FigureVisibilitySet { figure: NodeId, visibility: FigureVisibility, }

    /// Empty for a quad system, whose vertices the draw thread makes.
    Mesh<'a> {
        mesh: NodeId,
        primitive: Primitive,
        submesh_count: u32,
        /// `None` when bone or particle bounds determine visibility.
        bound: Option<BoundingSphere>,
        strides: &'a [U16],
        elements: &'a [VertexElement],
        /// One vertex buffer per stride, then the 16-bit index buffer if there is one.
        buffers: &'a [BlobId],
        /// The ranges of all submeshes in the first buffer, then those in the second, and so on.
        submesh_ranges: &'a [SubmeshRange],
        skin: Option<SkinRoot>,
        bones: &'a [Bone],
        /// One per bone when there is no mesh bound.
        bone_bounds: &'a [BoneBound],
        /// The part of `palette_bones` of each submesh.
        palette_ranges: &'a [SubmeshRange],
        /// The index in `bones` for each entry of the palettes.
        palette_bones: &'a [U16],
    }
    MeshPipelineState<'a> {
        mesh: NodeId,
        vertex_shader: BlobId,
        pixel_shader: BlobId,
        texture_stages: &'a [TextureStage],
        attributes: &'a [ShaderAttribute],
        render_state: RenderState,
    }
    MeshInputs {
        mesh: NodeId,
        lights: LightListId,
        material: Material,
        /// `None` if its texture maps have no transform or different ones.
        texture_transform: Option<TextureTransform>,
        /// Turns world directions into coordinates of its environment map, before 0.5 is added.
        environment_projection: Option<TextureTransform>,
    }
    /// Until all its data is sent again.
    MeshDrawnByGame { mesh: NodeId, }

    LightList<'a> { list: LightListId, lights: &'a [Light], }
    LightListReleased { list: LightListId, }

    Particles<'a> {
        system: NodeId,
        bound: BoundingSphere,
        world: Transform,
        /// If not, each particle takes the rotation of its master.
        has_rotations: bool,
        particles: &'a [Particle],
    }
    QuadParticles<'a> {
        system: NodeId,
        bound: BoundingSphere,
        world: Transform,
        particles: &'a [QuadParticle],
    }
    Frame {
        number: u64,
        /// Nanoseconds on the [`MonotonicClock`](crate::extract::MonotonicClock) when it was sent.
        timestamp: u64,
        /// Seconds on the game's clock.
        time: f64,
        camera: Camera,
        world_root: NodeId,
    }
}
