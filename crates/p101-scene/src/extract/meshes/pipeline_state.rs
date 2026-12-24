mod extras;
mod master;
mod render_state;
mod sort_key;
mod texture_stages;

use super::{
    inputs::InputPointers,
    shaders::{ShaderCache, ShaderIndex, ShaderInfo, WantedAttribute},
    watched_reader::{ReadAt, WatchedReader},
};
use crate::{
    extract::fallback::MeshFallback,
    stream::{
        BlobId, MeshPipelineState, NodeId, RenderState, ShaderAttribute, SortKey, TextureStage,
    },
};
use arrayvec::ArrayVec;
use extras::Extras;
use p101_engine::abi::{
    Node,
    mesh::{MaterialInstance, MeshDrawState, PropertyState, Shader},
};

/// How a mesh is drawn: its shader, textures and render state. Also where its inputs lie.
pub(super) struct PipelineState {
    pub shader: ShaderIndex,
    texture_stages: ArrayVec<TextureStage, { ShaderInfo::MAX_STAGES }>,
    attributes: ArrayVec<ShaderAttribute, { ShaderInfo::MAX_ATTRIBUTES }>,
    render_state: RenderState,
    pub input_pointers: InputPointers,
}

impl PipelineState {
    pub fn as_record(
        &self,
        mesh: NodeId,
        vertex_shader: BlobId,
        pixel_shader: BlobId,
    ) -> MeshPipelineState<'_> {
        MeshPipelineState {
            mesh,
            vertex_shader,
            pixel_shader,
            texture_stages: &self.texture_stages,
            attributes: &self.attributes,
            render_state: self.render_state,
        }
    }

    pub fn read(
        reader: &mut WatchedReader<'_>,
        shaders: &mut ShaderCache,
        game_mesh: *mut Node,
        draw_state: &ReadAt<MeshDrawState>,
    ) -> Result<Self, MeshFallback> {
        let shader = Self::read_active_shader(reader, draw_state)?;
        let properties = reader.read_at(draw_state.properties)?;
        let mut pointers = InputPointers {
            path: Some(ArrayVec::new()),
            effects: draw_state.effects,
            ..InputPointers::default()
        };
        pointers.add_to_path(draw_state, |it| &it.effects);
        pointers.add_to_path(draw_state, |it| &it.properties);
        pointers.add_to_path(&properties, |it| &it.material);
        pointers.add_to_path(&properties, |it| &it.texturing);
        let extras = &mut Extras::new(game_mesh);
        let mut state =
            Self::read_with_properties(reader, shaders, extras, shader, &properties, pointers)?;
        if state.is_blended() {
            let is_see_through = state.input_pointers.is_see_through;
            state.render_state.sort_key =
                Some(SortKey::from_extras(reader, extras, is_see_through)?);
        }
        Ok(state)
    }

    fn is_blended(&self) -> bool {
        self.render_state.alpha_blend.is_enabled || self.input_pointers.is_see_through
    }

    /// Reads everything but the sort key. `pointers` has the effects and the path up to the properties.
    fn read_with_properties(
        reader: &mut WatchedReader<'_>,
        shaders: &mut ShaderCache,
        extras: &mut Extras,
        shader: *mut Shader,
        properties: &PropertyState,
        mut pointers: InputPointers,
    ) -> Result<Self, MeshFallback> {
        let shader = shaders.get_or_read(reader, shader)?;
        let info = shaders.info(shader);
        pointers.material = properties.material;
        let render_state = RenderState::from_properties(reader, properties, info.culling)?;
        let material = reader.game.read(properties.material)?;
        pointers.is_see_through = material.is_see_through();
        pointers.tested_alpha = render_state.alpha_test.map(|_| material.alpha);
        pointers.has_controller = reader.has_controller(properties.material)?;
        let stages = &info.stages;
        let texture_stages =
            Self::read_texture_stages(reader, stages, properties.texturing, &mut pointers)?;
        let attributes = Self::read_attributes(reader, extras, &info.attributes)?;
        Ok(Self {
            shader,
            texture_stages,
            attributes,
            render_state,
            input_pointers: pointers,
        })
    }

    /// Returns the shader that the engine has picked for the mesh. Fails with `NoActiveShader` if the
    /// next draw has to pick one, as for a new mesh or after a change of its properties or lights.
    fn read_active_shader(
        reader: &mut WatchedReader<'_>,
        draw_state: &MeshDrawState,
    ) -> Result<*mut Shader, MeshFallback> {
        if draw_state.picks_shader_per_draw != 0 {
            return Err(MeshFallback::ShaderChangesPerDraw);
        }
        let instance = Self::read_active_instance(reader, draw_state)?;
        if !instance.has_shader() {
            return Err(MeshFallback::NoActiveShader);
        }
        Ok(instance.shader)
    }

    /// Returns the material instance that the engine draws the mesh with: the active one, or that of the
    /// renderer's default material if none is active or the active one has no material.
    fn read_active_instance(
        reader: &mut WatchedReader<'_>,
        draw_state: &MeshDrawState,
    ) -> Result<MaterialInstance, MeshFallback> {
        let address = |number: u32| draw_state.material_instances.wrapping_add(number as usize);
        if draw_state.active_material_instance < draw_state.material_instance_count {
            let active = reader.read(address(draw_state.active_material_instance))?;
            if !active.material.is_null() {
                return Ok(active);
            }
        }
        let layout = &reader.engine().renderer;
        let renderer = reader.game.read_global(&layout.instance)?;
        let default_material = (reader.game).read_field(&layout.default_material, renderer)?;
        for number in 0..draw_state.material_instance_count {
            let instance = reader.read(address(number))?;
            if instance.material == default_material {
                return Ok(instance);
            }
        }
        Err(MeshFallback::NoActiveShader)
    }

    /// Returns each wanted attribute with its value from the mesh's extra data, or else its default.
    fn read_attributes(
        reader: &mut WatchedReader<'_>,
        extras: &mut Extras,
        wanted_attributes: &[WantedAttribute],
    ) -> Result<ArrayVec<ShaderAttribute, { ShaderInfo::MAX_ATTRIBUTES }>, MeshFallback> {
        let mut attributes = ArrayVec::new();
        for wanted in wanted_attributes {
            let mut attribute = wanted.default;
            if let Some(extra) = extras.find_interned(reader, wanted.interned_name)? {
                let value = &reader.engine().extra_data.float;
                attribute.value = reader.read_field(value, extra)?;
            }
            attributes.push(attribute);
        }
        Ok(attributes)
    }
}
