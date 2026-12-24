//! The types of meshes and of what they are drawn with, as they lie in memory.

mod light;
mod property;
mod shader;
mod texture;

pub use {light::*, property::*, shader::*, texture::*};

use super::{
    Material, Mesh, MeshModifier, Name, Node,
    structs::{dense_structs, structs},
};

structs! {
    /// The part of a [`Mesh`] that says how it is drawn.
    MeshDrawState at 0xe0 in Mesh {
        0xe0 pub properties: *mut PropertyState,
        0xe8 pub effects: *mut EffectState,
        0xf0 pub material_instances: *mut MaterialInstance,
        0xfc pub material_instance_count: u32,
        /// The index of the instance that the mesh is drawn with, or `u32::MAX`.
        0x100 pub active_material_instance: u32,
        /// Whether the engine checks before every draw that the shader still fits, and picks another
        /// if not.
        0x104 pub picks_shader_per_draw: u8,
        0x118 pub streams: *mut *mut StreamReference,
        0x124 pub stream_count: u32,
        0x140 pub modifiers: [*mut MeshModifier; 8],
        0x188 pub is_instanced: u8,
        0x189 pub enabled_modifiers: u8,
        0x18a pub modifier_count: u8,
        0x18c pub primitive: u32,
        0x194 pub submesh_count: u16,
    }

    /// A material of a mesh, with the shader that the engine has picked for it.
    MaterialInstance {
        0x00 pub shader: *mut Shader,
        0x08 pub material: *mut Material,
        0x48 pub state: u32,
    }

    StreamReference {
        0x00 pub stream: *mut DataStream,
        /// For each submesh the index of its region in the stream.
        0x08 pub region_indices: *mut u16,
        0x10 pub semantics: *mut Semantic,
        0x18 pub is_per_instance: u8,
    }

    Semantic {
        0x00 pub name: *mut Name,
        0x08 pub index: u32,
    }

    /// A buffer of vertices, indices or other data of meshes. `stride` and `size` are in bytes.
    DataStream {
        0x20 pub regions: *mut DataRegion,
        0x30 pub elements: *mut DataElement,
        0x3c pub element_count: u32,
        0x40 pub stride: u32,
        0x48 pub size: u32,
        0x4c pub kind: u32,
        0x50 pub access: u8,
        0x52 pub is_locked: u8,
        0x54 pub has_no_stride: u8,
        /// The bytes in the memory of the process. Null once the engine has uploaded a static
        /// stream and freed them.
        0x60 pub system_copy: *mut u8,
    }

    /// The skin of a mesh. Thirteen floats are a [`Transform`](super::Transform), field by field.
    SkinningModifier {
        0x30 pub flags: u16,
        0x34 pub bone_count: u32,
        0x38 pub root_parent: *mut Node,
        0x40 pub root_parent_to_skin: [f32; 13],
        0x78 pub bones: *mut *mut Node,
        0x88 pub skin_to_bone: *mut [f32; 13],
        /// The bounding spheres of the bones, if [`Self::has_bone_bounds`].
        0x98 pub bone_bounds: *mut [f32; 4],
    }

    /// The particles of a system that are on show, as arrays with `count` entries each. An array
    /// that the system does not have is null. They are right for a frame only after its
    /// [`ParticleLayout::complete`](crate::ParticleLayout::complete). The angles are in radians, and a
    /// particle is as large as its size times its scale.
    ParticleArrays at 0x1d8 in Node {
        0x1d8 pub count: u32,
        0x230 pub positions: *mut [f32; 3],
        0x240 pub ages: *mut f32,
        /// The bits [`Self::MASTER_MASK`] are the index of the particle's master.
        0x258 pub generations: *mut u32,
        0x260 pub sizes: *mut f32,
        0x268 pub scales: *mut f32,
        0x270 pub colors: *mut u32,
        0x278 pub angles: *mut f32,
        0x288 pub axes: *mut [f32; 3],
        /// The node above the trees of all particles. It is nobody's child, so a walk through the
        /// scene does not find it.
        0x2a8 pub tree_parent: *mut Node,
    }
}

dense_structs! {
    /// The part of a [`DataStream`] that a submesh uses. Both numbers count entries of the stream.
    #[derive(Clone, Copy)]
    DataRegion {
        pub start: u32,
        pub count: u32,
    }

    #[derive(Clone, Copy)]
    DataElement {
        pub offset: u32,
        /// The low byte is one of the constants below, such as [`Self::FLOAT3`].
        pub format: u32,
    }
}

impl DataElement {
    pub const UBYTE4: u8 = 8;
    pub const FLOAT2: u8 = 54;
    pub const FLOAT3: u8 = 55;
    pub const FLOAT4: u8 = 56;
    pub const D3DCOLOR: u8 = 60;
}

impl MeshDrawState {
    pub const TRIANGLE_LIST: u32 = 0;
    pub const TRIANGLE_STRIP: u32 = 1;

    /// Returns the modifiers that are switched on, or `None` if there are more than the array
    /// holds.
    pub fn active_modifiers(&self) -> Option<impl Iterator<Item = *mut MeshModifier>> {
        let modifiers = self.modifiers.get(..self.modifier_count.into())?;
        let is_active = |index: usize| self.enabled_modifiers >> index & 1 != 0;
        let modifiers = modifiers.iter().enumerate();
        Some(modifiers.filter_map(move |(index, modifier)| is_active(index).then_some(*modifier)))
    }
}

impl MaterialInstance {
    const SHADER_PICKED: u32 = 2;

    /// Returns whether the engine has picked a shader and nothing has changed since.
    pub fn has_shader(&self) -> bool {
        self.state == Self::SHADER_PICKED && !self.shader.is_null()
    }
}

impl DataStream {
    pub const STATIC: u8 = 1 << 1;
    const VOLATILE: u8 = 1 << 3;
    const GPU_READ: u8 = 1 << 4;
    pub const INDICES: u32 = 0;
    pub const VERTICES: u32 = 1;
    /// Streams used for other data such as submesh bone palettes.
    pub const USER: u32 = 3;
    /// The two bits for writing in the `lock_flags` of [`UnlockStream`](super::UnlockStream), that of
    /// the game and that of its tools.
    pub const WRITE_LOCKS: u8 = 1 << 1 | 1 << 3;

    pub fn is_static(&self) -> bool {
        self.access & Self::STATIC != 0
    }

    pub fn is_volatile(&self) -> bool {
        self.access & Self::VOLATILE != 0
    }

    pub fn is_gpu_readable(&self) -> bool {
        self.access & Self::GPU_READ != 0
    }
}

impl SkinningModifier {
    pub fn is_skinned_on_cpu(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn has_bone_bounds(&self) -> bool {
        self.flags >> 1 & 1 != 0
    }
}

impl ParticleArrays {
    pub const MASTER_MASK: u32 = 0xfff;

    /// Returns whether each particle has a rotation of its own, not that of its master.
    pub fn has_rotations(&self) -> bool {
        !self.angles.is_null() && !self.axes.is_null()
    }
}
