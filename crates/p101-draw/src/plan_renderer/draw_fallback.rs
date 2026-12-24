use windows::core::HRESULT;

/// Why we cannot draw a mesh. What failed in Direct3D is tried again within about a second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum DrawFallback {
    #[error("its resources are not created yet")]
    NotCreatedYet,
    #[error("one of its textures has not been set by the game yet")]
    MissingTexture,
    #[error("its vertices or indices are out of bounds")]
    OutOfBounds,
    #[error("the mesh is over 32 MB")]
    MeshTooLarge,
    #[error("there are more particle quads than 16-bit indices reach")]
    TooManyQuads,
    #[error("it has no indices, and we compare only indexed draws")]
    Unindexed,
    #[error("it has no vertices or triangles")]
    Empty,
    #[error("its bone indices have an unknown format")]
    UnknownBoneIndexFormat,
    #[error("the mesh has bones, but its vertices name none")]
    MissingBoneIndices,
    #[error("a submesh has more bones than its shader has room for")]
    PaletteTooLarge,
    #[error("a vertex names a bone outside the submesh's palette")]
    BoneOutsidePalette,
    #[error("Direct3D: {0}")]
    Direct3D(HRESULT),
}

impl From<windows::core::Error> for DrawFallback {
    fn from(error: windows::core::Error) -> Self {
        Self::Direct3D(error.code())
    }
}
