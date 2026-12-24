use super::{InputValues, LightTracker};
use crate::{
    extract::{context::ExtractContext, fallback::MeshFallback, meshes::watched_reader::ReadAt},
    stream::{Material, TextureTransform},
};
use arrayvec::ArrayVec;
use p101_engine::abi::mesh::{self, EffectState, MaterialProperty};
use p101_hooks::{GameMemory, MemoryError};

/// Where the inputs of a mesh lie in the game's memory, and the alpha that its pipeline state was read
/// with.
#[derive(Default)]
pub(in crate::extract::meshes) struct InputPointers {
    /// The pointers that lead to the inputs, and those to textures that a controller may swap: where each
    /// lies and what it was. `None` if the path is unknown or too long. Then all that was read of the mesh
    /// is compared instead.
    pub path: Option<ArrayVec<(*const usize, usize), { Self::MAX_PATH_LEN }>>,
    /// The lights on the mesh and its environment map.
    pub effects: *mut EffectState,
    pub material: *mut MaterialProperty,
    /// Whether the alpha of the material makes the mesh a blended one.
    pub is_see_through: bool,
    /// The alpha of the material if the mesh has an alpha test. A fade moves the reference of the test
    /// along with it.
    pub tested_alpha: Option<f32>,
    /// Whether a controller changes the material or the textures over time.
    pub has_controller: bool,
    pub transforms: ArrayVec<*mut mesh::TextureTransform, { Self::MAX_TRANSFORMS }>,
    /// Null for a mesh without an environment map.
    pub environment_projection: *mut [[f32; 3]; 2],
}

impl InputPointers {
    const MAX_TRANSFORMS: usize = 4;
    /// Eight lead to the material, the lights, the environment map and the lists of texture maps, two more
    /// to each transform.
    const MAX_PATH_LEN: usize = 8 + 2 * Self::MAX_TRANSFORMS;

    /// Adds the pointer that `select` takes from `object`. A path without room for it becomes `None`.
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

    /// Reads the inputs, and sends the lights if they changed. Fails with `ChangedMeanwhile` if the mesh
    /// itself must be read again, because of its path or its alpha.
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

    /// Returns the transform that all texture maps with one share, or `None` if there is none or they
    /// differ.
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
