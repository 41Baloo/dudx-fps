//! Makes the [`Geometry`] of a plan from the record of a mesh.

use crate::{
    blob_queue::BlobQueue,
    plan::{FallbackReasons, Geometry, Submesh, VertexStream},
};
use p101_scene::stream::{self, Primitive};
use std::range::Range;

impl Geometry {
    pub(super) fn new(
        mesh: &stream::Mesh<'_>,
        version: u64,
        blobs: &mut BlobQueue,
    ) -> Result<Self, FallbackReasons> {
        let mut buffers = mesh.buffers.iter().map(|buffer| blobs.take(*buffer));
        let streams = mesh.strides.iter().zip(buffers.by_ref());
        let streams = streams.map(|(stride, buffer)| VertexStream {
            buffer,
            stride: stride.get(),
        });
        let streams = streams.collect();
        let indices = buffers.next();
        let submeshes = (0..mesh.submesh_count as usize).map(|index| Submesh::new(mesh, index));
        Ok(Self {
            version,
            primitive: mesh.primitive,
            elements: mesh.elements.to_vec(),
            streams,
            indices,
            submeshes: submeshes.collect::<Result<_, _>>()?,
        })
    }

    /// Returns the largest number of bones that one of its submeshes needs.
    pub(super) fn largest_palette(&self) -> usize {
        let palettes = self.submeshes.iter().map(|submesh| submesh.matrix_range);
        palettes.map(|range| range.iter().len()).max().unwrap_or(0)
    }
}

impl Submesh {
    fn new(mesh: &stream::Mesh<'_>, index: usize) -> Result<Self, FallbackReasons> {
        let (submesh_count, stream_count) = (mesh.submesh_count as usize, mesh.strides.len());
        let range_in = |buffer: usize| mesh.submesh_ranges[buffer * submesh_count + index];
        let stream_ranges = (0..stream_count).map(range_in);
        let index_range = (mesh.buffers.len() > stream_count).then(|| range_in(stream_count));
        let vertex_count = range_in(0).count;
        if stream_ranges.clone().any(|it| it.count < vertex_count) {
            return Err(FallbackReasons::INVALID_GEOMETRY);
        }
        let index_count = index_range.map_or(vertex_count, |range| range.count);
        let primitive_count = match mesh.primitive {
            Primitive::TriangleList => index_count / 3,
            Primitive::TriangleStrip => index_count.saturating_sub(2),
        };
        let palette = mesh.palette_ranges.get(index);
        let matrix_range = palette.map_or(Range::default(), |palette| {
            let start = palette.start as usize;
            (start..start + palette.count as usize).into()
        });
        if mesh.skin.is_some() && primitive_count > 0 && matrix_range.is_empty() {
            return Err(FallbackReasons::INVALID_BONE_PALETTE);
        }
        let offsets = stream_ranges.zip(mesh.strides);
        let offsets = offsets.map(|(range, stride)| range.start * u32::from(stride.get()));
        Ok(Self {
            stream_offsets: offsets.collect(),
            vertex_count,
            first_index: index_range.map_or(0, |range| range.start),
            primitive_count,
            matrix_range,
        })
    }
}
