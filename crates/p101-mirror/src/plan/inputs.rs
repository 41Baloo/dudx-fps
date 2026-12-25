use super::{FallbackReasons, Resources};
use p101_scene::stream::{self, LightListId, Material, TextureTransform};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshInputs {
    pub lights: Option<LightListId>,
    pub material: Material,
    pub texture_transform: Option<TextureTransform>,
    /// Turns directions in the world into coordinates of its environment map, before 0.5 is added.
    pub environment_projection: Option<TextureTransform>,
}

impl From<stream::MeshInputs> for MeshInputs {
    fn from(inputs: stream::MeshInputs) -> Self {
        Self {
            lights: Some(inputs.lights),
            material: inputs.material,
            texture_transform: inputs.texture_transform,
            environment_projection: inputs.environment_projection,
        }
    }
}

impl MeshInputs {
    pub(crate) fn missing(
        &self,
        required: FallbackReasons,
        resources: &Resources,
    ) -> FallbackReasons {
        let has_lights = || {
            self.lights
                .is_some_and(|id| resources.light_list(id).is_some())
        };
        let mut missing = required;
        if self.texture_transform.is_some() {
            missing.remove(FallbackReasons::MISSING_TEXTURE_TRANSFORM);
        }
        if self.environment_projection.is_some() {
            missing.remove(FallbackReasons::MISSING_ENVIRONMENT);
        }
        if missing.contains(FallbackReasons::MISSING_LIGHTS) && has_lights() {
            missing.remove(FallbackReasons::MISSING_LIGHTS);
        }
        missing
    }
}
