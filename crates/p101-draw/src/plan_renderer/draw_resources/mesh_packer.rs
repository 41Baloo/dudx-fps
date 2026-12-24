use super::gpu_mesh::{DrawCall, primitive_type};
use crate::{commands::DrawIndexedPrimitive, plan_renderer::DrawFallback};
use p101_mirror::plan::{Geometry, Submesh};
use p101_scene::stream::{Primitive, Semantic, VertexElement, VertexFormat};

/// A mesh whose vertices and indices are in the lists of a batch.
pub struct PackedMesh {
    pub elements: Vec<VertexElement>,
    pub stride: usize,
    pub draw_calls: Vec<DrawCall>,
}

/// Appends the interleaved vertices and the indices of a mesh to the lists of a batch.
pub struct MeshPacker<'a> {
    geometry: &'a Geometry,
    max_bones: usize,
    /// The elements of `geometry` that the packed vertices have.
    sources: Vec<VertexElement>,
    vertices: &'a mut Vec<u8>,
    indices: &'a mut Vec<u16>,
    mesh: PackedMesh,
}

impl<'a> MeshPacker<'a> {
    const MAX_BYTES: usize = 32 << 20;
    /// The most that 16-bit indices can reach.
    const MAX_JOINED_VERTICES: u32 = 1 << 16;

    /// Packs a mesh for a shader with room for `max_bones`. After an error the lists may hold a
    /// part of it.
    pub fn pack(
        geometry: &'a Geometry,
        max_bones: usize,
        vertices: &'a mut Vec<u8>,
        indices: &'a mut Vec<u16>,
    ) -> Result<PackedMesh, DrawFallback> {
        let submeshes = geometry.submeshes.iter();
        let sources = Self::choose_elements(&geometry.elements);
        if submeshes.clone().any(|it| !it.matrix_range.is_empty()) {
            Self::check_bone_indices(&sources)?;
        }
        if sources.is_empty() {
            return Err(DrawFallback::Empty);
        }
        let mut elements = sources.clone();
        let mut stride = 0;
        for element in &mut elements {
            element.stream = 0;
            element.is_bind_pose = false;
            element.offset = stride as u16;
            stride += element.format.size() as usize;
        }
        let byte_sizes = submeshes.clone().map(|submesh| {
            let index_count = Self::index_count(geometry.primitive, submesh);
            submesh.vertex_count as usize * stride + index_count * size_of::<u16>()
        });
        if byte_sizes.sum::<usize>() > Self::MAX_BYTES {
            return Err(DrawFallback::MeshTooLarge);
        }
        let mut packer = Self {
            geometry,
            max_bones,
            sources,
            vertices,
            indices,
            mesh: PackedMesh {
                elements,
                stride,
                draw_calls: Vec::new(),
            },
        };
        packer.align_vertices();
        for submesh in submeshes.filter(|submesh| submesh.primitive_count > 0) {
            packer.append_submesh(submesh)?;
        }
        if packer.mesh.draw_calls.is_empty() {
            return Err(DrawFallback::Empty);
        }
        Ok(packer.mesh)
    }

    /// Returns one element for each semantic, the one of the bind pose if there are two.
    fn choose_elements(elements: &[VertexElement]) -> Vec<VertexElement> {
        let mut chosen: Vec<VertexElement> = Vec::new();
        let semantic = |element: &VertexElement| (element.semantic, element.semantic_index);
        for element in elements {
            match chosen
                .iter_mut()
                .find(|it| semantic(it) == semantic(element))
            {
                Some(known) if !known.is_bind_pose => *known = *element,
                Some(_) => {}
                None => chosen.push(*element),
            }
        }
        chosen
    }

    fn check_bone_indices(elements: &[VertexElement]) -> Result<(), DrawFallback> {
        let elements = elements.iter();
        let bone_indices = elements.filter(|it| it.semantic == Semantic::BlendIndices);
        let mut formats = bone_indices.map(|element| element.format).peekable();
        if formats.peek().is_none() {
            return Err(DrawFallback::MissingBoneIndices);
        }
        if formats.any(|it| !matches!(it, VertexFormat::UByte4 | VertexFormat::D3dColor)) {
            return Err(DrawFallback::UnknownBoneIndexFormat);
        }
        Ok(())
    }

    fn index_count(primitive: Primitive, submesh: &Submesh) -> usize {
        let primitive_count = submesh.primitive_count as usize;
        match primitive {
            Primitive::TriangleList => primitive_count * 3,
            Primitive::TriangleStrip => primitive_count + 2,
        }
    }

    /// Lets the next vertex begin at a multiple of the stride, because `base_vertex` counts in
    /// strides from the start of the buffer.
    fn align_vertices(&mut self) {
        let aligned = self.vertices.len().next_multiple_of(self.mesh.stride);
        self.vertices.resize(aligned, 0);
    }

    /// Appends a submesh to the last draw call if there is room, or else as a draw call of its own.
    fn append_submesh(&mut self, submesh: &Submesh) -> Result<(), DrawFallback> {
        let bones = submesh.matrix_range;
        if bones.iter().len() > self.max_bones {
            return Err(DrawFallback::PaletteTooLarge);
        }
        let draw_call = match self.mesh.draw_calls.last_mut() {
            Some(last) if Self::can_join(submesh, last, self.max_bones) => last,
            _ => self.mesh.draw_calls.push_mut(DrawCall {
                bones: (bones.start..bones.start).into(),
                command: DrawIndexedPrimitive {
                    primitive_type: primitive_type(self.geometry.primitive),
                    base_vertex: (self.vertices.len() / self.mesh.stride) as i32,
                    min_vertex: 0,
                    vertex_count: 0,
                    start_index: self.indices.len() as u32,
                    primitive_count: 0,
                },
            }),
        };
        let first_vertex = draw_call.command.vertex_count;
        let first_bone = (bones.start - draw_call.bones.start) as u8;
        draw_call.bones.end = bones.end;
        draw_call.command.vertex_count += submesh.vertex_count;
        draw_call.command.primitive_count += submesh.primitive_count;
        self.append_vertices(submesh, first_bone)?;
        self.append_indices(submesh, first_vertex)
    }

    /// Returns whether a submesh can join a draw call: both are triangle lists, its bones follow
    /// and fit into the same palette, and 16-bit indices reach its vertices.
    fn can_join(submesh: &Submesh, draw_call: &DrawCall, max_bones: usize) -> bool {
        let (bones, command) = (submesh.matrix_range, &draw_call.command);
        command.primitive_type == primitive_type(Primitive::TriangleList)
            && draw_call.bones.end == bones.start
            && bones.end - draw_call.bones.start <= max_bones
            && command.vertex_count + submesh.vertex_count <= Self::MAX_JOINED_VERTICES
    }

    fn append_vertices(&mut self, submesh: &Submesh, first_bone: u8) -> Result<(), DrawFallback> {
        let stride = self.mesh.stride;
        let palette_len = submesh.matrix_range.iter().len();
        let start = self.vertices.len();
        let end = start + submesh.vertex_count as usize * stride;
        self.vertices.resize(end, 0);
        for (source, target) in self.sources.iter().zip(&self.mesh.elements) {
            let stream_index = usize::from(source.stream);
            let stream = &self.geometry.streams[stream_index];
            let source_offset =
                submesh.stream_offsets[stream_index] as usize + usize::from(source.offset);
            let (offset, size) = (usize::from(target.offset), source.format.size() as usize);
            let holds_bones = palette_len > 0 && source.semantic == Semantic::BlendIndices;
            let vertices = self.vertices[start..].chunks_exact_mut(stride);
            for (index, vertex) in vertices.enumerate() {
                let from = source_offset + index * usize::from(stream.stride);
                let value = stream.buffer.bytes.get(from..from + size);
                let packed = &mut vertex[offset..offset + size];
                packed.copy_from_slice(value.ok_or(DrawFallback::OutOfBounds)?);
                if holds_bones {
                    for bone in packed {
                        if usize::from(*bone) >= palette_len {
                            return Err(DrawFallback::BoneOutsidePalette);
                        }
                        *bone += first_bone;
                    }
                }
            }
        }
        Ok(())
    }

    fn append_indices(&mut self, submesh: &Submesh, first_vertex: u32) -> Result<(), DrawFallback> {
        let indices = self.geometry.indices.as_ref();
        let indices = indices.ok_or(DrawFallback::Unindexed)?;
        let (indices, _) = indices.bytes.as_chunks::<2>();
        let first = submesh.first_index as usize;
        let count = Self::index_count(self.geometry.primitive, submesh);
        let indices = indices.get(first..first + count);
        for bytes in indices.ok_or(DrawFallback::OutOfBounds)? {
            let index = u32::from(u16::from_le_bytes(*bytes));
            if index >= submesh.vertex_count {
                return Err(DrawFallback::OutOfBounds);
            }
            self.indices.push((first_vertex + index) as u16);
        }
        Ok(())
    }
}
