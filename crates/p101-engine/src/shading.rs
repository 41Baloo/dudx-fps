use crate::{
    abi::{
        Name,
        mesh::{Light, TextureEffect},
    },
    layout::*,
    symbols::*,
};

layout! {
    /// What the engine looks up to shade a mesh, such as Direct3D's numbers of its texture filters.
    ShadingLayout(code) {
        /// The name of the stream that numbers the bones of a submesh.
        pub bone_palette_name: Global<*mut Name> =
            code.at(find_bone_palette::BONE_PALETTE_NAME).global()?,
        /// The Direct3D address modes for U and V, by the engine's address mode.
        pub address_modes: Global<[[u32; 2]; 4]> = code.at(set_clamp::ADDRESS_MODES).global()?,
        /// The Direct3D filters for minification, magnification and mipmaps, by the engine's
        /// filter.
        pub filters: Global<[[u32; 3]; 7]> = code.at(set_filter::FILTERS).global()?,
        /// Two rows that turn world directions into texture coordinates. They change with the
        /// rotation of the effect.
        pub environment_projection: FieldOffset<TextureEffect, [[f32; 3]; 2]> =
            FieldOffset::new(0x168),
        /// The attenuation of point lights or the direction of directional lights.
        pub light_attenuation_or_direction: FieldOffset<Light, [f32; 3]> = FieldOffset::new(0x168),
    }
}

signatures! {
    FIND_BONE_PALETTE = "
        45 39 BD 24 01 00 00 0F 86 ?? ?? ?? ?? 49 8B 8D 18 01 00 00"
        BONE_PALETTE_NAME: "48 8D 15 ?? ?? ?? ?? 44 8B E3 45 33 C0 4A 8B 0C E1 E8 ?? ?? ?? ?? 8B C8
        83 F8 FF 75 10 FF C3 41 3B 9D 24 01 00 00 72 D1 E9 ?? ?? ?? ?? 49 8B 85 18 01 00 00 48 8B D1
        4E 8B 24 E0 49 8B 04 24 48 8B 48 30 48 8B 04 D1 48 89 85 90 00 00 00 4D 85 E4 0F 84 ?? ?? ??
        ?? 48 8B 44 24 30 41 B0 01 8B 48 34 49 8B 44 24 08 4D 8B 24 24 0F B7 14 48 49 8B CC 49 8B 44
        24 20 8B 5C D0 04 E8 ?? ?? ?? ??";
    SET_CLAMP = "
        48 63 C2 48 8B F9"
        ADDRESS_MODES: "48 8D 0D ?? ?? ?? ?? C6 44 24 20 00 44 8B 04 C1 48 8D 1C C1 45 33 C9 33 D2
        48 8B 4F 28 E8 ?? ?? ?? ?? 4C 8B 03 45 33 C9 48 8B 4F 28 49 C1 E8 20";
    SET_FILTER = "
        48 63 C2"
        FILTERS: "48 8D 35 ?? ?? ?? ?? 45 33 C9 C6 44 24 20 00 48 8B F9 48 8B 49 28 48 8D 14 40 48
        8D 1C 95 00 00 00 00 44 8B 44 33 04 41 8D 51 04 E8 ?? ?? ?? ?? 44 8B 04 33 45 33 C9 48 8B 4F
        28 C6 44 24 20 00 41 8D 51 05 E8 ?? ?? ?? ?? 44 8B 44 33 08 45 33 C9 48 8B 4F 28";
}
