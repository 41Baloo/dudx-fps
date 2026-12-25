use super::{
    pipeline_state::GpuPipelineState, resource::Resource, resource_cache::ResourceCache,
    slot_table::SlotTable,
};
use crate::{
    SharedDevice, commands::ShaderStage, interleaver::DeviceObjects, plan_renderer::DrawFallback,
};
use p101_mirror::plan::{FramePlan, PipelineState, PlannedDraw, Shader};
use p101_scene::stream::BlobId;
use std::sync::Arc;

#[derive(Default)]
pub struct PipelineStateCache {
    shaders: ResourceCache<BlobId>,
    /// By the address of the game's texture.
    textures: ResourceCache<u64>,
    states: SlotTable<Arc<PipelineState>, GpuPipelineState>,
    missing_textures: Vec<usize>,
}

impl PipelineStateCache {
    pub fn get(&self, draw: &PlannedDraw<'_>) -> Result<&GpuPipelineState, DrawFallback> {
        let is_source = |source: &Arc<_>| Arc::ptr_eq(source, draw.pipeline_state());
        self.states.get(draw.pipeline_state_slot, is_source)
    }

    pub fn create(
        &mut self,
        draw: &PlannedDraw<'_>,
        device: &SharedDevice,
        game_objects: &DeviceObjects,
    ) {
        let (slot, source) = (draw.pipeline_state_slot, draw.pipeline_state());
        let state = self.try_create(source, device, game_objects);
        if matches!(state, Err(DrawFallback::MissingTexture)) {
            self.missing_textures.push(slot);
        }
        self.states.set(slot, source.clone(), state);
    }

    fn try_create(
        &mut self,
        source: &Arc<PipelineState>,
        device: &SharedDevice,
        game_objects: &DeviceObjects,
    ) -> Result<GpuPipelineState, DrawFallback> {
        let mut find_shader = |shader_stage, shader: &Shader| {
            let create = |_: &BlobId| Ok(Resource::create_shader(device, shader_stage, shader)?);
            self.shaders.get_or_try_insert_with(shader.code.id, create)
        };
        let vertex_shader = find_shader(ShaderStage::Vertex, &source.vertex_shader)?;
        let pixel_shader = find_shader(ShaderStage::Pixel, &source.pixel_shader)?;
        let textures = source.textures.iter().map(|stage| {
            if stage.is_empty() {
                return Ok(None);
            }
            let find = |address: &u64| {
                let texture = game_objects.texture_at(*address);
                let texture = texture.ok_or(DrawFallback::MissingTexture)?;
                Ok(Resource::new(device, texture))
            };
            let texture = self.textures.get_or_try_insert_with(stage.texture, find);
            texture.map(Some)
        });
        let textures = textures.collect::<Result<Vec<_>, _>>()?;
        let shaders = [vertex_shader, pixel_shader];
        Ok(GpuPipelineState::new(source.clone(), shaders, textures))
    }

    pub fn forget_missing_textures(&mut self) {
        for slot in self.missing_textures.drain(..) {
            self.states.remove(slot);
        }
    }

    pub fn sweep(&mut self, plan: &FramePlan) {
        self.states.retain(|slot, source, state| {
            let current = plan.pipeline_state(slot);
            current.is_some_and(|current| Arc::ptr_eq(current, source)) && state.is_ok()
        });
        self.shaders.remove_unused();
        self.textures.remove_unused();
    }
}
