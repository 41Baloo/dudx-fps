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
        BONE_PALETTE_NAME: "48 8D 15 ?? ?? ?? ?? 44 8B E3 45 33 C0 4A 8B 0C E1";
    SET_CLAMP = "
        48 63 C2 48 8B F9"
        ADDRESS_MODES: "48 8D 0D ?? ?? ?? ?? C6 44 24 20 00";
    SET_FILTER = "
        48 63 C2"
        FILTERS: "48 8D 35 ?? ?? ?? ?? 45 33 C9";
}
