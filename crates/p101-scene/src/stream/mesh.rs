use super::{
    record::values,
    scene::{BoundingSphere, NodeId, Transform},
};

values! {
    #[derive(Eq, Default)]
    pub enum Primitive {
        #[default]
        TriangleList = 4,
        TriangleStrip = 5,
    }

    /// The vertices, indices or palette entries that a submesh uses.
    pub struct SubmeshRange {
        pub start: u32,
        pub count: u32,
    }

    #[derive(Eq, Hash)]
    pub struct VertexElement {
        pub stream: u8,
        pub semantic: Semantic,
        pub semantic_index: u8,
        /// Whether it holds the value before skinning.
        pub is_bind_pose: bool,
        pub format: VertexFormat,
        pub offset: u16,
    }

    /// Numbered like `D3DDECLUSAGE`.
    #[derive(Eq, Hash)]
    pub enum Semantic {
        Position = 0,
        BlendWeight = 1,
        BlendIndices = 2,
        Normal = 3,
        PointSize = 4,
        TexCoord = 5,
        Tangent = 6,
        Binormal = 7,
        Color = 10,
    }

    /// Numbered like `D3DDECLTYPE`.
    #[derive(Eq, Hash)]
    pub enum VertexFormat {
        Float2 = 1,
        Float3 = 2,
        Float4 = 3,
        D3dColor = 4,
        UByte4 = 5,
    }

    /// The node that the bones of a skin move relative to.
    pub struct SkinRoot {
        pub node: NodeId,
        pub root_to_skin: Transform,
    }

    pub struct Bone {
        pub node: NodeId,
        pub skin_to_bone: Transform,
    }

    /// The bound of the vertices that a bone moves.
    pub struct BoneBound {
        pub sphere: BoundingSphere,
        /// Whether it counts for the bound of the whole mesh.
        pub is_included: bool,
    }
}

impl VertexFormat {
    /// Returns the size in bytes.
    pub const fn size(self) -> u32 {
        match self {
            Self::Float4 => 16,
            Self::Float3 => 12,
            Self::Float2 => 8,
            Self::D3dColor | Self::UByte4 => 4,
        }
    }
}
