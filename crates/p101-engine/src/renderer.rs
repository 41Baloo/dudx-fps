use crate::{abi::*, layout::*, symbols::*};

const DRAW_MESH_SLOT: u32 = 0x2c8;

layout! {
    /// The engine's renderer, which draws through Direct3D 9.
    RendererLayout(code) {
        let [vtable] = code.function(DRAW_MESH).vtables(DRAW_MESH_SLOT)?;

        pub instance: Global<*mut Renderer> = code.at(draw_visible::INSTANCE).global()?,
        pub target: FieldOffset<Renderer, *mut TargetGroup> = FieldOffset::new(0x968),
        pub surface: FieldOffset<TargetGroup, *mut Surface> = FieldOffset::new(0x10),
        pub default_material: FieldOffset<Renderer, *mut Material> = FieldOffset::new(0x38),
        pub draw_mesh: Method<Renderer, DrawMesh> =
            code.function(DRAW_MESH).method(DRAW_MESH_SLOT)?,
        /// Uploads everything in the upload lists at the start of a frame.
        pub upload_all: Method<Renderer, UploadAll> =
            vtable.method(0x168, "41 57 48 83 EC 40")?,
        /// New meshes and new textures. A draw uploads what is missing.
        pub upload_lists: FieldOffset<Renderer, [UploadList; 2]> = FieldOffset::new(0x568),
        /// The critical section that loaders hold while they add to the lists.
        pub upload_lock: FieldOffset<Renderer, UploadLock> = FieldOffset::new(0x88),
    }
}

layout! {
    /// The accumulator draws the opaque meshes at once. It collects the blended ones and draws them
    /// last, sorted.
    AccumulatorLayout(code) {
        let [vtable] = code.function(REGISTER).vtables(0xa0)?;

        /// Draws the collected meshes, from the last of the sorted ones to the first.
        pub finish: Method<Accumulator, SimpleMethod<Accumulator>> =
            vtable.method(0x98, msvc!(code,
                [14.29] "48 89 5C 24 10 48 89 6C 24 18 48 89 74 24 20",
                [14.20] "48 8B C4 57 41 54 41 55 41 56 41 57 48 81 EC B0 00",
            ))?,
        /// The index in [`Self::sorted_depths`] of the mesh that [`Self::finish`] draws at the
        /// moment.
        pub sorted_index: FieldOffset<Accumulator, u32> = FieldOffset::new(0x50),
        /// The depths of the collected meshes, in ascending order once [`Self::finish`] has begun.
        pub sorted_depths: FieldOffset<Accumulator, *mut f32> = FieldOffset::new(0x48),
    }
}

signatures! {
    DRAW_VISIBLE = "
        48 8B 5E ?? 48 85 DB 74 ?? F0 FF 43 08 48 8B 03 48 8B D7 48 8B CB FF 90 ?? ?? ?? ??"
        INSTANCE: "48 8B 35 ?? ?? ?? ?? BD FF FF FF FF 48 85 F6 74 ?? 48 8B 7E ?? 48 85 FF 74 ??
        F0 FF 47 08 48 8B 07 49 8B D6 48 8B CF FF 90";
    REGISTER =
        [14.29] "48 8B C4 48 89 58 18 55 56 57 41 54 41 55 41 56 41 57 48 8D A8 08 FE FF FF 48 81 EC
        C0 02 00 00 0F 29 70 B8 0F 29 78 A8 48 8B 05 ?? ?? ?? ?? 48 33 C4 48 89 85 98 01 00 00"
        [14.20] "48 8B C4 55 56 57 41 54 41 55 41 56 41 57 48 8D A8 F8 FD FF FF 48 81 EC D0 02 00 00
        48 C7 45 D0 FE FF FF FF 48 89 58 18 0F 29 70 B8";
    DRAW_MESH = "4C 8B DC 55 41 56 41 57 49 8D 6B C8 48 81 EC 20 01 00 00";
}
