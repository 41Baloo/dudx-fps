mod skin;

use super::{buffer::MeshBuffer, watched_reader::WatchedReader};
use crate::{
    extract::{fallback::MeshFallback, names::ShortName, scene::SceneTracker},
    stream::{
        Blob, BlobId, BoundingSphere, Mesh, NodeId, Primitive, Semantic, SubmeshRange, U16,
        VertexElement, VertexFormat,
    },
};
use arrayvec::ArrayVec;
use p101_engine::abi::{
    Node,
    mesh::{DataElement, DataStream, MeshDrawState},
};
use skin::Skin;
use std::sync::Arc;

/// The geometry of the mesh that was read last: vertex layout, buffers, submeshes and skin.
#[derive(Default)]
pub(super) struct Geometry {
    primitive: Primitive,
    submesh_count: usize,
    /// `None` for quad particles, and if the bones have bounds.
    bound: Option<BoundingSphere>,
    strides: ArrayVec<U16, { Self::MAX_VERTEX_STREAMS }>,
    elements: ArrayVec<VertexElement, { Self::MAX_ELEMENTS }>,
    submesh_ranges: ArrayVec<SubmeshRange, { Self::MAX_BUFFERS * Self::MAX_SUBMESHES }>,
    /// The vertex buffers, then the index buffer.
    pub buffers: ArrayVec<Arc<Blob>, { Self::MAX_BUFFERS }>,
    skin: Skin,
}

impl Geometry {
    pub const MAX_BUFFERS: usize = Self::MAX_VERTEX_STREAMS + 1;
    const MAX_VERTEX_STREAMS: usize = 16;
    pub const MAX_SUBMESHES: usize = 128;
    const MAX_ELEMENTS: usize = 64;
    const MAX_STREAMS: u32 = 32;
    /// Positions, indices, normals, texture coordinates and optional colors.
    const MAX_QUAD_STREAMS: u32 = 5;

    pub fn as_record<'a>(&'a self, mesh: NodeId, buffers: &'a [BlobId]) -> Mesh<'a> {
        Mesh {
            mesh,
            primitive: self.primitive,
            submesh_count: self.submesh_count as u32,
            bound: self.bound,
            strides: &self.strides,
            elements: &self.elements,
            buffers,
            submesh_ranges: &self.submesh_ranges,
            skin: self.skin.root,
            bones: &self.skin.bones,
            bone_bounds: &self.skin.bone_bounds,
            palette_ranges: &self.skin.palette_ranges,
            palette_bones: &self.skin.palette_bones,
        }
    }

    /// Reads the geometry of a quad particle system. It has no vertices here, because they depend on
    /// the particles and the camera of each frame.
    pub fn read_quads(&mut self, draw_state: &MeshDrawState) -> Result<(), MeshFallback> {
        self.begin_mesh(draw_state, Self::MAX_QUAD_STREAMS)
    }

    /// Reads the geometry of any other mesh. Notes in `scene` which skin its bones belong to.
    pub fn read(
        &mut self,
        reader: &mut WatchedReader<'_>,
        scene: &mut SceneTracker,
        game_mesh: *mut Node,
        draw_state: &MeshDrawState,
    ) -> Result<(), MeshFallback> {
        self.begin_mesh(draw_state, Self::MAX_STREAMS)?;
        self.submesh_count = draw_state.submesh_count.into();
        let (mut indices, mut palettes) = (None, None);
        for index in 0..draw_state.stream_count as usize {
            let buffer = MeshBuffer::read(reader, draw_state.streams.wrapping_add(index))?;
            let is_gpu_readable = buffer.stream.is_gpu_readable();
            match buffer.stream.kind {
                DataStream::INDICES if is_gpu_readable && indices.is_none() => {
                    indices = Some(buffer);
                }
                DataStream::VERTICES if is_gpu_readable => {
                    self.add_vertex_buffer(reader, &buffer)?
                }
                DataStream::USER => {
                    let semantic = reader.read(buffer.reference.semantics)?;
                    let palette_name = &reader.engine().shading.bone_palette_name;
                    if semantic.name == reader.game.read_global(palette_name)? {
                        palettes = Some(buffer);
                    }
                }
                _ => return Err(MeshFallback::UnsupportedBuffer),
            }
        }
        if self.strides.is_empty() {
            return Err(MeshFallback::Empty);
        }
        if let Some(indices) = indices {
            if indices.stream.stride != 2 {
                return Err(MeshFallback::UnsupportedIndexSize(indices.stream.stride));
            }
            self.add_buffer(reader, &indices)?;
        }
        self.skin.read(reader, scene, draw_state, palettes)?;
        if self.skin.bone_bounds.is_empty() {
            let bound = reader.read_field(&reader.engine().mesh.local_bound, game_mesh.cast())?;
            let sphere = BoundingSphere::try_new(bound);
            self.bound = Some(sphere.ok_or(MeshFallback::InvalidBound)?);
        }
        Ok(())
    }

    /// Declares the bone indices of each vertex as a color, for a shader that takes them as one.
    pub fn declare_bones_as_colors(&mut self) {
        for element in &mut self.elements {
            if element.semantic == Semantic::BlendIndices && element.format == VertexFormat::UByte4
            {
                element.format = VertexFormat::D3dColor;
            }
        }
    }

    /// Drops the last mesh and takes the primitive of this one.
    fn begin_mesh(
        &mut self,
        draw_state: &MeshDrawState,
        max_streams: u32,
    ) -> Result<(), MeshFallback> {
        self.submesh_count = 0;
        self.bound = None;
        self.strides.clear();
        self.elements.clear();
        self.submesh_ranges.clear();
        self.buffers.clear();
        self.skin.clear();
        if draw_state.is_instanced != 0 {
            return Err(MeshFallback::Instanced);
        }
        self.primitive = match draw_state.primitive {
            MeshDrawState::TRIANGLE_LIST => Primitive::TriangleList,
            MeshDrawState::TRIANGLE_STRIP => Primitive::TriangleStrip,
            number => return Err(MeshFallback::UnsupportedPrimitive(number)),
        };
        if draw_state.submesh_count == 0 {
            return Err(MeshFallback::Empty);
        }
        if usize::from(draw_state.submesh_count) > Self::MAX_SUBMESHES {
            return Err(MeshFallback::TooManySubmeshes);
        }
        if draw_state.stream_count > max_streams {
            return Err(MeshFallback::TooManyBuffers);
        }
        Ok(())
    }

    fn add_buffer(
        &mut self,
        reader: &mut WatchedReader<'_>,
        buffer: &MeshBuffer,
    ) -> Result<(), MeshFallback> {
        self.buffers.push(buffer.read_blob(reader)?);
        let ranges = buffer.read_ranges(reader, self.submesh_count)?;
        self.submesh_ranges.extend(ranges);
        Ok(())
    }

    fn add_vertex_buffer(
        &mut self,
        reader: &mut WatchedReader<'_>,
        buffer: &MeshBuffer,
    ) -> Result<(), MeshFallback> {
        let stream = &buffer.stream;
        if buffer.reference.is_per_instance != 0 {
            return Err(MeshFallback::Instanced);
        }
        if stream.has_no_stride != 0 || stream.stride == 0 {
            return Err(MeshFallback::MissingStride);
        }
        let stride = u16::try_from(stream.stride)
            .map_err(|_| MeshFallback::UnsupportedStride(stream.stride))?;
        if self.strides.len() == Self::MAX_VERTEX_STREAMS {
            return Err(MeshFallback::TooManyBuffers);
        }
        self.add_buffer(reader, buffer)?;
        let stream_index = self.strides.len() as u8;
        self.strides.push(stride.into());
        self.read_elements(reader, buffer, stream_index)
    }

    /// Reads the elements of a vertex stream. One whose name is no semantic of a vertex shader is skipped.
    fn read_elements(
        &mut self,
        reader: &mut WatchedReader<'_>,
        MeshBuffer { reference, stream }: &MeshBuffer,
        stream_index: u8,
    ) -> Result<(), MeshFallback> {
        let count = stream.element_count as usize;
        if self.elements.len() + count > Self::MAX_ELEMENTS {
            return Err(MeshFallback::TooManyElements);
        }
        for index in 0..count {
            let usage = reader.read(reference.semantics.wrapping_add(index))?;
            let name = ShortName::read(reader.game, usage.name)?;
            let semantic = name.and_then(|name| Semantic::from_name(name.as_bytes()));
            let Some((semantic, is_bind_pose)) = semantic else {
                continue;
            };
            let element = reader.read(stream.elements.wrapping_add(index))?;
            let format = VertexFormat::from_element(&element);
            let format = format.ok_or(MeshFallback::UnsupportedVertexFormat)?;
            if element.offset.saturating_add(format.size()) > stream.stride {
                return Err(MeshFallback::ElementOutOfBounds);
            }
            let semantic_index = u8::try_from(usage.index);
            let offset = u16::try_from(element.offset);
            self.elements.push(VertexElement {
                stream: stream_index,
                semantic,
                semantic_index: semantic_index
                    .map_err(|_| MeshFallback::UnsupportedSemanticIndex)?,
                is_bind_pose,
                format,
                offset: offset.map_err(|_| MeshFallback::ElementOutOfBounds)?,
            });
        }
        Ok(())
    }
}

impl VertexFormat {
    /// Returns the format of an element, or `None` if we do not support it.
    fn from_element(element: &DataElement) -> Option<Self> {
        Some(match element.format as u8 {
            DataElement::UBYTE4 => Self::UByte4,
            DataElement::FLOAT2 => Self::Float2,
            DataElement::FLOAT3 => Self::Float3,
            DataElement::FLOAT4 => Self::Float4,
            DataElement::D3DCOLOR => Self::D3dColor,
            _ => return None,
        })
    }
}

impl Semantic {
    /// Returns the semantic with this name and whether the name is that of the bind pose, or `None`
    /// for a name that no vertex shader takes.
    fn from_name(name: &[u8]) -> Option<(Self, bool)> {
        let bind_pose = name.strip_suffix(b"_BP");
        let semantic = match bind_pose.unwrap_or(name) {
            b"POSITION" => Self::Position,
            b"BLENDWEIGHT" => Self::BlendWeight,
            b"BLENDINDICES" => Self::BlendIndices,
            b"NORMAL" => Self::Normal,
            b"PSIZE" => Self::PointSize,
            b"TEXCOORD" => Self::TexCoord,
            b"TANGENT" => Self::Tangent,
            b"BINORMAL" => Self::Binormal,
            b"COLOR" => Self::Color,
            _ => return None,
        };
        Some((semantic, bind_pose.is_some()))
    }
}
