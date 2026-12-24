use super::{StageTexture, Texture};
use crate::abi::structs::structs;

structs! {
    /// The lights and the environment map that act on a mesh.
    EffectState {
        0x18 pub lights: *mut EffectLink,
        0x30 pub environment_map: *mut TextureEffect,
    }

    EffectLink {
        0x00 pub next: *mut EffectLink,
        0x08 pub light: *mut Light,
    }

    /// A light. [`ShadingLayout`](crate::ShadingLayout) has its attenuation or its direction.
    Light {
        0xa8 pub position: [f32; 3],
        0xe0 pub is_on: u8,
        0xe1 pub kind: u8,
        0x138 pub dimmer: f32,
        0x13c pub ambient: [f32; 3],
        0x148 pub diffuse: [f32; 3],
        0x154 pub specular: [f32; 3],
    }

    /// An environment map. [`ShadingLayout`](crate::ShadingLayout) has its projection.
    TextureEffect {
        0xe0 pub is_on: u8,
        0x198 pub texture: *mut Texture,
        0x1a0 pub filter: u32,
        0x1a4 pub address_mode: u32,
        0x1ac pub coordinates: u32,
        0x1d0 pub anisotropy: u16,
    }
}

impl Light {
    pub const AMBIENT: u8 = 0;
    pub const POINT: u8 = 2;
    pub const DIRECTIONAL: u8 = 3;
}

impl TextureEffect {
    const SPHERE_MAP: u32 = 2;

    pub fn is_sphere_map(&self) -> bool {
        self.is_on != 0 && self.coordinates == Self::SPHERE_MAP
    }

    pub fn stage_texture(&self) -> StageTexture {
        StageTexture {
            texture: self.texture,
            filter: self.filter as usize,
            address_mode: self.address_mode as usize,
            anisotropy: self.anisotropy,
        }
    }
}
