use super::{InputValues, LightTracker};
use crate::{
    extract::{context::ExtractContext, fallback::MeshFallback, meshes::watched_reader::ReadAt},
    stream::{Material, TextureTransform},
};
use arrayvec::ArrayVec;
use p101_engine::abi::mesh::{self, EffectState, MaterialProperty};
use p101_hooks::{GameMemory, MemoryError};

#[derive(Default)]
pub(in crate::extract::meshes) struct InputPointers {
    /// Saved addresses and pointer values along the paths to inputs and swappable textures.
    /// With `None`, we check all watched values instead.
    pub path: Option<ArrayVec<(*const usize, usize), { Self::MAX_PATH_LEN }>>,
    pub effects: *mut EffectState,
    pub material: *mut MaterialProperty,
    pub is_see_through: bool,
    /// The alpha of the material if the mesh has an alpha test.
    pub tested_alpha: Option<f32>,
    pub has_controller: bool,
    pub transforms: ArrayVec<*mut mesh::TextureTransform, { Self::MAX_TRANSFORMS }>,
    pub environment_projection: *mut [[f32; 3]; 2],
}

impl InputPointers {
    const MAX_TRANSFORMS: usize = 4;
    /// Eight lead to the material, the lights, the environment map and the lists of texture maps,
    /// two more to each transform.
    const MAX_PATH_LEN: usize = 8 + 2 * Self::MAX_TRANSFORMS;

    pub fn add_to_path<T, V>(&mut self, object: &ReadAt<T>, select: impl FnOnce(&T) -> &*mut V) {
        let Some(path) = &mut self.path else {
            return;
        };
        let (address, pointer) = object.field(select);
        let entry = (address.cast_const().cast(), pointer.addr());
        if !path.contains(&entry) && path.try_push(entry).is_err() {
            self.path = None;
        }
    }

    pub fn prefetch(&self, game: GameMemory<'_>) {
        for (address, _) in self.path.iter().flatten() {
            game.prefetch(*address);
        }
        game.prefetch(self.effects);
        game.prefetch(self.material);
        for transform in &self.transforms {
            game.prefetch(*transform);
        }
        game.prefetch(self.environment_projection);
    }

    /// Fails with `ChangedMeanwhile` if the mesh itself must be read again.
    pub fn read(
        &self,
        lights: &mut LightTracker,
        context: &mut ExtractContext<'_>,
    ) -> Result<InputValues, MeshFallback> {
        let stream = &mut *context.stream;
        context.game.batch(|game| {
            for (address, pointer) in self.path.iter().flatten() {
                if game.read(*address)? != *pointer {
                    return Err(MeshFallback::ChangedMeanwhile);
                }
            }
            let material = game.read(self.material)?;
            if self.has_new_alpha(&material) {
                return Err(MeshFallback::ChangedMeanwhile);
            }
            let texture_transform = self.read_texture_transform(game)?;
            let environment_projection = self.read_environment_projection(game)?;
            let lights = lights.get_or_send(self.effects, game, stream)?;
            Ok(InputValues {
                lights,
                material: Material {
                    ambient: material.ambient.into(),
                    diffuse: material.diffuse.into(),
                    specular: material.specular.into(),
                    emissive: material.emissive.into(),
                    power: material.power,
                    alpha: material.alpha,
                },
                texture_transform,
                environment_projection,
            })
        })
    }

    fn has_new_alpha(&self, material: &MaterialProperty) -> bool {
        self.is_see_through != material.is_see_through()
            || (self.tested_alpha).is_some_and(|alpha| alpha != material.alpha)
    }

    fn read_texture_transform(
        &self,
        game: GameMemory<'_>,
    ) -> Result<Option<TextureTransform>, MemoryError> {
        let mut shared = None;
        for transform in &self.transforms {
            let [u, v] = game.read(*transform)?.current_rows();
            let transform = TextureTransform { u, v };
            if *shared.get_or_insert(transform) != transform {
                return Ok(None);
            }
        }
        Ok(shared)
    }

    fn read_environment_projection(
        &self,
        game: GameMemory<'_>,
    ) -> Result<Option<TextureTransform>, MemoryError> {
        if self.environment_projection.is_null() {
            return Ok(None);
        }
        let [u, v] = game.read(self.environment_projection)?;
        Ok(Some(TextureTransform { u, v }))
    }
}
