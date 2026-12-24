use super::PipelineState;
use crate::{
    extract::{
        fallback::MeshFallback,
        meshes::{
            inputs::InputPointers,
            shaders::{ShaderInfo, StageInfo},
            watched_reader::{ReadAt, WatchedReader},
        },
    },
    stream::{MipFilter, TextureFilter, TextureStage},
};
use arrayvec::ArrayVec;
use p101_engine::abi::mesh::{
    SourceTexture, SourceTextureData, StageMap, StageTexture, Texture, TextureMap,
    TexturingProperty,
};

impl PipelineState {
    /// Reads the texture stages, and adds to `pointers` what of them can change in every frame.
    pub(super) fn read_texture_stages(
        reader: &mut WatchedReader<'_>,
        stages: &[StageInfo],
        address: *mut TexturingProperty,
        pointers: &mut InputPointers,
    ) -> Result<ArrayVec<TextureStage, { ShaderInfo::MAX_STAGES }>, MeshFallback> {
        let property = reader.read_at(address)?;
        let may_swap_textures = reader.has_controller(address)?;
        pointers.has_controller |= may_swap_textures;
        let mut maps = TextureMapReader {
            reader,
            pointers,
            property,
            may_swap_textures,
        };
        let mut texture_stages = ArrayVec::new();
        for info in stages {
            let texture = match info.map {
                Some(map) => maps.read(map)?,
                None => None,
            };
            texture_stages.push(match texture {
                Some(texture) => TextureStage::read(maps.reader, info, &texture)?,
                None => TextureStage::empty(info.number),
            });
        }
        Ok(texture_stages)
    }
}

/// Finds the textures of a mesh, and adds the path to what can change in every frame to `pointers`.
struct TextureMapReader<'a, 'b> {
    reader: &'a mut WatchedReader<'b>,
    pointers: &'a mut InputPointers,
    property: ReadAt<TexturingProperty>,
    /// Whether a controller may put another texture into a map at any time, or one into an empty map.
    may_swap_textures: bool,
}

impl TextureMapReader<'_, '_> {
    /// Returns the texture of a map, or `None` if the mesh has no such map or the map has no texture.
    fn read(&mut self, map: StageMap) -> Result<Option<StageTexture>, MeshFallback> {
        let (property, pointers) = (&self.property, &mut *self.pointers);
        let slot = match map {
            StageMap::Environment => return self.read_environment_map().map(Some),
            StageMap::Common(index) => {
                pointers.add_to_path(property, |it| &it.maps);
                property.map(index)
            }
            StageMap::Shader(_) if property.shader_maps.is_null() => None,
            StageMap::Shader(index) => {
                pointers.add_to_path(property, |it| &it.shader_maps);
                let maps = self.reader.read_at(property.shader_maps)?;
                pointers.add_to_path(&maps, |it| &it.maps);
                maps.map(index)
            }
        };
        let Some(slot) = slot else {
            if self.may_swap_textures {
                pointers.path = None;
            }
            return Ok(None);
        };
        self.read_slot(slot)
    }

    fn read_slot(
        &mut self,
        slot: *mut *mut TextureMap,
    ) -> Result<Option<StageTexture>, MeshFallback> {
        let pointer = self.reader.read_at(slot)?;
        if self.may_swap_textures {
            self.pointers.add_to_path(&pointer, |it| it);
        }
        if pointer.value.is_null() {
            return Ok(None);
        }
        let map = self.reader.read_at(pointer.value)?;
        if self.may_swap_textures {
            self.pointers.add_to_path(&map, |it| &it.texture);
        }
        if map.texture.is_null() {
            return Ok(None);
        }
        if !map.transform.is_null() {
            self.pointers.add_to_path(&pointer, |it| it);
            self.pointers.add_to_path(&map, |it| &it.transform);
            let pushed = self.pointers.transforms.try_push(map.transform);
            pushed.map_err(|_| MeshFallback::TooManyTextureTransforms)?;
        }
        Ok(Some(map.stage_texture()))
    }

    fn read_environment_map(&mut self) -> Result<StageTexture, MeshFallback> {
        let effects = self.reader.read_at(self.pointers.effects)?;
        (self.pointers).add_to_path(&effects, |it| &it.environment_map);
        let effect = self.reader.read(effects.environment_map)?;
        if !effect.is_sphere_map() {
            return Err(MeshFallback::UnsupportedEnvironmentMap);
        }
        let projection = &self.reader.engine().shading.environment_projection;
        let projection = projection.address_in(effects.environment_map);
        self.pointers.environment_projection = projection.unwrap_or_default();
        Ok(effect.stage_texture())
    }
}

impl TextureStage {
    /// Reads the stage with this texture. Sampler states that the shader does not set come from the map of
    /// the texture.
    fn read(
        reader: &mut WatchedReader<'_>,
        info: &StageInfo,
        texture: &StageTexture,
    ) -> Result<Self, MeshFallback> {
        let (device_texture, has_mips) = Self::read_device_texture(reader, texture.texture)?;
        let shading = &reader.engine().shading;
        let address_modes = reader.game.read_global(&shading.address_modes)?;
        let filters = reader.game.read_global(&shading.filters)?;
        let map_address_mode = address_modes.get(texture.address_mode);
        let map_filter = filters.get(texture.filter);
        let unsupported = MeshFallback::UnsupportedSamplerState;
        let [address_u, address_v] = *map_address_mode.ok_or(unsupported)?;
        let [minify, magnify, mip] = *map_filter.ok_or(unsupported)?;
        let sampler = &info.sampler;
        let mip = if has_mips {
            MipFilter::from_number(sampler.mip.unwrap_or(mip))
        } else {
            Some(MipFilter::Off)
        };
        let decode_filter = |number| TextureFilter::from_number(number).ok_or(unsupported);
        Ok(Self {
            stage: info.number,
            texture: device_texture,
            minify: decode_filter(sampler.minify.unwrap_or(minify))?,
            magnify: decode_filter(sampler.magnify.unwrap_or(magnify))?,
            mip: mip.ok_or(unsupported)?,
            anisotropy: texture.anisotropy,
            is_u_clamped: Self::is_clamped(sampler.address_u.unwrap_or(address_u))?,
            is_v_clamped: Self::is_clamped(sampler.address_v.unwrap_or(address_v))?,
        })
    }

    /// Returns a Direct3D texture address and whether it has mipmaps.
    fn read_device_texture(
        reader: &mut WatchedReader<'_>,
        address: *mut Texture,
    ) -> Result<(u64, bool), MeshFallback> {
        let data_address = reader.read(address)?.data;
        if data_address.is_null() {
            return Err(MeshFallback::NotUploaded);
        }
        let data = reader.read(data_address)?;
        if data.device_texture.is_null()
            || data.is_source_texture()
                && Self::has_new_pixels(reader, address.cast(), data_address.cast())?
        {
            return Err(MeshFallback::NotUploaded);
        }
        Ok((data.device_texture.addr() as u64, data.levels > 1))
    }

    /// Returns whether the engine may upload new pixels on the next draw.
    fn has_new_pixels(
        reader: &mut WatchedReader<'_>,
        address: *mut SourceTexture,
        data: *mut SourceTextureData,
    ) -> Result<bool, MeshFallback> {
        let texture = reader.read(address)?;
        if texture.is_static != 0 || texture.pixels.is_null() {
            return Ok(false);
        }
        let pixels = reader.read(texture.pixels)?;
        Ok(!pixels.palette.is_null() || pixels.revision != reader.read(data)?.revision)
    }

    /// Returns whether a `D3DTEXTUREADDRESS` is clamp. Only wrap and clamp are supported.
    fn is_clamped(address_mode: u32) -> Result<bool, MeshFallback> {
        const WRAP: u32 = 1;
        const CLAMP: u32 = 3;
        match address_mode {
            WRAP => Ok(false),
            CLAMP => Ok(true),
            _ => Err(MeshFallback::UnsupportedSamplerState),
        }
    }
}
