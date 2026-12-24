use super::{geometry::Geometry, watched_reader::WatchedReader};
use crate::{
    extract::{
        buffer_copies::{BufferCopies, MissingCopy},
        fallback::MeshFallback,
    },
    stream::{Blob, SubmeshRange},
};
use arrayvec::ArrayVec;
use p101_engine::abi::mesh::{DataRegion, DataStream, StreamReference};
use std::sync::{Arc, atomic::Ordering::Acquire};

/// A buffer of vertices, indices or bone indices, and how a mesh uses it.
pub(super) struct MeshBuffer {
    pub reference: StreamReference,
    pub stream: DataStream,
}

impl MeshBuffer {
    /// The largest static buffer that we copy from the engine.
    pub const MAX_STATIC_BYTES: u32 = 1 << 20;
    /// The largest dynamic buffer that we copy, which happens again after each change.
    const MAX_DYNAMIC_BYTES: u32 = 16 << 10;

    pub fn read(
        reader: &mut WatchedReader<'_>,
        reference: *mut *mut StreamReference,
    ) -> Result<Self, MeshFallback> {
        let reference = reader.read(reference)?;
        let reference = reader.read(reference)?;
        let class = reader.read_class_name(reference.stream)?;
        if class.as_bytes() != b"NiDX9DataStream" {
            return Err(MeshFallback::UnknownBuffer(class));
        }
        let stream = reader.read(reference.stream)?;
        Ok(Self { reference, stream })
    }

    /// Returns what the buffer holds: our copy if it is static and we have one, else a new copy of the
    /// engine's bytes. Fails with `NotCopied` if there is neither, and with `ChangedMeanwhile` if the game
    /// is writing the buffer.
    pub fn read_blob(&self, reader: &mut WatchedReader<'_>) -> Result<Arc<Blob>, MeshFallback> {
        let (address, stream) = (self.reference.stream, &self.stream);
        if stream.is_volatile() {
            return Err(MeshFallback::VolatileBuffer);
        }
        if !stream.is_static() && stream.size > Self::MAX_DYNAMIC_BYTES {
            return Err(MeshFallback::LargeDynamicBuffer);
        }
        let counter = BufferCopies::change_counter(address, stream.is_static());
        let change_count = reader.watch_counter(counter)?;
        let missing_copy = if stream.is_static() {
            match BufferCopies::get(address) {
                Ok(copy) if copy.bytes.len() == stream.size as usize => return Ok(copy),
                Ok(_) => MissingCopy::WrongSize,
                Err(reason) => reason,
            }
        } else {
            MissingCopy::NotInMemory
        };
        if stream.system_copy.is_null() || !(1..=Self::MAX_STATIC_BYTES).contains(&stream.size) {
            return Err(MeshFallback::NotCopied(missing_copy));
        }
        let game = reader.game;
        reader.bytes.clear();
        game.read_to_vec(stream.system_copy, stream.size as usize, reader.bytes)?;
        let now = game.read(address)?;
        let is_same = (now.system_copy, now.size, now.access, now.is_locked)
            == (stream.system_copy, stream.size, stream.access, 0);
        if !is_same || counter.load(Acquire) != change_count {
            return Err(MeshFallback::ChangedMeanwhile);
        }
        Ok(Blob::new(reader.bytes.clone()))
    }

    /// Returns the part of the buffer that each submesh uses. Fails with `ScatteredSubmeshes` if the
    /// regions lie too far apart to be read as one slice.
    pub fn read_ranges(
        &self,
        reader: &mut WatchedReader<'_>,
        submesh_count: usize,
    ) -> Result<ArrayVec<SubmeshRange, { Geometry::MAX_SUBMESHES }>, MeshFallback> {
        const MAX_SUBMESHES: usize = Geometry::MAX_SUBMESHES;
        let mut region_indices = [0; MAX_SUBMESHES];
        let region_indices = &mut region_indices[..submesh_count];
        reader.read_slice(self.reference.region_indices, region_indices)?;
        let first = region_indices.iter().copied().min().unwrap_or_default();
        let last = region_indices.iter().copied().max().unwrap_or_default();
        let mut regions = [DataRegion { start: 0, count: 0 }; MAX_SUBMESHES];
        let regions = regions.get_mut(..=usize::from(last - first));
        let regions = regions.ok_or(MeshFallback::ScatteredSubmeshes)?;
        reader.read_slice(self.stream.regions.wrapping_add(first.into()), regions)?;
        let ranges = region_indices.iter().map(|index| {
            let DataRegion { start, count } = regions[usize::from(*index - first)];
            let end = u64::from(start) + u64::from(count);
            if end * u64::from(self.stream.stride) > self.stream.size.into() {
                return Err(MeshFallback::SubmeshOutOfBounds);
            }
            Ok(SubmeshRange { start, count })
        });
        ranges.collect()
    }
}
