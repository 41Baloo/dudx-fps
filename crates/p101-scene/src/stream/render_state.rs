use super::record::{fields, values};
use std::fmt;

fields! {
    pub struct RenderState {
        pub alpha_blend: AlphaBlend,
        /// `None` for an opaque mesh.
        pub sort_key: Option<SortKey>,
        pub alpha_test: Option<AlphaTest>,
        /// `None` if the mesh neither tests nor writes depth. One that only writes it has
        /// [`CompareFunction::Always`].
        pub depth_test: Option<CompareFunction>,
        pub is_depth_written: bool,
        pub culling: CullMode,
        pub fog: Fog,
    }
}

values! {
    #[derive(Default)]
    pub struct Color {
        pub red: f32,
        pub green: f32,
        pub blue: f32,
    }

    #[derive(Default)]
    pub struct Material {
        pub ambient: Color,
        pub diffuse: Color,
        pub specular: Color,
        pub emissive: Color,
        pub power: f32,
        pub alpha: f32,
    }

    pub struct Fog {
        pub is_enabled: bool,
        /// Share of the depth range of the camera that the fog covers, counted from the far plane.
        pub depth: f32,
        pub color: Color,
    }

    #[derive(Eq)]
    pub struct AlphaBlend {
        pub is_enabled: bool,
        pub source: BlendFactor,
        pub destination: BlendFactor,
    }

    /// The place of a mesh in the order of the blended ones.
    #[derive(Eq)]
    pub struct SortKey {
        /// Meshes of a higher rank come first.
        pub rank: i8,
        pub mode: SortMode,
        /// Subtracted from depth to draw the mesh later.
        pub adjust: u16,
    }

    /// The depth of a mesh that the game sorts by, numbered as in the engine's sort key.
    #[derive(Eq)]
    pub enum SortMode {
        Center = 0,
        Furthest = 1,
        Nearest = 2,
        /// As [`Self::Center`], but nearer by a distance of 1.
        Off = 3,
        /// Before all others of its rank.
        First = 4,
        /// After all others of its rank.
        Last = 5,
    }

    /// Numbered like `D3DBLEND`.
    #[derive(Eq)]
    pub enum BlendFactor {
        Zero = 1,
        One = 2,
        SourceColor = 3,
        InverseSourceColor = 4,
        SourceAlpha = 5,
        InverseSourceAlpha = 6,
        DestinationAlpha = 7,
        InverseDestinationAlpha = 8,
        DestinationColor = 9,
        InverseDestinationColor = 10,
        SourceAlphaSaturated = 11,
    }

    #[derive(Eq)]
    pub struct AlphaTest {
        pub comparison: CompareFunction,
        pub reference: u8,
    }

    /// Numbered like `D3DCMPFUNC`.
    #[derive(Eq)]
    pub enum CompareFunction {
        Never = 1,
        Less = 2,
        Equal = 3,
        LessOrEqual = 4,
        Greater = 5,
        NotEqual = 6,
        GreaterOrEqual = 7,
        Always = 8,
    }

    /// Numbered like `D3DCULL`.
    #[derive(Eq)]
    pub enum CullMode {
        None = 1,
        Clockwise = 2,
        CounterClockwise = 3,
    }

    #[derive(Eq, Default)]
    pub struct TextureStage {
        pub stage: u32,
        /// Address of the game's Direct3D texture object, or zero if the stage is empty.
        pub texture: u64,
        pub minify: TextureFilter,
        pub magnify: TextureFilter,
        pub mip: MipFilter,
        pub anisotropy: u16,
        pub is_u_clamped: bool,
        pub is_v_clamped: bool,
    }

    /// Numbered like `D3DTEXTUREFILTERTYPE`.
    #[derive(Eq, Default)]
    pub enum TextureFilter {
        #[default]
        Point = 1,
        Linear = 2,
        Anisotropic = 3,
    }

    /// Numbered like `D3DTEXTUREFILTERTYPE`.
    #[derive(Eq, Default)]
    pub enum MipFilter {
        #[default]
        Off = 0,
        Point = 1,
        Linear = 2,
    }

    /// A value that a shader takes from the mesh's extra data of this name, or its default if the mesh has none.
    pub struct ShaderAttribute {
        pub name: AttributeName,
        pub value: f32,
    }

    /// A zero-padded ASCII name.
    #[derive(Eq)]
    pub struct AttributeName {
        bytes: [u8; 16],
    }

    /// The rows of a matrix that turn a coordinate into the U and the V of a texture.
    #[derive(Default)]
    pub struct TextureTransform {
        pub u: [f32; 3],
        pub v: [f32; 3],
    }

    pub struct Light {
        pub kind: LightKind,
        /// Factor for all its colors.
        pub dimmer: f32,
        pub ambient: Color,
        pub diffuse: Color,
        pub specular: Color,
        pub position: [f32; 3],
        /// Where a directional light shines, in the world. Zero for others.
        pub direction: [f32; 3],
        /// Constant, linear and quadratic attenuation of a point light. Zero for others.
        pub attenuation: [f32; 3],
    }

    #[derive(Eq)]
    pub enum LightKind {
        Ambient,
        Point,
        Directional,
    }
}

impl TextureStage {
    pub fn empty(stage: u32) -> Self {
        Self {
            stage,
            ..Self::default()
        }
    }

    /// Returns whether the stage has no texture. The engine clears such a stage and leaves its sampler states
    /// alone.
    pub fn is_empty(&self) -> bool {
        self.texture == 0
    }
}

impl From<[f32; 3]> for Color {
    fn from([red, green, blue]: [f32; 3]) -> Self {
        Self { red, green, blue }
    }
}

impl AttributeName {
    /// Returns the name, or `None` if it is longer than 16 bytes.
    pub fn new(name: &[u8]) -> Option<Self> {
        let mut bytes = [0; _];
        bytes.get_mut(..name.len())?.copy_from_slice(name);
        Some(Self { bytes })
    }
}

impl fmt::Display for AttributeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = String::from_utf8_lossy(&self.bytes);
        f.write_str(name.trim_end_matches('\0'))
    }
}
