//! The records of the scene and the queue that carries them from the game's thread to the mirror's.

#![forbid(unsafe_code)]

mod blob;
mod mesh;
mod particles;
mod queue;
mod record;
mod render_state;
mod scene;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use blob::MADE_ON_THREAD;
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
/// The `u16` for the lists of a record, which may lie at any address.
pub use zerocopy::little_endian::U16;

record::records! {
    /// Replaces the previous snapshot and all changes to it.
    SnapshotBegin { epoch: Epoch, }

    NodeCreated { node: NodeId, kind: NodeKind, }
    /// Removes a node. Its children are destroyed before it.
    NodeDestroyed { node: NodeId, }
    /// Attaches a new node to its parent. Sent once, after all nodes that were below it when it was read.
    NodeAttached { node: NodeId, parent: NodeId, child_slot: u16, }
    /// The transforms of new nodes and of those that have moved. One that nothing in view depends on may be old, and the
    /// first move of a node that had rested can come late.
    TransformsChanged<'a> { transforms: &'a [NodeTransform], }
    VisibilityChanged { node: NodeId, is_hidden: bool, }
    /// `None` leaves the billboard to the game.
    BillboardModeSet { node: NodeId, mode: Option<BillboardMode>, }
    /// Sets how the figure that begins at this node is shown.
    FigureVisibilitySet { figure: NodeId, visibility: FigureVisibility, }

    /// The geometry of a mesh, in place of what was sent for it before. Empty for a quad system, whose vertices the
    /// draw thread makes.
    Mesh<'a> {
        mesh: NodeId,
        primitive: Primitive,
        submesh_count: u32,
        /// `None` when bone or particle bounds determine visibility.
        bound: Option<BoundingSphere>,
        /// Byte stride of each vertex stream.
        strides: &'a [U16],
        elements: &'a [VertexElement],
        /// Vertex buffers in stream order, then the 16-bit index buffer if there is one more buffer than
        /// `strides`.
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
    /// The shaders, textures and render state of a mesh, in place of what was sent for it before.
    MeshPipelineState<'a> {
        mesh: NodeId,
        vertex_shader: BlobId,
        pixel_shader: BlobId,
        texture_stages: &'a [TextureStage],
        attributes: &'a [ShaderAttribute],
        render_state: RenderState,
    }
    /// What the shader takes from the mesh and the game may change in every frame.
    MeshInputs {
        mesh: NodeId,
        lights: LightListId,
        material: Material,
        /// The one that all its texture maps with a transform share. `None` if there is none or they differ.
        texture_transform: Option<TextureTransform>,
        /// Turns world directions into coordinates of its environment map, before 0.5 is added. `None` if it
        /// has none.
        environment_projection: Option<TextureTransform>,
    }
    /// Leaves the mesh to the game until all its data is sent again.
    MeshDrawnByGame { mesh: NodeId, }

    /// The lights that are on, for the meshes that share the list. Replaces what was sent for it before.
    LightList<'a> { list: LightListId, lights: &'a [Light], }
    LightListReleased { list: LightListId, }

    /// The live particles of a system, for the [`Frame`] that follows.
    Particles<'a> {
        system: NodeId,
        /// The bound of all particles together, in the world.
        bound: BoundingSphere,
        /// From the space of the particles to the world.
        world: Transform,
        /// Whether the particles have rotations of their own. If not, each takes that of its master.
        has_rotations: bool,
        particles: &'a [Particle],
    }
    /// The live quads of a system, for the [`Frame`] that follows.
    QuadParticles<'a> {
        system: NodeId,
        /// The bound of all quads together, in the world.
        bound: BoundingSphere,
        /// From the space of the particles to the world.
        world: Transform,
        particles: &'a [QuadParticle],
    }
    /// Asks for a plan of the scene as sent so far.
    Frame {
        number: u64,
        /// Nanoseconds on the [`MonotonicClock`](crate::extract::MonotonicClock) when it was sent.
        timestamp: u64,
        /// Seconds on the game's clock.
        time: f64,
        camera: Camera,
        /// Drawn with everything below it.
        world_root: NodeId,
    }
}
