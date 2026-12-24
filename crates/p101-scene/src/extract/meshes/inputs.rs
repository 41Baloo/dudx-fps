//! The inputs of a mesh: its lights, material, texture transform and environment projection. The game may
//! change them in any frame, and then nothing else is sent.

mod lights;
mod pointers;

use crate::stream::{Material, MeshInputs, NodeId, StreamSender, TextureTransform};
pub(super) use lights::LightTracker;
pub(super) use pointers::InputPointers;
use thunderdome::Index;

/// The values of a mesh's inputs at one time.
#[derive(PartialEq)]
pub(super) struct InputValues {
    /// The list in the [`LightTracker`].
    lights: Index,
    material: Material,
    texture_transform: Option<TextureTransform>,
    environment_projection: Option<TextureTransform>,
}

/// The inputs of a sent mesh: where they lie, and the values that the mirror has.
#[derive(Default)]
pub(super) struct SentInputs {
    pub pointers: InputPointers,
    /// `None` until they are sent for the first time.
    values: Option<InputValues>,
    /// Set once the game changes the material.
    has_animated_material: bool,
}

impl SentInputs {
    pub fn is_animated(&self) -> bool {
        self.has_animated_material
            || self.pointers.has_controller
            || !self.pointers.transforms.is_empty()
            || !self.pointers.environment_projection.is_null()
    }

    /// Returns whether the mesh had a texture transform and has none in these `values`. Its shader may need
    /// one.
    pub fn loses_texture_transform(&self, values: &InputValues) -> bool {
        let old = self.values.as_ref();
        old.is_some_and(|old| old.texture_transform.is_some()) && values.texture_transform.is_none()
    }

    /// Sends the values if any changed, and returns whether one did.
    pub fn send(
        &mut self,
        values: InputValues,
        mesh: NodeId,
        lights: &mut LightTracker,
        stream: &mut StreamSender,
    ) -> bool {
        let old = self.values.as_ref();
        if old == Some(&values) {
            return false;
        }
        stream.push(&MeshInputs {
            mesh,
            lights: values.lights.into(),
            material: values.material,
            texture_transform: values.texture_transform,
            environment_projection: values.environment_projection,
        });
        self.has_animated_material |= old.is_some_and(|old| old.material != values.material);
        lights.move_user(old.map(|old| old.lights), Some(values.lights), stream);
        self.values = Some(values);
        true
    }

    pub fn release_lights(&mut self, lights: &mut LightTracker, stream: &mut StreamSender) {
        let values = self.values.take();
        lights.move_user(values.map(|values| values.lights), None, stream);
    }
}
