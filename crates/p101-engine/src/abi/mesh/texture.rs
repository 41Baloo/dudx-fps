use crate::abi::structs::structs;
use std::ffi::c_void;

structs! {
    TexturingProperty {
        0x40 pub maps: *mut *mut TextureMap,
        0x4a pub map_count: u16,
        0x50 pub shader_maps: *mut ShaderMaps,
    }

    /// Maps whose meaning depends on the shader.
    ShaderMaps {
        0x08 pub maps: *mut *mut TextureMap,
        0x12 pub count: u16,
    }

    TextureMap {
        0x08 pub flags: u16,
        0x0a pub anisotropy: u16,
        0x10 pub texture: *mut Texture,
        0x18 pub transform: *mut TextureTransform,
    }

    TextureTransform {
        0x00 pub translation: [f32; 2],
        0x08 pub angle: f32,
        0x0c pub scale: [f32; 2],
        0x14 pub center: [f32; 2],
        0x1c pub is_dirty: u8,
        /// The rows of the matrix for U and V.
        0x20 pub rows: [[f32; 3]; 2],
        /// In which of three orders the translation, the rotation and the scale are joined.
        0x44 pub method: u32,
    }

    Texture {
        0x40 pub data: *mut TextureData,
    }

    TextureData {
        0x70 pub device_texture: *mut c_void,
        0x78 pub levels: u16,
        0x7a pub flags: u8,
    }

    /// A texture whose pixels the engine keeps in memory. It begins with the fields of [`Texture`],
    /// and its data with those of [`TextureData`].
    SourceTexture {
        0x70 pub pixels: *mut PixelData,
        /// Set if the engine does not look for new pixels after the first upload.
        0x78 pub is_static: u8,
    }

    SourceTextureData {
        0x94 pub revision: u32,
    }

    PixelData {
        0x58 pub palette: *mut c_void,
        0x88 pub revision: u32,
    }
}

impl TexturingProperty {
    pub(super) const FIXED_MAPS: usize = 8;

    /// Returns where the pointer to a map is, or `None` if the property has fewer.
    pub fn map(&self, index: usize) -> Option<*mut *mut TextureMap> {
        let count = Self::FIXED_MAPS.max(self.map_count.into());
        (index < count).then(|| self.maps.wrapping_add(index))
    }
}

impl ShaderMaps {
    /// Returns where the pointer to a map is, or `None` if there are fewer.
    pub fn map(&self, index: usize) -> Option<*mut *mut TextureMap> {
        (index < self.count.into()).then(|| self.maps.wrapping_add(index))
    }
}

/// A texture with the sampling settings of its map or effect. `filter` and `address_mode` are
/// indices into [`ShadingLayout::filters`](crate::ShadingLayout::filters) and
/// [`ShadingLayout::address_modes`](crate::ShadingLayout::address_modes), and can lie outside of them.
pub struct StageTexture {
    pub texture: *mut Texture,
    pub filter: usize,
    pub address_mode: usize,
    pub anisotropy: u16,
}

impl TextureMap {
    pub fn stage_texture(&self) -> StageTexture {
        StageTexture {
            texture: self.texture,
            filter: usize::from(self.flags >> 8 & 0xf),
            address_mode: usize::from(self.flags >> 12 & 3),
            anisotropy: self.anisotropy,
        }
    }
}

impl TextureTransform {
    /// Returns the rows for U and V as the engine draws with them. For a method that we do not know,
    /// these are the rows that the engine has stored.
    pub fn current_rows(&self) -> [[f32; 3]; 2] {
        if self.is_dirty == 0 {
            return self.rows;
        }
        let [x, y] = self.translation;
        let [a, b] = self.scale;
        let [p, q] = self.center;
        let (sin, cos) = (self.angle.sin(), self.angle.cos());
        match self.method {
            0 => {
                let (x, y) = (x - p, y - q);
                [
                    [a * cos, -sin * b, (x * cos - y * sin) + p],
                    [a * sin, b * cos, (y * cos + x * sin) + q],
                ]
            }
            1 => {
                let (x, y) = (-p - x, y - q);
                [
                    [cos * a, a * sin, (x * cos + y * sin) * a + p],
                    [-sin * b, b * cos, (y * cos - x * sin) * b + q],
                ]
            }
            2 => {
                let (across, y) = (x - p, (-y - q) + 1.);
                [
                    [a * cos, b * -sin, (across * cos + y * sin) + p],
                    [a * -sin, -cos * b, ((p - x) * sin + y * cos) + q],
                ]
            }
            _ => self.rows,
        }
    }
}

impl TextureData {
    /// Returns whether this is the data of a [`SourceTexture`].
    pub fn is_source_texture(&self) -> bool {
        self.flags & 1 != 0
    }
}
