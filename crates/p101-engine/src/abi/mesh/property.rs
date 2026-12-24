use super::TexturingProperty;
use crate::abi::structs::structs;

structs! {
    /// The material, the texture, the fog and the other properties that a mesh is drawn with.
    PropertyState {
        0x10 pub alpha: *mut AlphaProperty,
        0x20 pub fog: *mut FogProperty,
        0x28 pub material: *mut MaterialProperty,
        0x38 pub shade: *mut PropertyFlags,
        0x48 pub stencil: *mut StencilProperty,
        0x50 pub texturing: *mut TexturingProperty,
        0x60 pub wireframe: *mut PropertyFlags,
        0x68 pub depth: *mut DepthProperty,
    }

    PropertyFlags {
        0x30 pub flags: u16,
    }

    /// How a mesh is blended, and which pixels its alpha leaves out. The factors and the comparison
    /// have numbers of the engine, not Direct3D's.
    AlphaProperty {
        0x30 pub flags: u16,
        0x32 pub reference: u8,
    }

    /// Whether a mesh is tested against the depth buffer and written to it. The comparison has a
    /// number of the engine, not Direct3D's.
    DepthProperty {
        0x30 pub flags: u16,
    }

    /// The stencil test, and which sides of the triangles are left out.
    StencilProperty {
        0x30 pub flags: u16,
    }

    FogProperty {
        0x30 pub flags: u16,
        /// Share of the distance between the near and the far plane that the fog covers, counted
        /// from the far plane.
        0x34 pub depth: f32,
        0x38 pub color: [f32; 3],
    }

    MaterialProperty {
        0x34 pub ambient: [f32; 3],
        0x40 pub diffuse: [f32; 3],
        0x4c pub specular: [f32; 3],
        0x58 pub emissive: [f32; 3],
        0x64 pub power: f32,
        0x68 pub alpha: f32,
    }
}

impl PropertyFlags {
    pub fn is_on(&self) -> bool {
        self.flags & 1 != 0
    }
}

impl AlphaProperty {
    pub fn is_blended(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn source_factor(&self) -> u16 {
        self.flags >> 1 & 0xf
    }

    pub fn destination_factor(&self) -> u16 {
        self.flags >> 5 & 0xf
    }

    pub fn is_tested(&self) -> bool {
        self.flags >> 9 & 1 != 0
    }

    pub fn comparison(&self) -> u16 {
        self.flags >> 10 & 7
    }
}

impl DepthProperty {
    pub fn is_tested(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn is_written(&self) -> bool {
        self.flags >> 1 & 1 != 0
    }

    pub fn comparison(&self) -> u16 {
        self.flags >> 2 & 0xf
    }
}

impl StencilProperty {
    pub const CULL_BY_DEFAULT: u16 = 0;
    pub const CULL_CLOCKWISE: u16 = 1;
    pub const CULL_COUNTER_CLOCKWISE: u16 = 2;

    pub fn is_on(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn culling(&self) -> u16 {
        self.flags >> 10 & 3
    }
}

impl FogProperty {
    pub fn is_on(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn is_linear(&self) -> bool {
        self.flags >> 1 & 3 == 0
    }
}

impl MaterialProperty {
    /// Returns whether the engine draws the mesh with the blended ones, whatever its alpha property
    /// says.
    pub fn is_see_through(&self) -> bool {
        self.alpha < 1.
    }
}
