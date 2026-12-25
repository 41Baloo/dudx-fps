use super::skins::SkinBinding;
use crate::{
    plan::{FallbackReasons, MeshInputs, Resources},
    scene::PipelineStateRef,
    transform::BoundingSphere,
};
use std::sync::Arc;

pub(crate) struct Mesh {
    pub largest_palette: Result<usize, FallbackReasons>,
    pub(super) model_bound: Option<BoundingSphere>,
    pub(super) binding: Option<Arc<SkinBinding>>,
    pub pipeline_state: Result<PipelineStateRef, FallbackReasons>,
    pub inputs: MeshInputs,
}

impl Mesh {
    pub(super) fn new() -> Self {
        Self {
            largest_palette: Err(FallbackReasons::MISSING_GEOMETRY),
            model_bound: None,
            binding: None,
            pipeline_state: Err(FallbackReasons::MISSING_PIPELINE_STATE),
            inputs: MeshInputs::default(),
        }
    }

    pub(super) fn drawable_state(
        &self,
        world_bound: BoundingSphere,
        has_bones: bool,
        resources: &Resources,
    ) -> Result<PipelineStateRef, FallbackReasons> {
        let max_bones = self.pipeline_state.ok().and_then(|state| state.max_bones);
        let needs_bones = self.binding.is_some() || max_bones.is_some();
        let mut reasons = match self.pipeline_state {
            Ok(state) => self.inputs.missing(state.required_inputs, resources),
            Err(reasons) => reasons,
        };
        reasons.set(FallbackReasons::EMPTY_BOUND, world_bound.radius == 0.);
        reasons.set(FallbackReasons::MISSING_BONES, needs_bones && !has_bones);
        reasons |= match self.largest_palette {
            Ok(bones) if max_bones.is_some_and(|max| bones > max) => {
                FallbackReasons::INVALID_BONE_PALETTE
            }
            Ok(_) => FallbackReasons::empty(),
            Err(reasons) => reasons,
        };
        if reasons.is_empty() {
            self.pipeline_state
        } else {
            Err(reasons)
        }
    }
}
