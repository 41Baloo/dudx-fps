use crate::extract::{ExtractError, buffer_copies::MissingCopy, error::MAX_KINDS};
use p101_hooks::{Address, ClassName};
use std::fmt::{Display, Formatter, Result as FmtResult};

/// Declares reasons why the game draws something, each with its text for the log. The detail of a variant is
/// the example in that text.
macro_rules! fallbacks {
    ($(
        $(#[$note:meta])*
        $name:ident $prefix:literal { $($variant:ident $(($detail:ident: $type:ty))?: $message:literal,)+ }
    )+) => {$(
        $(#[$note])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum $name {
            $($variant $(($type))?,)+
        }

        const _: () = assert!([$(stringify!($variant)),+].len() <= MAX_KINDS);

        impl Display for $name {
            fn fmt(&self, formatter: &mut Formatter<'_>) -> FmtResult {
                match self {
                    $(Self::$variant $(($detail))? => {
                        formatter.write_str(concat!($prefix, " ", $message))?;
                        $(write!(formatter, ", e.g. {}", $detail)?;)?
                    })+
                }
                Ok(())
            }
        }
    )+};
}

fallbacks! {
    /// The reason why the game draws a mesh. `NoActiveShader` only makes it wait and is never logged.
    MeshFallback "mesh left to the game:" {
        NoActiveShader: "no active shader",
        ShaderChangesPerDraw: "shader that may change at every draw",
        UnknownShader(class: ClassName): "shader of an unknown class",
        MultiplePasses: "shader with more than one pass",
        IgnoredProperties: "shader that ignores the properties of the mesh",
        UnsupportedShaderStates: "shader with unsupported render states",
        UnsupportedShaderAttribute: "unsupported shader attribute",
        TooManyShaderAttributes: "too many shader attributes",
        UnsupportedProgramSize: "shader program empty or too large",
        TooManyTextureStages: "too many texture stages",
        GapInTextureStages: "gap in the texture stages",
        UnsupportedTextureEffect(number: u16): "unsupported texture effect number",
        UnsupportedEnvironmentMap: "environment map that is not a sphere map",
        TransformedStage: "texture stage with a transform of its own",
        TooManyTextureTransforms: "too many texture transforms",
        UnsupportedSamplerState: "unsupported sampler state",
        Stencil: "stencil enabled",
        WireframeOrFlatShading: "wireframe or flat shading",
        UnsupportedFog: "fog that is not linear",
        UnsupportedBlendFactor(number: u16): "unsupported blend factor number",
        UnsupportedComparison(number: u16): "unsupported comparison number",
        UnsupportedCulling(number: u32): "unsupported culling mode number",
        UnsupportedLight: "unsupported light",
        TooManyLights: "too many lights",
        TooManyLightLists: "too many different lists of lights",
        RequiresCamera: "only shown to a camera of a certain name",
        UnsupportedSortMode: "unsupported sort mode",
        MixedSortRanks: "particles that may have different sort ranks after a fade",
        Unsorted: "not sorted by the game yet",
        UnsupportedIndexSize(bytes: u32): "index size in bytes other than 2",
        UnsupportedPrimitive(number: u32): "unsupported primitive number",
        Empty: "no vertices or submeshes",
        InvalidBound: "invalid bounding sphere",
        UnknownBuffer(class: ClassName): "buffer of an unknown class",
        UnsupportedBuffer: "unsupported kind of buffer",
        SubmeshOutOfBounds: "submesh past the end of its buffer",
        ScatteredSubmeshes: "submeshes too far apart in a buffer",
        UnsupportedVertexFormat: "unsupported vertex format",
        UnsupportedSemanticIndex: "vertex element with an index over 255",
        ElementOutOfBounds: "vertex element past the end of its vertex",
        MissingStride: "vertex buffer without a stride",
        UnsupportedStride(bytes: u32): "unsupported size of a vertex in bytes",
        NotOnlyQuads: "particles that are not just quads facing the camera",
        VariesPerParticle: "drawn differently from particle to particle",
        VolatileBuffer: "volatile buffer",
        LargeDynamicBuffer: "dynamic buffer too large to copy after each change",
        NotCopied(cause: MissingCopy): "buffer without a copy",
        NotUploaded: "texture that the engine may still have to upload",
        ChangedMeanwhile: "data that changed while we read it",
        UnknownModifier(class: ClassName): "modifier of an unknown class",
        MultipleModifiers: "more than one modifier",
        CpuSkinning: "skinned on the CPU",
        Instanced: "hardware instancing",
        SkinWithoutBones: "skin without bones",
        MissingPalette: "skin without bone palettes",
        InvalidPalette: "bone palette that does not fit the skin",
        BoneNotInScene: "bone that is not in the scene yet",
        TooManyBones: "too many bones",
        TooManySubmeshes: "too many submeshes",
        TooManyBuffers: "too many buffers",
        TooManyElements: "too many vertex elements",
        TooManyProperties: "too many properties",
        TooManyExtraData: "too much extra data",
        TooManyWatchedValues: "too many values to compare",
        TooManyMeshes: "too many meshes sent",
        TooManyShaders: "too many shaders in one frame",
        ReadFailed(cause: ExtractError): "read failed",
    }

    /// The reason why the game draws a figure.
    FigureFallback "figure left to the game:" {
        UnknownBehavior(vtable: Address): "behavior with an unknown vtable",
        UnknownController: "unknown controller",
        TooManyTargets: "too many animation targets",
        TooManyBones: "too many bones",
        ObjectGone: "its game object is gone",
        AnimatedWithoutObject: "animated without a game object",
        InvalidFade: "fade alpha not finite",
        TooManySkeletons: "too many skeletons",
    }
}

impl<E: Into<ExtractError>> From<E> for MeshFallback {
    fn from(cause: E) -> Self {
        Self::ReadFailed(cause.into())
    }
}
