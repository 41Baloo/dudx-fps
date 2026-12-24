use super::{Shader, ShaderConstant};
use p101_scene::stream::{
    AttributeName, Blob, Primitive, RenderState, ShaderAttribute, TextureStage, VertexElement,
};
use std::{range::Range, sync::Arc};

/// The buffers and layout of a mesh. The version changes whenever they do, and no other geometry of
/// the epoch has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    pub version: u64,
    pub primitive: Primitive,
    pub elements: Vec<VertexElement>,
    pub streams: Vec<VertexStream>,
    /// 16-bit indices, which count from the first vertex of their submesh.
    pub indices: Option<Arc<Blob>>,
    pub submeshes: Vec<Submesh>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VertexStream {
    pub buffer: Arc<Blob>,
    pub stride: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Submesh {
    /// Where its vertices begin in each stream, in bytes.
    pub stream_offsets: Vec<u32>,
    pub vertex_count: u32,
    pub first_index: u32,
    pub primitive_count: u32,
    /// Relative to the first matrix of the mesh.
    pub matrix_range: Range<usize>,
}

/// How a mesh is drawn: its shaders, textures and settings.
#[derive(Clone, Debug, PartialEq)]
pub struct PipelineState {
    pub vertex_shader: Arc<Shader>,
    pub pixel_shader: Arc<Shader>,
    pub textures: Vec<TextureStage>,
    pub render_state: RenderState,
    /// The shader constants that the mesh sets by name.
    pub attributes: Vec<ShaderAttribute>,
}

impl PipelineState {
    /// Returns the constants of both shaders.
    pub(crate) fn constants(&self) -> impl Iterator<Item = &ShaderConstant> {
        let shaders = [&self.vertex_shader, &self.pixel_shader].into_iter();
        shaders.flat_map(|shader| &shader.constants)
    }

    pub(crate) fn attribute(&self, name: AttributeName) -> Option<f32> {
        let mut attributes = self.attributes.iter();
        let attribute = attributes.find(|attribute| attribute.name == name)?;
        Some(attribute.value)
    }
}
