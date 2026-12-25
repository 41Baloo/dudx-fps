use super::shaders::Shaders;
use crate::plan::{FallbackReasons, PersistentTable, PipelineState, ShaderConstant};
use hashbrown::HashMap;
use p101_scene::stream::{Blob, Encode, MeshPipelineState, NodeId, SortKey, SortMode};
use std::sync::Arc;
use thunderdome::{Arena, Index};

#[derive(Clone, Copy)]
pub(crate) struct PipelineStateRef {
    index: Index,
    pub required_inputs: FallbackReasons,
    /// `None` if it draws no skins.
    pub max_bones: Option<usize>,
    sort_key: Option<SortKey>,
}

impl PipelineStateRef {
    const DEPTH_PER_RANK: f32 = 1_000_000.;
    const FIRST_OR_LAST_DEPTH: f32 = 100_000.;

    fn new(index: Index, state: &PipelineState) -> Self {
        let constants = state.constants();
        Self {
            index,
            required_inputs: constants.map(ShaderConstant::required_inputs).collect(),
            max_bones: state.vertex_shader.max_bones(),
            sort_key: state.render_state.sort_key,
        }
    }

    pub fn slot(self) -> usize {
        self.index.slot() as usize
    }

    /// `None` for an opaque draw. The operations are in the game's order, so that the result rounds
    /// alike. `center_depth` counts from the origin of the world, not from the camera.
    pub fn sort_depth(&self, center_depth: f32, radius: f32) -> Option<f32> {
        let SortKey { rank, mode, adjust } = self.sort_key?;
        let rank = f32::from(rank) * Self::DEPTH_PER_RANK;
        let depth = match mode {
            SortMode::Center | SortMode::Off => center_depth + rank,
            SortMode::Furthest => center_depth + rank + radius,
            SortMode::Nearest => center_depth + rank - radius,
            SortMode::First => rank + Self::FIRST_OR_LAST_DEPTH,
            SortMode::Last => rank - Self::FIRST_OR_LAST_DEPTH,
        };
        let off_bias = if mode == SortMode::Off { 1. } else { 0. };
        Some(depth - f32::from(adjust) - off_bias)
    }
}

impl PipelineState {
    fn new(
        record: &MeshPipelineState<'_>,
        [vertex_code, pixel_code]: [Arc<Blob>; 2],
        shaders: &mut Shaders,
    ) -> Result<Self, FallbackReasons> {
        let state = Self {
            vertex_shader: shaders.get_or_parse(vertex_code)?,
            pixel_shader: shaders.get_or_parse(pixel_code)?,
            textures: record.texture_stages.to_vec(),
            render_state: record.render_state,
            attributes: record.attributes.to_vec(),
        };
        if !state.vertex_shader.samplers.is_empty() {
            return Err(FallbackReasons::VERTEX_TEXTURE);
        }
        let has_texture = |&sampler| state.textures.iter().any(|it| it.stage == sampler);
        if !state.pixel_shader.samplers.iter().all(has_texture) {
            return Err(FallbackReasons::MISSING_TEXTURE);
        }
        let has_attribute = |it: &ShaderConstant| {
            let name = it.attribute();
            name.is_none_or(|name| state.attribute(name).is_some())
        };
        if !state.constants().all(has_attribute) {
            return Err(FallbackReasons::UNKNOWN_SHADER_CONSTANT);
        }
        Ok(state)
    }
}

struct Entry {
    key: Arc<[u8]>,
    mesh_count: usize,
}

/// The states lie in `Resources::pipeline_states`, at the slots of the entries here.
#[derive(Default)]
pub(super) struct PipelineStateInterner {
    entries: Arena<Entry>,
    by_key: HashMap<Arc<[u8]>, PipelineStateRef>,
    key_buffer: Vec<u8>,
}

impl PipelineStateInterner {
    pub fn acquire(
        &mut self,
        record: &MeshPipelineState<'_>,
        code: [Arc<Blob>; 2],
        shaders: &mut Shaders,
        table: &mut PersistentTable<Arc<PipelineState>>,
    ) -> Result<PipelineStateRef, FallbackReasons> {
        let key_record = MeshPipelineState {
            mesh: NodeId::default(),
            ..*record
        };
        self.key_buffer.clear();
        key_record.write(&mut self.key_buffer);
        let state_ref = match self.by_key.get(self.key_buffer.as_slice()) {
            Some(&state_ref) => state_ref,
            None => {
                let state = PipelineState::new(record, code, shaders)?;
                let key: Arc<[u8]> = self.key_buffer.as_slice().into();
                let index = self.entries.insert(Entry {
                    key: key.clone(),
                    mesh_count: 0,
                });
                let state_ref = PipelineStateRef::new(index, &state);
                self.by_key.insert(key, state_ref);
                table.set(state_ref.slot(), Some(Arc::new(state)));
                state_ref
            }
        };
        self.entries[state_ref.index].mesh_count += 1;
        Ok(state_ref)
    }

    pub fn release(
        &mut self,
        state: PipelineStateRef,
        table: &mut PersistentTable<Arc<PipelineState>>,
    ) {
        let entry = &mut self.entries[state.index];
        entry.mesh_count -= 1;
        if entry.mesh_count == 0 {
            self.by_key.remove(&entry.key);
            self.entries.remove(state.index);
            table.set(state.slot(), None);
        }
    }
}
